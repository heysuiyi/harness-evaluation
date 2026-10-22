use crate::{AppError, AppState, Result, hash, id, now, validation::required};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) fn valid_pointer(pointer: &str) -> bool {
    if !pointer.is_empty() && !pointer.starts_with('/') {
        return false;
    }
    let mut chars = pointer.chars();
    while let Some(ch) = chars.next() {
        if ch == '~' && !matches!(chars.next(), Some('0' | '1')) {
            return false;
        }
    }
    true
}

/// A deliberately bounded JSON Schema subset. Unsupported keywords fail at creation,
/// rather than being silently ignored by a grader.
pub(crate) fn validate_schema(schema: &Value) -> Result<()> {
    fn visit(schema: &Value, depth: usize) -> Result<()> {
        let object = schema
            .as_object()
            .ok_or_else(|| AppError::bad("invalid_schema", "Schema 须为对象"))?;
        if depth > 20
            || object.keys().any(|key| {
                ![
                    "type",
                    "properties",
                    "required",
                    "additionalProperties",
                    "items",
                    "minItems",
                    "maxItems",
                    "minLength",
                    "maxLength",
                    "minimum",
                    "maximum",
                    "enum",
                    "description",
                ]
                .contains(&key.as_str())
            })
        {
            return Err(AppError::bad(
                "unsupported_schema",
                "Schema 超出支持范围或深度限制",
            ));
        }
        if let Some(kind) = object.get("type") {
            if !kind.as_str().is_some_and(|s| {
                [
                    "object", "array", "string", "number", "integer", "boolean", "null",
                ]
                .contains(&s)
            }) {
                return Err(AppError::bad("invalid_schema", "Schema type 不受支持"));
            }
        }
        if let Some(properties) = object.get("properties") {
            for child in properties
                .as_object()
                .ok_or_else(|| AppError::bad("invalid_schema", "properties 须为对象"))?
                .values()
            {
                visit(child, depth + 1)?;
            }
        }
        if let Some(items) = object.get("items") {
            visit(items, depth + 1)?;
        }
        if let Some(required) = object.get("required") {
            let mut seen = BTreeSet::new();
            if !required.as_array().is_some_and(|values| {
                values
                    .iter()
                    .all(|v| v.as_str().is_some_and(|s| seen.insert(s)))
            }) {
                return Err(AppError::bad(
                    "invalid_schema",
                    "required 须为不重复字符串数组",
                ));
            }
        }
        if object
            .get("additionalProperties")
            .is_some_and(|v| !v.is_boolean())
        {
            return Err(AppError::bad(
                "invalid_schema",
                "additionalProperties 仅支持布尔值",
            ));
        }
        for (low, high) in [("minItems", "maxItems"), ("minLength", "maxLength")] {
            for key in [low, high] {
                if object.get(key).is_some_and(|v| v.as_u64().is_none()) {
                    return Err(AppError::bad(
                        "invalid_schema",
                        format!("{key} 须为非负整数"),
                    ));
                }
            }
            if let (Some(a), Some(b)) = (schema[low].as_u64(), schema[high].as_u64()) {
                if a > b {
                    return Err(AppError::bad("invalid_schema", "Schema 范围上下限相反"));
                }
            }
        }
        for key in ["minimum", "maximum"] {
            if object
                .get(key)
                .is_some_and(|v| v.as_f64().is_none_or(|v| !v.is_finite()))
            {
                return Err(AppError::bad("invalid_schema", "Schema 数值范围非法"));
            }
        }
        if let (Some(a), Some(b)) = (schema["minimum"].as_f64(), schema["maximum"].as_f64()) {
            if a > b {
                return Err(AppError::bad("invalid_schema", "Schema 范围上下限相反"));
            }
        }
        if object
            .get("enum")
            .is_some_and(|v| !v.as_array().is_some_and(|a| !a.is_empty()))
        {
            return Err(AppError::bad("invalid_schema", "enum 须为非空数组"));
        }
        Ok(())
    }
    if schema.to_string().len() > 100_000 {
        return Err(AppError::bad("invalid_schema", "Schema 不能超过 100 KB"));
    }
    visit(schema, 0)
}

