//! Read-only request evidence, scoped through the immutable owner graph.
use crate::{AppError, AppState, Result};
use axum::{Json, extract::{Path, Query, State}};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::Row;

#[derive(Default, Deserialize)]
pub struct Filter { #[serde(default)] offset: usize, #[serde(default)] search: String, #[serde(default)] status: String }

const RECORDS: &str = "SELECT 'call:'||id AS id, owner_kind, owner_id, role, status, created_at FROM control_calls UNION ALL SELECT 'attempt:'||id, 'run', run_id, 'target', status, COALESCE(json_extract(body,'$.started_at'),'') FROM attempts ORDER BY created_at DESC,id DESC";

pub async fn list(State(s): State<AppState>, Path(group): Path<String>, Query(filter): Query<Filter>) -> Result<Json<Value>> {
    s.group(&group).await?;
    let mut items = Vec::new();
    let mut access = std::collections::HashMap::new();
    let search = filter.search.to_lowercase();
    for row in sqlx::query(RECORDS).fetch_all(&s.db).await? {
        let kind: String = row.get("owner_kind");
        let owner: String = row.get("owner_id");
        let allowed = match access.get(&(kind.clone(),owner.clone())) {
            Some(allowed) => *allowed,
            None => { let allowed = s.resource_access(&group,&kind,&owner).await?; access.insert((kind.clone(),owner.clone()),allowed); allowed }
        };
        if !allowed { continue; }
        let id: String = row.get("id");
        let status: String = row.get("status");
        let role: String = row.get("role");
        if (!filter.status.is_empty() && filter.status != status) || !format!("{id} {owner} {role}").to_lowercase().contains(&search) { continue; }
        items.push(json!({"id":id,"owner_kind":kind,"owner_id":owner,"role":role,"status":status,"created_at":row.get::<String,_>("created_at")}));
    }
    let total = items.len();
    Ok(Json(json!({"total":total,"items":items.into_iter().skip(filter.offset).take(30).collect::<Vec<_>>()})))
}

pub async fn detail(State(s): State<AppState>, Path((group,key)): Path<(String,String)>) -> Result<Json<Value>> {
    s.group(&group).await?;
    let (source,id) = key.split_once(':').ok_or_else(AppError::missing)?;
    let query = match source {
        "call" => "SELECT owner_kind,owner_id,body FROM control_calls WHERE id=?",
        "attempt" => "SELECT 'run' AS owner_kind,run_id AS owner_id,body FROM attempts WHERE id=?",
        _ => return Err(AppError::missing()),
    };
    let row = sqlx::query(query).bind(id).fetch_optional(&s.db).await?.ok_or_else(AppError::missing)?;
    let kind: String = row.get("owner_kind");
    let owner: String = row.get("owner_id");
    s.require_resource(&group,&kind,&owner).await?;
    let body: Value = serde_json::from_str(row.get("body")).map_err(|_|AppError::bad("corrupt_data","请求记录无法解析"))?;
    // Deliberately exclude connector config, headers, raw provider responses and credentials.
    let mut value = json!({"id":key,"owner_kind":kind,"owner_id":owner});
    for field in ["status","created_at","started_at","finished_at","duration_ms","usage","cost","error","attempt_no","returned_model"] { value[field] = body[field].clone(); }
    if source == "call" {
        value["role"] = body["role"].clone();
        value["execution_type"] = body["connector"]["type"].clone();
        value["model"] = body["connector"]["model"].clone();
        value["request"] = json!({"prompt":body["request"]["prompt"],"input":body["request"]["input"],"operation":body["request"]["operation"]});
        value["output"] = body["output"].clone();
    } else {
        value["role"] = json!("target");
        value["execution_type"] = body["artifacts"][0]["provenance"]["connector_type"].clone();
        value["request"] = json!({"prompt":body["effective_prompt"],"input":body["input"]});
        value["output"] = body["artifacts"][0]["standardized_output"].clone();
    }
    Ok(Json(value))
}
