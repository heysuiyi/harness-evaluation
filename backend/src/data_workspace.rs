use crate::{AppError, AppState, Result, hash, id, now, validation};
use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use serde_json::{Value, json};
use sqlx::{Row, Sqlite, Transaction};
use std::collections::{BTreeMap, HashMap, HashSet};

pub(crate) const UNGROUPED_ID: &str = "local-ungrouped";

pub(crate) fn empty_ungrouped() -> Value {
    json!({"id":UNGROUPED_ID,"name":"未分组","is_ungrouped":true,"revision":0,"sample_count":0,"samples":[],"created_at":now()})
}

pub(crate) async fn parse_inputs(body: Value) -> Result<Vec<Value>> {
    if body.get("documents").is_some() {
        if body.get("jsonl").is_some() || body.get("field_mapping").is_some() {
            return Err(AppError::bad("mixed_import", "文档与 JSON 不能同时导入"));
        }
        tokio::task::spawn_blocking(move || crate::document_import::import_documents(&body))
            .await
            .map_err(|_| AppError::bad("document_parse", "文档解析失败"))?
    } else {
        validation::import_samples(
            validation::required(&body, "jsonl")?,
            &body["field_mapping"],
        )
    }
}

fn revision(body: &Value) -> Result<u64> {
    body["expected_revision"]
        .as_u64()
        .ok_or_else(|| AppError::bad("expected_revision", "缺少有效的 expected_revision"))
}

async fn read_entity(
    tx: &mut Transaction<'_, Sqlite>,
    kind: &str,
    key: &str,
) -> Result<Option<Value>> {
    let row = sqlx::query("SELECT body FROM entities WHERE kind=? AND id=?")
        .bind(kind)
        .bind(key)
        .fetch_optional(&mut **tx)
        .await?;
    row.map(|row| {
        serde_json::from_str(row.get::<&str, _>("body"))
            .map_err(|_| AppError::bad("corrupt_data", "数据内容无法解析"))
    })
    .transpose()
}

pub(crate) async fn put_entity(
    tx: &mut Transaction<'_, Sqlite>,
    kind: &str,
    body: &Value,
) -> Result<()> {
    sqlx::query("INSERT INTO entities(id,kind,body,created_at) VALUES(?,?,?,?) ON CONFLICT(kind,id) DO UPDATE SET body=excluded.body")
        .bind(body["id"].as_str()).bind(kind).bind(body.to_string()).bind(body["created_at"].as_str().unwrap_or(&now()))
        .execute(&mut **tx).await?;
    Ok(())
}

fn check_revision(current: &Value, expected: u64) -> Result<()> {
    if current["revision"].as_u64().unwrap_or(0) != expected {
        return Err(AppError::conflict(
            "revision_conflict",
            "内容已更新，请重新载入后再保存",
        ));
    }
    Ok(())
}

fn updated(dataset: &mut Value, samples: Vec<Value>, expected: u64) {
    dataset["samples"] = json!(samples);
    dataset["sample_count"] = json!(samples.len());
    dataset["revision"] = json!(expected + 1);
    dataset["updated_at"] = json!(now());
    dataset["prepared_snapshot_id"] = Value::Null;
    dataset.as_object_mut().unwrap().remove("split_summary");
}