pub(crate) fn schema_errors(schema: &Value, value: &Value) -> Vec<String> {
    fn visit(schema: &Value, value: &Value, path: &str, errors: &mut Vec<String>) {
        if errors.len() >= 100 {
            return;
        }
        let type_valid = match schema["type"].as_str() {
            Some("object") => value.is_object(),
            Some("array") => value.is_array(),
            Some("string") => value.is_string(),
            Some("number") => value.is_number(),
            Some("integer") => {
                value.is_i64() || value.is_u64() || value.as_f64().is_some_and(|v| v.fract() == 0.0)
            }
            Some("boolean") => value.is_boolean(),
            Some("null") => value.is_null(),
            _ => true,
        };
        if !type_valid {
            errors.push(format!("{path}: type"));
            return;
        }
        if schema["enum"]
            .as_array()
            .is_some_and(|allowed| !allowed.contains(value))
        {
            errors.push(format!("{path}: enum"));
        }
        if let Some(object) = value.as_object() {
            if let Some(required) = schema["required"].as_array() {
                for field in required.iter().filter_map(Value::as_str) {
                    if !object.contains_key(field) {
                        errors.push(format!("{path}/{}: required", escape_pointer(field)));
                    }
                }
            }
            for (key, item) in object {
                let pointer = format!("{path}/{}", escape_pointer(key));
                if let Some(child) = schema["properties"].get(key) {
                    visit(child, item, &pointer, errors);
                } else if schema["additionalProperties"] == false {
                    errors.push(format!("{pointer}: additionalProperties"));
                }
            }
        }
        if let Some(items) = value.as_array() {
            let count = items.len() as u64;
            if schema["minItems"].as_u64().is_some_and(|n| count < n)
                || schema["maxItems"].as_u64().is_some_and(|n| count > n)
            {
                errors.push(format!("{path}: items range"));
            }
            if let Some(child) = schema.get("items") {
                for (i, item) in items.iter().enumerate() {
                    visit(child, item, &format!("{path}/{i}"), errors);
                }
            }
        }
        if let Some(text) = value.as_str() {
            let count = text.chars().count() as u64;
            if schema["minLength"].as_u64().is_some_and(|n| count < n)
                || schema["maxLength"].as_u64().is_some_and(|n| count > n)
            {
                errors.push(format!("{path}: length range"));
            }
        }
        if let Some(number) = value.as_f64() {
            if schema["minimum"].as_f64().is_some_and(|n| number < n)
                || schema["maximum"].as_f64().is_some_and(|n| number > n)
            {
                errors.push(format!("{path}: numeric range"));
            }
        }
    }
    let mut errors = Vec::new();
    visit(schema, value, "", &mut errors);
    errors.truncate(100);
    errors
}

fn escape_pointer(value: &str) -> String {
    value.replace('~', "~0").replace('/', "~1")
}

