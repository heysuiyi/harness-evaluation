use crate::{AppError, Result, hash, id};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

pub fn required<'a>(body: &'a Value, key: &str) -> Result<&'a str> {
    body[key]
        .as_str()
        .filter(|v| !v.trim().is_empty())
        .ok_or_else(|| AppError::bad("missing_field", format!("缺少 {key}")))
}

pub fn import_samples(jsonl: &str, mapping: &Value) -> Result<Vec<Value>> {
    let array_lines;
    let jsonl = if jsonl.trim_start().starts_with('[') {
        let array: Vec<Value> = serde_json::from_str(jsonl)
            .map_err(|_| AppError::bad("invalid_jsonl", "JSON 须为样本对象数组"))?;
        array_lines = array
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join("\n");
        &array_lines
    } else {
        jsonl
    };
    if !mapping.is_null() && !mapping.is_object() {
        return Err(AppError::bad("invalid_mapping", "字段映射须为对象"));
    }
    let mut result = Vec::new();
    let mut ids = HashSet::new();
    let mut groups = HashMap::new();
    for (index, line) in jsonl.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let source: Value = serde_json::from_str(line).map_err(|_| {
            AppError::bad("invalid_jsonl", format!("第 {} 行不是合法 JSON", index + 1))
        })?;
        if !source.is_object() {
            return Err(AppError::bad(
                "invalid_sample",
                format!("第 {} 行须为对象", index + 1),
            ));
        }
        let mut sample = if mapping.get("input").is_some() {
            let mapped = |name: &str| -> Result<Value> {
                let mut result = serde_json::Map::new();
                let empty = serde_json::Map::new();
                let fields = mapping
                    .get(name)
                    .map(|v| {
                        v.as_object().ok_or_else(|| {
                            AppError::bad("invalid_mapping", "input/target 字段映射须为对象")
                        })
                    })
                    .transpose()?
                    .unwrap_or(&empty);
                for (key, path) in fields {
                    let path = path.as_str().ok_or_else(|| {
                        AppError::bad("invalid_mapping", "映射路径须为字段名或 JSON Pointer")
                    })?;
                    let value = if path.starts_with('/') {
                        source.pointer(path)
                    } else {
                        source.get(path)
                    };
                    let value = value.ok_or_else(|| {
                        AppError::bad(
                            "missing_mapped_field",
                            format!("第 {} 行缺少映射字段 {path}", index + 1),
                        )
                    })?;
                    result.insert(key.clone(), value.clone());
                }
                Ok(Value::Object(result))
            };
            json!({"id":source.get("id").cloned().unwrap_or_else(||json!(id())),"input":mapped("input")?,"target":mapped("target")?,"split":source.get("split").cloned().unwrap_or_else(||json!("optimization")),"group_key":source.get("group_key").cloned().unwrap_or(Value::Null),"metadata":source.get("metadata").cloned().unwrap_or_else(||json!({}))})
        } else if mapping.as_object().is_some_and(|m| !m.is_empty()) {
            let field = |name: &str| {
                source
                    .get(mapping[name].as_str().unwrap_or(name))
                    .cloned()
                    .unwrap_or(Value::Null)
            };
            json!({"id":source.get("id").cloned().unwrap_or_else(||json!(id())),"input":{"article":field("article")},"target":{"summary":field("summary"),"keywords":field("keywords")},"split":source.get("split").cloned().unwrap_or_else(||json!("optimization")),"group_key":source.get("group_key").cloned().unwrap_or(Value::Null),"metadata":source.get("metadata").cloned().unwrap_or_else(||json!({}))})
        } else {
            source
        };
        if sample.get("id").is_none() {
            sample["id"] = json!(id());
        }
        let sample_id = sample["id"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .map(str::to_owned)
            .ok_or_else(|| AppError::bad("sample_id", format!("第 {} 行缺少 id", index + 1)))?;
        if !ids.insert(sample_id.clone()) {
            return Err(AppError::bad(
                "duplicate_sample",
                format!("重复 id: {sample_id}"),
            ));
        }
        if !sample["input"].as_object().is_some_and(|input| {
            !input.is_empty() && input.keys().all(|key| !key.trim().is_empty())
        }) {
            return Err(AppError::bad(
                "invalid_input",
                format!("样本 {sample_id} 的 input 须为非空命名字段对象"),
            ));
        }
        if sample["input"]
            .as_object()
            .is_some_and(|input| input.len() == 1 && input.contains_key("article"))
            && (sample["input"]["article"].is_null()
                || sample["input"]["article"]
                    .as_str()
                    .is_some_and(|s| s.trim().is_empty()))
        {
            return Err(AppError::bad(
                "missing_article",
                format!("样本 {sample_id} 的 input.article 为空"),
            ));
        }
        if sample["input"].to_string().len() > 500_000
            || sample["target"].to_string().len() > 500_000
        {
            return Err(AppError::bad(
                "sample_too_large",
                "单个输入或参考答案不能超过 500 KB",
            ));
        }
        if sample.get("split").is_none() {
            sample["split"] = json!("optimization");
        }
        let split = sample["split"]
            .as_str()
            .ok_or_else(|| AppError::bad("invalid_split", "split 须为字符串"))?
            .to_owned();
        if !["optimization", "validation", "test"].contains(&split.as_str()) {
            return Err(AppError::bad(
                "invalid_split",
                format!("样本 {sample_id} 的 split 非法"),
            ));
        }
        if sample["group_key"].is_null() {
            sample["group_key"] = json!(sample_id);
        }
        let group = sample["group_key"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| AppError::bad("invalid_group", "group_key 须为非空字符串"))?
            .to_owned();
        if let Some(previous) = groups.insert(group, split.clone()) {
            if previous != split {
                return Err(AppError::bad(
                    "group_leakage",
                    "同一 group_key 不能跨数据划分",
                ));
            }
        }
        if sample.get("target").is_none() {
            sample["target"] = json!({});
        }
        if sample.get("metadata").is_none() {
            sample["metadata"] = json!({});
        }
        if !sample["target"].is_object() || !sample["metadata"].is_object() {
            return Err(AppError::bad(
                "invalid_sample",
                "target 与 metadata 须为对象",
            ));
        }
        if mapping.get("article").is_some()
            && let Some(keys) = sample["target"].get("keywords")
        {
            if !keys.is_null()
                && (keys.as_array().is_none()
                    || keys
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|k| k.as_str().is_none_or(|s| s.trim().is_empty())))
            {
                return Err(AppError::bad(
                    "invalid_keywords",
                    "keywords 须为非空字符串数组",
                ));
            }
        }
        sample["content_hash"] = json!(hash(&json!([sample["input"], sample["target"]])));
        result.push(sample);
        if result.len() > 10_000 {
            return Err(AppError::bad(
                "too_many_samples",
                "每次导入最多 10000 个样本",
            ));
        }
    }
    if result.is_empty() {
        return Err(AppError::bad("empty_dataset", "JSONL 至少需要一个样本"));
    }
    Ok(result)
}

