use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::db::{models_pipeline::RegionItem, DbManager};
use crate::error::{AppError, AppResult};

pub(super) fn flag(r: &RegionItem, key: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(&r.style_json)
        .ok().and_then(|v| v.get(key)?.as_bool()).unwrap_or(false)
}

pub(super) fn marked(regions: &[RegionItem], key: &str) -> HashSet<String> {
    regions.iter().filter(|r| flag(r, key)).map(|r| r.id.clone()).collect()
}

// 发起工作前先记录待处理 ID，成功后才清除。进程中断或模型整批报错仍能精准恢复。
pub(super) async fn set_flags(
    db: &Arc<DbManager>, ids: Vec<String>, keys: &'static [&'static str], pending: bool,
) -> AppResult<()> {
    if ids.is_empty() { return Ok(()); }
    let db = db.clone();
    tokio::task::spawn_blocking(move || db.write(move |conn| {
        let tx = conn.transaction()?;
        for key in keys {
            let path = format!("$.{key}");
            let op = if pending { "json_set(json_object_value, ?1, json('true'))" }
                else { "json_remove(json_object_value, ?1)" };
            let expr = op.replace("json_object_value",
                "CASE WHEN json_valid(style_json) AND json_type(style_json)='object' THEN style_json ELSE '{}' END");
            let mut stmt = tx.prepare(&format!("UPDATE regions SET style_json={expr} WHERE id=?2"))?;
            for id in &ids { stmt.execute(rusqlite::params![path, id])?; }
        }
        tx.commit()?;
        Ok(())
    })).await.map_err(|e| AppError::Channel(e.to_string()))?
}

pub(super) async fn save_mask_rles(
    db: &Arc<DbManager>,
    rle_map: &HashMap<String, Vec<u8>>,
) -> AppResult<()> {
    let pairs: Vec<(String, String)> = rle_map
        .iter()
        .filter_map(|(id, bytes)| std::str::from_utf8(bytes).ok().map(|s| (id.clone(), s.to_string())))
        .collect();
    if pairs.is_empty() { return Ok(()); }
    let db = db.clone();
    tokio::task::spawn_blocking(move || db.write(move |conn| {
        let tx = conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                "UPDATE regions SET style_json=json_set(CASE WHEN json_valid(style_json) AND json_type(style_json)='object' THEN style_json ELSE '{}' END, '$.mask_rle', ?1) WHERE id=?2",
            )?;
            for (id, rle_str) in pairs {
                stmt.execute(rusqlite::params![rle_str, id])?;
            }
        }
        tx.commit()?;
        Ok(())
    })).await.map_err(|e| AppError::Channel(e.to_string()))?
}

pub(super) async fn load(db: &Arc<DbManager>, page_id: &str) -> AppResult<Vec<RegionItem>> {
    let db = db.clone();
    let id = page_id.to_owned();
    tokio::task::spawn_blocking(move || crate::db::repo_regions::list_page_regions(&db, &id))
        .await.map_err(|e| AppError::Channel(e.to_string()))?
}