pub(crate) fn normalize_task_contract(body: &Value) -> Result<Value> {
    let objective = body["objective"].as_str().unwrap_or("");
    if objective.len() > 100_000 {
        return Err(AppError::bad(
            "invalid_objective",
            "任务目标不能超过 100 KB",
        ));
    }
    for key in ["input_schema", "output_schema"] {
        if let Some(schema) = body.get(key).filter(|v| !v.is_null()) {
            validate_schema(schema)?;
        }
    }
    if body["input_schema"]
        .get("type")
        .is_some_and(|v| v != "object")
    {
        return Err(AppError::bad(
            "invalid_input_schema",
            "输入 Schema 根类型须为 object",
        ));
    }
    let bindings = body.get("bindings").cloned().unwrap_or_else(|| json!({}));
    let bindings_object = bindings.as_object().ok_or_else(|| {
        AppError::bad(
            "invalid_bindings",
            "bindings 须为变量名到 JSON Pointer 的对象",
        )
    })?;
    for (name, pointer) in bindings_object {
        if name.is_empty()
            || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            || !pointer.as_str().is_some_and(valid_pointer)
        {
            return Err(AppError::bad(
                "invalid_binding",
                "变量名仅支持字母、数字和下划线，路径须为 JSON Pointer",
            ));
        }
    }
    if body.get("reference_policy").is_some_and(|v| !v.is_string()) {
        return Err(AppError::bad(
            "invalid_reference_policy",
            "标杆策略须为字符串",
        ));
    }
    let policy = body["reference_policy"].as_str().unwrap_or("single");
    if !["single", "field_requirements"].contains(&policy) {
        return Err(AppError::bad(
            "unsupported_reference_policy",
            "当前支持 single 或 field_requirements 标杆策略",
        ));
    }
    let normalization = body
        .get("normalization")
        .cloned()
        .unwrap_or_else(|| json!({}));
    let object = normalization
        .as_object()
        .ok_or_else(|| AppError::bad("invalid_normalization", "normalization 须为对象"))?;
    for (key, value) in object {
        if !matches!(
            (key.as_str(), value.as_str()),
            ("object_key_order", Some("insensitive"))
                | ("array_order", Some("ordered"))
                | ("null_policy", Some("distinct"))
        ) {
            return Err(AppError::bad(
                "unsupported_normalization",
                "仅支持对象键无序、数组有序、空值与缺失区分；数值容差在指标中设置",
            ));
        }
    }
    let mut requirements = body
        .get("requirements")
        .cloned()
        .unwrap_or_else(|| json!([]));
    let mut ids = BTreeSet::new();
    for item in requirements
        .as_array_mut()
        .filter(|items| items.len() <= 200)
        .ok_or_else(|| {
            AppError::bad("invalid_requirements", "requirements 须为最多 200 项的数组")
        })?
    {
        let key = required(item, "id")?.to_owned();
        required(item, "description")?;
        if key.starts_with("reference:")
            || !ids.insert(key)
            || !item["severity"].as_str().unwrap_or("normal").eq("normal")
                && item["severity"] != "critical"
        {
            return Err(AppError::bad(
                "invalid_requirement",
                "要求 id 须唯一，severity 为 normal 或 critical",
            ));
        }
        for refs_key in ["source_refs", "reference_refs"] {
            if let Some(refs) = item.get(refs_key) {
                for reference in refs
                    .as_array()
                    .ok_or_else(|| AppError::bad("invalid_evidence", "证据须为数组"))?
                {
                    if !reference["pointer"].as_str().is_some_and(valid_pointer) {
                        return Err(AppError::bad(
                            "invalid_evidence",
                            "证据 pointer 须为 JSON Pointer",
                        ));
                    }
                    if reference.get("start").is_some() || reference.get("end").is_some() {
                        let start = reference["start"].as_u64().ok_or_else(|| {
                            AppError::bad("invalid_evidence", "证据字符范围须为非负整数")
                        })?;
                        let end = reference["end"].as_u64().ok_or_else(|| {
                            AppError::bad("invalid_evidence", "证据字符范围须为非负整数")
                        })?;
                        if start > end {
                            return Err(AppError::bad(
                                "invalid_evidence",
                                "证据字符范围起点大于终点",
                            ));
                        }
                    }
                }
            }
        }
        item["origin"] = json!("user_provided");
        item["review_state"] = json!("confirmed");
        if item.get("severity").is_none() {
            item["severity"] = json!("normal");
        }
    }
    let mut contract = json!({"schema_version":1,"name":body["name"].as_str().unwrap_or("任务契约"),"objective":objective,"input_schema":body["input_schema"],"output_schema":body["output_schema"],"bindings":bindings,"reference_policy":policy,"normalization":normalization,"requirements":requirements,"evaluation_suite_id":body["evaluation_suite_id"],"split_policy":{"group_isolation":true,"test_access":"final_only"}});
    if objective.trim().is_empty() {
        contract["schema_version"] = json!(2);
        contract.as_object_mut().unwrap().remove("objective");
    }
    contract["hash"] = json!(hash(&contract));
    Ok(contract)
}

fn walk_features(value: &Value, depth: usize, feature: &mut [usize; 4]) {
    feature[1] = feature[1].max(depth);
    match value {
        Value::Object(object) => {
            for value in object.values() {
                walk_features(value, depth + 1, feature);
            }
        }
        Value::Array(items) => {
            feature[3] += items.len();
            for value in items {
                walk_features(value, depth + 1, feature);
            }
        }
        Value::String(text) => {
            feature[0] += text.chars().count();
            feature[2] += 1;
        }
        _ => feature[2] += 1,
    }
}

