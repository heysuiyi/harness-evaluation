use crate::{AppError, AppState, Result, hash, id, now, validation};
use serde_json::{Value, json};

fn version_record(
    prompt_id: &str,
    body: &Value,
    origin: &str,
    number: i64,
    parent: Value,
) -> Result<Value> {
    let content = validation::required(body, "content")?;
    let reason = validation::required(body, "change_reason")?;
    let variables = validation::variables(content)?;
    let mut value = json!({"id":id(),"prompt_id":prompt_id,"number":number,"content":content,"parent_id":parent,
        "change_reason":reason,"variables":variables,"hash":hash(&json!(content)),"origin":origin,"created_at":now()});
    if origin.starts_with("optimizer:") || origin.starts_with("initializer:") || origin == "copy" {
        for field in ["blocks", "patch", "examples"] {
            if let Some(v) = body.get(field) {
                value[field] = v.clone();
            }
        }
        value["hash"] = json!(hash(&json!([content, value["examples"], value["blocks"]])));
    }
    value["static_features"] = json!({"characters":content.chars().count(),"bytes":content.len(),"variable_count":variables.len(),"example_count":value["examples"].as_array().map_or(0,Vec::len)});
    Ok(value)
}

impl AppState {
    pub(crate) async fn create_prompt(&self, body: &Value) -> Result<Value> {
        let group = body
            .get("experiment_group_id")
            .map(|v| {
                v.as_str()
                    .ok_or_else(|| AppError::bad("invalid_group", "实验组 ID 须为字符串"))
            })
            .transpose()?;
        if let Some(group) = group {
            self.group(group).await?;
        }
        let name = validation::required(body, "name")?;
        let prompt_id = id();
        let version = version_record(
            &prompt_id,
            body,
            if body["source_version_id"].is_string() {
                "copy"
            } else {
                "manual"
            },
            1,
            Value::Null,
        )?;
        let prompt = json!({"id":prompt_id,"name":name,"current_version_id":version["id"],"created_at":now()});
        let mut tx = self.db.begin_with("BEGIN IMMEDIATE").await?;
        for (kind, value) in [("prompt", &prompt), ("prompt_version", &version)] {
            sqlx::query("INSERT INTO entities(id,kind,body,created_at) VALUES(?,?,?,?)")
                .bind(value["id"].as_str())
                .bind(kind)
                .bind(value.to_string())
                .bind(value["created_at"].as_str())
                .execute(&mut *tx)
                .await?;
        }
        if let Some(group) = group {
            crate::experiment_groups::own(&mut tx, group, "prompt", &prompt_id).await?;
        }
        tx.commit().await?;
        let mut detail = prompt;
        detail["versions"] = json!([version]);
        detail["activations"] = json!([]);
        Ok(detail)
    }

    pub(crate) async fn create_prompt_version(
        &self,
        prompt_id: &str,
        body: &Value,
        origin: &str,
    ) -> Result<Value> {
        let prompt = self.entity("prompt", prompt_id).await?;
        let parent = body
            .get("parent_id")
            .cloned()
            .unwrap_or(prompt["current_version_id"].clone());
        if let Some(parent_id) = parent.as_str() {
            if self.entity("prompt_version", parent_id).await?["prompt_id"] != prompt_id {
                return Err(AppError::bad("parent_mismatch", "父版本不属于当前提示词"));
            }
        } else if !parent.is_null() {
            return Err(AppError::bad("invalid_parent", "父版本须为字符串或 null"));
        }
        let mut tx = self.db.begin_with("BEGIN IMMEDIATE").await?;
        let number = sqlx::query_scalar::<_,i64>("SELECT COALESCE(MAX(json_extract(body,'$.number')),0)+1 FROM entities WHERE kind='prompt_version' AND json_extract(body,'$.prompt_id')=?")
            .bind(prompt_id).fetch_one(&mut *tx).await?;
        let value = version_record(prompt_id, body, origin, number, parent)?;
        sqlx::query("INSERT INTO entities(id,kind,body,created_at) VALUES(?,'prompt_version',?,?)")
            .bind(value["id"].as_str())
            .bind(value.to_string())
            .bind(now())
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(value)
    }
}