pub async fn append_inputs(
    State(s): State<AppState>,
    Path(key): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<Value>> {
    s.guard_resource_write("dataset", &key, &body).await?;
    let expected = revision(&body)?;
    let kind = body["content_kind"].as_str().unwrap_or("input").to_owned();
    if kind != "input" {
        return Err(AppError::bad(
            "content_kind",
            "独立标杆已移除，请使用输入数据及对应预期答案",
        ));
    }
    let explicit_kind = body.get("content_kind").is_some();
    let additions = parse_inputs(body).await?;
    if explicit_kind
        && additions.iter().any(|sample| {
            sample["target"]
                .as_object()
                .is_some_and(|target| !target.is_empty())
        })
    {
        return Err(AppError::bad(
            "mixed_content",
            "单次导入只能包含一种数据，参考答案请单独编辑",
        ));
    }
    let mut tx = s.db.begin_with("BEGIN IMMEDIATE").await?;
    let mut dataset = read_entity(&mut tx, "dataset", &key)
        .await?
        .or_else(|| (key == UNGROUPED_ID).then(empty_ungrouped))
        .ok_or_else(AppError::missing)?;
    check_revision(&dataset, expected)?;
    let mut samples = dataset["samples"].as_array().cloned().unwrap_or_default();
    samples.extend(additions);
    // Reuse the import validator for duplicate IDs, typing, group boundaries and total size.
    let samples = validation::import_samples(&json!(samples).to_string(), &Value::Null)?;
    updated(&mut dataset, samples, expected);
    put_entity(&mut tx, "dataset", &dataset).await?;
    tx.commit().await?;
    Ok(Json(dataset))
}

pub async fn move_item(
    State(s): State<AppState>,
    Path(key): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<Value>> {
    s.guard_resource_write("dataset", &key, &body).await?;
    let expected = revision(&body)?;
    let destination = validation::required(&body, "destination_id")?;
    if destination == key {
        return Err(AppError::bad("same_group", "请选择其他分组"));
    }
    s.guard_resource_write("dataset", destination, &body)
        .await?;
    let destination_revision = body["destination_revision"]
        .as_u64()
        .ok_or_else(|| AppError::bad("expected_revision", "缺少目标分组修订"))?;
    let field = match body["content_kind"].as_str() {
        Some("input") => "samples",
        _ => {
            return Err(AppError::bad(
                "content_kind",
                "独立标杆已移除，请使用输入数据及对应预期答案",
            ));
        }
    };
    let item_id = validation::required(&body, "item_id")?;
    let mut tx = s.db.begin_with("BEGIN IMMEDIATE").await?;
    let mut source = read_entity(&mut tx, "dataset", &key)
        .await?
        .ok_or_else(AppError::missing)?;
    let mut target = read_entity(&mut tx, "dataset", destination)
        .await?
        .or_else(|| (destination == UNGROUPED_ID).then(empty_ungrouped))
        .ok_or_else(AppError::missing)?;
    check_revision(&source, expected)?;
    check_revision(&target, destination_revision)?;
    let mut source_items = source[field].as_array().cloned().unwrap_or_default();
    let index = source_items
        .iter()
        .position(|item| item["id"] == item_id)
        .ok_or_else(|| AppError::bad("item_missing", "数据不在当前分组中"))?;
    let mut target_items = target[field].as_array().cloned().unwrap_or_default();
    if target_items.iter().any(|item| item["id"] == item_id) {
        return Err(AppError::bad("duplicate_item", "目标分组存在相同 ID"));
    }
    target_items.push(source_items.remove(index));
    target_items = validation::import_samples(&json!(target_items).to_string(), &Value::Null)?;
    source[field] = json!(source_items);
    target[field] = json!(target_items);
    for (dataset, revision) in [(&mut source, expected), (&mut target, destination_revision)] {
        let samples = dataset["samples"].as_array().cloned().unwrap_or_default();
        updated(dataset, samples, revision);
        put_entity(&mut tx, "dataset", dataset).await?;
    }
    tx.commit().await?;
    Ok(Json(source))
}

pub async fn pair_references(
    State(s): State<AppState>,
    Path(key): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<Value>> {
    s.guard_resource_write("dataset", &key, &body).await?;
    let expected = revision(&body)?;
    let document_mode = body.get("documents").is_some();
    let references = if let Some(documents) = body.get("documents") {
        if body.get("references").is_some() {
            return Err(AppError::bad(
                "mixed_import",
                "文档参考答案与 JSON 参考答案不能同时提交",
            ));
        }
        let field = validation::required(&body, "target_field")?.to_owned();
        if field.len() > 200 {
            return Err(AppError::bad(
                "target_field",
                "参考答案字段不能超过 200 字节",
            ));
        }
        let documents = documents
            .as_array()
            .ok_or_else(|| AppError::bad("document_count", "documents 须为数组"))?;
        let sample_ids = documents
            .iter()
            .map(|doc| validation::required(doc, "sample_id").map(str::to_owned))
            .collect::<Result<Vec<_>>>()?;
        let parsed = parse_inputs(json!({"documents":documents})).await?;
        parsed
            .iter()
            .zip(sample_ids)
            .map(|(sample, sample_id)| {
                let mut target = serde_json::Map::new();
                target.insert(field.clone(), sample["input"]["article"].clone());
                json!({"sample_id":sample_id,"target":target,"source":sample["metadata"]})
            })
            .collect::<Vec<_>>()
    } else {
        body["references"]
            .as_array()
            .cloned()
            .ok_or_else(|| AppError::bad("references", "references 须为数组"))?
    };
    if references.is_empty() || references.len() > 10_000 {
        return Err(AppError::bad(
            "references",
            "每次配对需要 1–10000 条参考答案",
        ));
    }
    let mut seen = HashSet::new();
    for reference in &references {
        let key = validation::required(reference, "sample_id")?;
        if !seen.insert(key.to_owned()) {
            return Err(AppError::bad(
                "duplicate_reference",
                "同一批次不能重复指定样本",
            ));
        }
        if !reference["target"].is_object() || reference["target"].to_string().len() > 500_000 {
            return Err(AppError::bad(
                "invalid_target",
                "target 须为不超过 500 KB 的对象",
            ));
        }
    }
    let mut tx = s.db.begin_with("BEGIN IMMEDIATE").await?;
    let mut dataset = read_entity(&mut tx, "dataset", &key)
        .await?
        .ok_or_else(AppError::missing)?;
    check_revision(&dataset, expected)?;
    let mut samples = dataset["samples"].as_array().cloned().unwrap_or_default();
    for reference in references {
        let sample = samples
            .iter_mut()
            .find(|sample| sample["id"] == reference["sample_id"])
            .ok_or_else(|| {
                AppError::bad("sample_not_found", "参考答案指定的样本不存在于当前数据集")
            })?;
        if document_mode {
            // A document fills the explicitly selected field; other reference fields remain.
            for (field, value) in reference["target"].as_object().unwrap() {
                sample["target"][field] = value.clone();
            }
            if sample["target"].to_string().len() > 500_000 {
                return Err(AppError::bad("invalid_target", "target 不能超过 500 KB"));
            }
            sample["metadata"]["reference_source"] = reference["source"].clone();
        } else {
            sample["target"] = reference["target"].clone();
            sample["metadata"]
                .as_object_mut()
                .unwrap()
                .remove("reference_source");
        }
        sample["content_hash"] = json!(hash(&json!([sample["input"], sample["target"]])));
        sample["metadata"]["reference_status"] =
            json!(if sample["target"].as_object().unwrap().is_empty() {
                "missing"
            } else {
                "provided"
            });
    }
    updated(&mut dataset, samples, expected);
    put_entity(&mut tx, "dataset", &dataset).await?;
    tx.commit().await?;
    Ok(Json(dataset))
}

fn root(parents: &mut [usize], mut at: usize) -> usize {
    while parents[at] != at {
        parents[at] = parents[parents[at]];
        at = parents[at];
    }
    at
}

fn split_samples(samples: &mut [Value], mode: &str) -> Result<Value> {
    let mut parents: Vec<usize> = (0..samples.len()).collect();
    let mut indexes: HashMap<String, usize> = HashMap::new();
    // Union source groups and equal input hashes transitively. References never influence assignment.
    for (i, sample) in samples.iter().enumerate() {
        let mut keys = vec![
            format!("input:{}", hash(&sample["input"])),
            format!("group:{}", sample["group_key"].as_str().unwrap_or("")),
        ];
        if let Some(source) = sample["metadata"]["source_group_key"].as_str() {
            keys.push(format!("group:{source}"));
        }
        for key in keys {
            if let Some(other) = indexes.insert(key, i) {
                let a = root(&mut parents, i);
                let b = root(&mut parents, other);
                parents[a] = b;
            }
        }
    }
    let mut groups: HashMap<usize, Vec<usize>> = HashMap::new();
    for i in 0..samples.len() {
        let key = root(&mut parents, i);
        groups.entry(key).or_default().push(i);
    }
    if groups.len() < 3 {
        return Err(AppError::bad(
            "insufficient_groups",
            "至少需要 3 个独立来源组，才能分配优化、验证和测试数据",
        ));
    }
    let mut groups: Vec<(String, Vec<usize>)> = groups
        .into_values()
        .map(|items| {
            let mut inputs: Vec<String> =
                items.iter().map(|&i| hash(&samples[i]["input"])).collect();
            inputs.sort();
            inputs.dedup();
            (hash(&json!(inputs)), items)
        })
        .collect();
    groups.sort_by(|a, b| a.0.cmp(&b.0));
    let count = groups.len();
    let test_count = count.div_ceil(5).max(5).min(count - 2);
    let validation_count = count.div_ceil(5).min(count - test_count - 1).max(1);
    let mut summary: BTreeMap<&str, Value> = ["optimization", "validation", "test"]
        .into_iter()
        .map(|split| (split, json!({"sample_count":0,"group_count":0})))
        .collect();
    for (position, (group_hash, items)) in groups.into_iter().enumerate() {
        let split = if mode == "auto" {
            if position < test_count {
                "test"
            } else if position < test_count + validation_count {
                "validation"
            } else {
                "optimization"
            }
        } else {
            let split = samples[items[0]]["split"].as_str().unwrap_or("");
            if !summary.contains_key(split) || items.iter().any(|&i| samples[i]["split"] != split) {
                return Err(AppError::bad(
                    "group_leakage",
                    "相同输入或同一来源组不能跨数据划分，请改用自动划分",
                ));
            }
            split
        }
        .to_owned();
        for &i in &items {
            if samples[i]["metadata"].get("source_group_key").is_none() {
                samples[i]["metadata"]["source_group_key"] = samples[i]["group_key"].clone();
            }
            samples[i]["group_key"] = json!(format!("group-{group_hash}"));
            samples[i]["split"] = json!(split);
        }
        let stats = summary.get_mut(split.as_str()).unwrap();
        stats["sample_count"] = json!(stats["sample_count"].as_u64().unwrap() + items.len() as u64);
        stats["group_count"] = json!(stats["group_count"].as_u64().unwrap() + 1);
    }
    if summary.values().any(|value| value["sample_count"] == 0) {
        return Err(AppError::bad(
            "missing_split",
            "优化、验证和测试数据均不能为空，请改用自动划分",
        ));
    }
    Ok(json!(summary))
}

pub async fn prepare(
    State(s): State<AppState>,
    Path(key): Path<String>,
    Json(body): Json<Value>,
) -> Result<(StatusCode, Json<Value>)> {
    s.guard_resource_write("dataset", &key, &body).await?;
    let expected = revision(&body)?;
    let mode = body["split_mode"]
        .as_str()
        .filter(|mode| ["auto", "preserve"].contains(mode))
        .ok_or_else(|| AppError::bad("split_mode", "split_mode 须为 auto 或 preserve"))?;
    let mut tx = s.db.begin_with("BEGIN IMMEDIATE").await?;
    let mut dataset = read_entity(&mut tx, "dataset", &key)
        .await?
        .ok_or_else(AppError::missing)?;
    check_revision(&dataset, expected)?;
    let mut samples = dataset["samples"].as_array().cloned().unwrap_or_default();
    let split_summary = split_samples(&mut samples, mode)?;
    let mut warnings = Vec::<&str>::new();
    if split_summary["test"]["group_count"].as_u64().unwrap_or(0) < 5 {
        warnings.push("测试集少于 5 个独立来源组，最终比较可能证据不足");
    }
    if samples.iter().any(|sample| {
        sample["target"]
            .as_object()
            .is_none_or(|target| target.is_empty())
    }) {
        warnings.push("部分样本没有参考答案，能否评估取决于后续质量标准");
    }
    updated(&mut dataset, samples.clone(), expected);
    let snapshot_id = id();
    dataset["prepared_snapshot_id"] = json!(snapshot_id);
    dataset["split_summary"] = split_summary.clone();
    let snapshot = json!({"id":snapshot_id,"dataset_id":key,"dataset_revision":expected+1,"sample_count":samples.len(),"samples":samples,"hash":hash(&json!(samples)),"split_mode":mode,"split_summary":split_summary,"warnings":warnings,"created_at":now()});
    put_entity(&mut tx, "dataset", &dataset).await?;
    put_entity(&mut tx, "snapshot", &snapshot).await?;
    tx.commit().await?;
    let mut snapshot_summary = snapshot;
    snapshot_summary.as_object_mut().unwrap().remove("samples");
    Ok((
        StatusCode::CREATED,
        Json(json!({"dataset":dataset,"snapshot":snapshot_summary})),
    ))
}

fn empty_workspace(key: &str) -> Value {
    json!({"id":key,"revision":0,"draft":{},"settings":{},"created_at":now()})
}

pub async fn workspace(State(s): State<AppState>, Path(key): Path<String>) -> Result<Json<Value>> {
    s.entity("project", &key).await?;
    match s.entity("workspace", &key).await {
        Ok(value) => Ok(Json(value)),
        Err(error) if error.0 == StatusCode::NOT_FOUND => Ok(Json(empty_workspace(&key))),
        Err(error) => Err(error),
    }
}

pub(crate) fn validate_workspace_value(value: &Value, depth: usize) -> Result<()> {
    if depth > 24 {
        return Err(AppError::bad("workspace_depth", "工作区配置嵌套过深"));
    }
    match value {
        Value::Object(fields) => {
            for (key, value) in fields {
                let normalized = key.to_ascii_lowercase().replace(['-', '_', ' '], "");
                if [
                    "apikey",
                    "accesstoken",
                    "refreshtoken",
                    "clientsecret",
                    "authorization",
                    "password",
                    "credentials",
                    "cookie",
                    "secret",
                    "token",
                ]
                .contains(&normalized.as_str())
                {
                    return Err(AppError::bad(
                        "workspace_credentials",
                        "工作区不能保存密钥或登录凭证",
                    ));
                }
                validate_workspace_value(value, depth + 1)?;
            }
        }
        Value::Array(items) => {
            for item in items {
                validate_workspace_value(item, depth + 1)?;
            }
        }
        _ => {}
    }
    Ok(())
}

pub async fn save_workspace(
    State(s): State<AppState>,
    Path(key): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<Value>> {
    s.entity("project", &key).await?;
    let expected = revision(&body)?;
    for name in ["draft", "settings"] {
        if !body[name].is_object() {
            return Err(AppError::bad(
                "workspace_object",
                "draft 与 settings 须为对象",
            ));
        }
        if body[name].to_string().len() > 256_000 {
            return Err(AppError::bad(
                "workspace_size",
                "工作区草稿或设置不能超过 256 KB",
            ));
        }
        validate_workspace_value(&body[name], 0)?;
    }
    let mut tx = s.db.begin_with("BEGIN IMMEDIATE").await?;
    let mut current = read_entity(&mut tx, "workspace", &key)
        .await?
        .unwrap_or_else(|| empty_workspace(&key));
    check_revision(&current, expected)?;
    current["draft"] = body["draft"].clone();
    current["settings"] = body["settings"].clone();
    current["revision"] = json!(expected + 1);
    current["updated_at"] = json!(now());
    put_entity(&mut tx, "workspace", &current).await?;
    tx.commit().await?;
    Ok(Json(current))
}