fn reference_leaves(value: &Value, pointer: &str, leaves: &mut Vec<Value>) {
    match value {
        Value::Object(object) if !object.is_empty() => for (key, value) in object { reference_leaves(value, &format!("{pointer}/{}", escape_pointer(key)), leaves); },
        Value::Array(items) if !items.is_empty() => for (i, value) in items.iter().enumerate() { reference_leaves(value, &format!("{pointer}/{i}"), leaves); },
        _ => leaves.push(json!({"id":format!("reference:{}", pointer),"kind":"reference_value","description":format!("标杆字段 {pointer}"),"reference_refs":[{"pointer":pointer,"value_hash":hash(value)}],"expected":value,"severity":"normal","checker":"unassigned","origin":"deterministic_reference","review_state":"unreviewed"})),
    }
}

fn reference_errors(requirement: &Value, sample: &Value) -> Vec<String> {
    let mut errors = Vec::new();
    for (key, root) in [("source_refs", "input"), ("reference_refs", "target")] {
        if let Some(refs) = requirement[key].as_array() {
            for reference in refs {
                let pointer = reference["pointer"].as_str().unwrap_or("");
                let value = sample[root].pointer(pointer);
                let valid = value.is_some_and(|value| {
                    let selected = if let (Some(start), Some(end)) =
                        (reference["start"].as_u64(), reference["end"].as_u64())
                    {
                        let Some(text) = value.as_str() else {
                            return false;
                        };
                        if end > text.chars().count() as u64 {
                            return false;
                        }
                        Value::String(
                            text.chars()
                                .skip(start as usize)
                                .take((end - start) as usize)
                                .collect(),
                        )
                    } else {
                        value.clone()
                    };
                    reference
                        .get("text")
                        .is_none_or(|expected| &selected == expected)
                });
                if !valid {
                    errors.push(format!(
                        "{}:{root}{pointer}",
                        requirement["id"].as_str().unwrap_or("")
                    ));
                }
            }
        }
    }
    errors
}