pub fn workflow(nodes: &Value, edges: &Value, output_node: &str) -> Result<Vec<String>> {
    let nodes = nodes
        .as_array()
        .filter(|n| !n.is_empty() && n.len() <= 32)
        .ok_or_else(|| AppError::bad("invalid_nodes", "流程需要 1–32 个节点"))?;
    let edges = edges
        .as_array()
        .ok_or_else(|| AppError::bad("invalid_edges", "edges 须为数组"))?;
    let mut dependencies = HashMap::<String, HashSet<String>>::new();
    for node in nodes {
        let name = node["id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| AppError::bad("invalid_node_id", "节点缺少 id"))?;
        if dependencies
            .insert(name.to_owned(), HashSet::new())
            .is_some()
        {
            return Err(AppError::bad("duplicate_node", "节点 id 重复"));
        }
        match (node["type"].as_str(), node["operation"].as_str()) {
            (Some("script"), Some("clean_text" | "validate"))
            | (Some("agent"), Some("outline" | "summary" | "generate")) => {}
            (Some("script"), Some("rhai")) => crate::script_runtime::validate(node)?,
            (Some("http"), _) => crate::workflow_http::validate_node(node)?,
            _ => {
                return Err(AppError::bad(
                    "unsupported_node",
                    "script 支持 clean_text/validate/rhai；agent 支持 outline/summary/generate；http 支持请求配置",
                ));
            }
        }
        let attempts = node["max_attempts"].as_u64().unwrap_or(1);
        if !(1..=3).contains(&attempts) {
            return Err(AppError::bad("invalid_retry", "max_attempts 范围为 1–3"));
        }
    }
    if !dependencies.contains_key(output_node) {
        return Err(AppError::bad("invalid_output_node", "输出节点不存在"));
    }
    for edge in edges {
        let pair = edge
            .as_array()
            .filter(|a| a.len() == 2)
            .ok_or_else(|| AppError::bad("invalid_edge", "每条边须为 [source,target]"))?;
        let source = pair[0].as_str().unwrap_or("");
        let target = pair[1].as_str().unwrap_or("");
        if !dependencies.contains_key(source)
            || !dependencies.contains_key(target)
            || source == target
        {
            return Err(AppError::bad("invalid_edge", "依赖边引用非法节点"));
        }
        dependencies
            .get_mut(target)
            .unwrap()
            .insert(source.to_owned());
    }
    for node in nodes {
        if let Some(source) = node["input_from"].as_str() {
            if !dependencies[node["id"].as_str().unwrap()].contains(source) {
                return Err(AppError::bad(
                    "binding_edge_mismatch",
                    "input_from 必须由显式依赖边连接",
                ));
            }
        }
    }
    let mut order = Vec::<String>::new();
    loop {
        let mut ready: Vec<_> = dependencies
            .iter()
            .filter(|(name, deps)| !order.contains(name) && deps.iter().all(|d| order.contains(d)))
            .map(|(name, _)| name.clone())
            .collect();
        ready.sort();
        if ready.is_empty() {
            break;
        }
        order.extend(ready);
    }
    if order.len() != nodes.len() {
        return Err(AppError::bad("workflow_cycle", "流程包含循环依赖"));
    }
    let workflow = json!({"nodes":nodes,"edges":edges});
    for node in nodes.iter().filter(|node| node["type"] == "http") {
        let ancestors = crate::workflow_http::ancestors(&workflow, node["id"].as_str().unwrap());
        for reference in crate::workflow_http::template_references(node)? {
            if let Some(source) = reference
                .strip_prefix("nodes.")
                .and_then(|v| v.split('.').next())
            {
                if !ancestors.contains(source) {
                    return Err(AppError::bad(
                        "binding_edge_mismatch",
                        "请求模板只能引用显式依赖边连接的上游节点",
                    ));
                }
            }
        }
    }
    Ok(order)
}

pub fn variables(template: &str) -> Result<Vec<String>> {
    if template.trim().is_empty() || template.len() > 100_000 {
        return Err(AppError::bad(
            "invalid_template",
            "提示词正文须为 1–100000 字节",
        ));
    }
    let mut variables = Vec::new();
    let mut rest = template;
    while let Some(start) = rest.find("{{") {
        let after = &rest[start + 2..];
        let end = after
            .find("}}")
            .ok_or_else(|| AppError::bad("invalid_template", "模板变量未闭合"))?;
        let key = after[..end].trim();
        if key.is_empty()
            || !key
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.')
        {
            return Err(AppError::bad(
                "invalid_template",
                "变量名仅支持字母、数字、下划线及点分字段",
            ));
        }
        if !variables.iter().any(|v| v == key) {
            variables.push(key.to_owned());
        }
        rest = &after[end + 2..];
    }
    Ok(variables)
}

pub fn field<'a>(value: &'a Value, path: &str) -> Option<&'a Value> {
    let path = path.strip_prefix("$.").unwrap_or(path);
    if path.is_empty() {
        return Some(value);
    }
    let mut current = value;
    for part in path.split('.') {
        if part.is_empty() || !part.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return None;
        }
        current = current.get(part)?;
    }
    Some(current)
}

pub fn render(template: &str, input: &Value) -> Result<String> {
    variables(template)?;
    let mut rendered = String::new();
    let mut rest = template;
    while let Some(start) = rest.find("{{") {
        rendered.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let end = after.find("}}").unwrap();
        let variable = after[..end].trim();
        let value = field(input, variable).ok_or_else(|| {
            AppError::bad("missing_variable", format!("输入缺少模板变量 {variable}"))
        })?;
        rendered.push_str(&crate::text(value));
        rest = &after[end + 2..];
    }
    rendered.push_str(rest);
    Ok(rendered)
}
