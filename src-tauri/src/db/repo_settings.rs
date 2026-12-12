use std::collections::HashMap;

use chrono::Utc;
use rusqlite::params;

use crate::db::models::PromptTemplateItem;
use crate::db::pool::DbManager;
use crate::error::AppResult;

pub fn get_all_settings(db: &DbManager) -> AppResult<HashMap<String, serde_json::Value>> {
    db.read(|conn| {
        let mut stmt = conn.prepare("SELECT key, value_json FROM app_settings")?;
        let rows = stmt.query_map([], |row| {
            let k: String = row.get(0)?;
            let v: String = row.get(1)?;
            Ok((k, v))
        })?;
        let mut map = HashMap::new();
        for item in rows {
            let (k, v) = item?;
            match serde_json::from_str::<serde_json::Value>(&v) {
                Ok(parsed) => {
                    map.insert(k, parsed);
                }
                Err(e) => {
                    // 不记值（设置项可能含用户数据），只记键名与错误，排查时能定位到回落默认值的原因
                    crate::logging::log_error(
                        "settings",
                        "corrupt_json",
                        "设置项 JSON 解析失败，已回落默认值",
                        serde_json::json!({ "key": k, "error": e.to_string() }),
                    );
                }
            }
        }
        Ok(map)
    })
}

pub fn set_setting(db: &DbManager, key: String, value: serde_json::Value) -> AppResult<()> {
    db.write(move |conn| {
        let now = Utc::now().to_rfc3339();
        conn.execute(
            "INSERT INTO app_settings (key, value_json, updated_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET
               value_json = excluded.value_json,
               updated_at = excluded.updated_at",
            params![key, value.to_string(), now],
        )?;
        Ok(())
    })
}

pub fn list_prompt_templates(db: &DbManager) -> AppResult<Vec<PromptTemplateItem>> {
    db.read(|conn| {
        let mut stmt = conn.prepare(
            "SELECT id, name, category, system_prompt, user_prompt, is_builtin, updated_at
             FROM prompt_templates
             ORDER BY is_builtin DESC, id = ?1, name ASC",
        )?;
        let rows = stmt.query_map([super::schema::MATURE_TEMPLATE_ID], |row| {
            Ok(PromptTemplateItem {
                id: row.get(0)?,
                name: row.get(1)?,
                category: row.get(2)?,
                system_prompt: row.get(3)?,
                user_prompt: row.get(4)?,
                is_builtin: row.get::<_, i64>(5)? != 0,
                updated_at: row.get(6)?,
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    })
}