pub(crate) fn analyze_samples(snapshot: &Value, contract: &Value, split: &str) -> Result<Value> {
    if !["optimization", "validation", "test"].contains(&split) {
        return Err(AppError::bad("invalid_split", "分析须选择单一数据划分"));
    }
    let all = snapshot["samples"]
        .as_array()
        .ok_or_else(|| AppError::bad("invalid_snapshot", "快照缺少样本"))?;
    let content_hash = hash(&snapshot["samples"]);
    if snapshot["hash"]
        .as_str()
        .is_some_and(|saved| saved != content_hash)
    {
        return Err(AppError::bad(
            "snapshot_hash_mismatch",
            "数据快照哈希不一致",
        ));
    }
    let mut sample_ids = BTreeSet::new();
    let mut group_splits = BTreeMap::<String, String>::new();
    for sample in all {
        let key = required(sample, "id")?;
        let group = required(sample, "group_key")?;
        let sample_split = required(sample, "split")?;
        if !["optimization", "validation", "test"].contains(&sample_split)
            || !sample_ids.insert(key)
        {
            return Err(AppError::bad(
                "invalid_snapshot",
                "快照包含重复 id 或非法划分",
            ));
        }
        if group_splits
            .insert(group.to_owned(), sample_split.to_owned())
            .is_some_and(|previous| previous != sample_split)
        {
            return Err(AppError::bad(
                "group_leakage",
                "同一 group_key 不能跨数据划分",
            ));
        }
    }
    let samples: Vec<_> = all
        .iter()
        .filter(|sample| sample["split"] == split)
        .collect();
    if samples.is_empty() {
        return Err(AppError::bad(
            "empty_split",
            format!("{split} 数据划分为空"),
        ));
    }
    let mut features = Vec::new();
    let mut requirements = Vec::new();
    let mut groups = BTreeSet::new();
    let mut fields = BTreeMap::<String, usize>::new();
    let mut duplicate_inputs = BTreeMap::<String, Vec<Value>>::new();
    let mut invalid_count = 0;
    let mut missing_reference_count = 0;
    for sample in samples {
        let input = &sample["input"];
        let input_object = input
            .as_object()
            .filter(|v| !v.is_empty())
            .ok_or_else(|| AppError::bad("invalid_input", "输入须为非空对象"))?;
        groups.insert(sample["group_key"].as_str().unwrap_or(""));
        for field in input_object.keys() {
            *fields.entry(field.clone()).or_default() += 1;
        }
        duplicate_inputs
            .entry(hash(input))
            .or_default()
            .push(sample["id"].clone());
        let mut feature = [0usize; 4];
        walk_features(input, 0, &mut feature);
        let schema_failures = if contract["input_schema"].is_object() {
            schema_errors(&contract["input_schema"], input)
        } else {
            Vec::new()
        };
        let missing_bindings: Vec<_> = contract["bindings"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(_, pointer)| input.pointer(pointer.as_str().unwrap_or("")).is_none())
            .map(|(key, _)| key.clone())
            .collect();
        let mut items = contract["requirements"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let evidence_errors: Vec<_> = items
            .iter()
            .flat_map(|requirement| reference_errors(requirement, sample))
            .collect();
        let mut leaves = Vec::new();
        if sample["target"].as_object().is_some_and(|v| !v.is_empty()) {
            reference_leaves(&sample["target"], "", &mut leaves);
        } else {
            missing_reference_count += 1;
        }
        let reference_count = leaves.len();
        items.extend(leaves);
        if !schema_failures.is_empty()
            || !missing_bindings.is_empty()
            || !evidence_errors.is_empty()
        {
            invalid_count += 1;
        }
        features.push(json!({"sample_id":sample["id"],"group_key":sample["group_key"],"input_bytes":input.to_string().len(),"text_characters":feature[0],"json_depth":feature[1],"leaf_count":feature[2],"array_items":feature[3],"reference_leaf_count":reference_count,"missing_bindings":missing_bindings,"input_schema_valid":schema_failures.is_empty(),"schema_errors":schema_failures,"evidence_errors":evidence_errors}));
        requirements.push(json!({"sample_id":sample["id"],"input_hash":hash(input),"reference_hash":hash(&sample["target"]),"items":items}));
    }
    let duplicates: Vec<_> = duplicate_inputs
        .into_values()
        .filter(|ids| ids.len() > 1)
        .collect();
    let mut result = json!({"schema_version":1,"analysis_method":"deterministic_rules","analyzer_version":"task-data-v1","dataset_snapshot_id":snapshot["id"],"snapshot_hash":content_hash,"task_contract_id":contract["id"],"task_contract_hash":contract["hash"],"split":split,"sample_count":features.len(),"sample_features":features,"requirements":requirements,"coverage":{"group_count":groups.len(),"field_presence":fields,"invalid_sample_count":invalid_count,"missing_reference_count":missing_reference_count,"duplicate_input_groups":duplicates},"evidence_index_unit":"unicode_scalar"});
    result["hash"] = json!(hash(&result));
    Ok(result)
}

impl AppState {
    pub async fn create_task_contract(&self, body: Value) -> Result<Value> {
        let mut value = normalize_task_contract(&body)?;
        if let Some(suite) = value["evaluation_suite_id"].as_str() {
            self.evaluation_suite(suite).await?;
        }
        value["id"] = json!(id());
        value["version"] = json!(1);
        value["created_at"] = json!(now());
        self.put("task_contract", &value).await?;
        Ok(value)
    }

    pub async fn analyze_dataset(&self, body: Value) -> Result<Value> {
        if body.get("split").is_some_and(|v| !v.is_string()) {
            return Err(AppError::bad("invalid_split", "分析须选择单一数据划分"));
        }
        let snapshot = self
            .entity("snapshot", required(&body, "dataset_snapshot_id")?)
            .await?;
        let contract = self
            .entity("task_contract", required(&body, "task_contract_id")?)
            .await?;
        let mut result = analyze_samples(
            &snapshot,
            &contract,
            body["split"].as_str().unwrap_or("optimization"),
        )?;
        let key = format!("analysis-{}", result["hash"].as_str().unwrap());
        // Deterministic identity makes repeated analyses read the same frozen result.
        match self.entity("dataset_analysis", &key).await {
            Ok(existing) => return Ok(existing),
            Err(error) if error.0 == axum::http::StatusCode::NOT_FOUND => {}
            Err(error) => return Err(error),
        }
        result["id"] = json!(key);
        result["created_at"] = json!(now());
        sqlx::query("INSERT INTO entities(id,kind,body,created_at) VALUES(?,'dataset_analysis',?,?) ON CONFLICT(kind,id) DO NOTHING")
            .bind(&key).bind(result.to_string()).bind(result["created_at"].as_str()).execute(&self.db).await?;
        self.entity("dataset_analysis", &key).await
    }
}
