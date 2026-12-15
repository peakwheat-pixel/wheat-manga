use chrono::Utc;
use rusqlite::{params, Row};
use uuid::Uuid;

use crate::db::models::PromptTemplateItem;
use crate::db::models_pipeline::{GlossaryTermItem, SaveGlossaryInput, SavePromptTemplateInput};
use crate::db::pool::DbManager;
use crate::error::{AppError, AppResult};

fn map_glossary(row: &Row<'_>) -> rusqlite::Result<GlossaryTermItem> {
    Ok(GlossaryTermItem {
        id: row.get(0)?,
        book_id: row.get(1)?,
        source_term: row.get(2)?,
        target_term: row.get(3)?,
        is_do_not_translate: row.get::<_, i64>(4)? != 0,
        note: row.get(5)?,
        updated_at: row.get(6)?,
    })
}

/// 查询全局（book_id IS NULL）及当前书籍的术语表/禁翻表
pub fn list_glossary_terms(
    db: &DbManager,
    book_id: Option<&str>,
) -> AppResult<Vec<GlossaryTermItem>> {
    db.read(|conn| {
        let mut out = Vec::new();
        if let Some(bid) = book_id {
            let mut stmt = conn.prepare(
                "SELECT id, book_id, source_term, target_term, is_do_not_translate, note, updated_at
                 FROM glossary_terms
                 WHERE book_id IS NULL OR book_id = ?1
                 ORDER BY book_id DESC, updated_at DESC",
            )?;
            let rows = stmt.query_map(params![bid], map_glossary)?;
            for r in rows {
                out.push(r?);
            }
        } else {
            let mut stmt = conn.prepare(
                "SELECT id, book_id, source_term, target_term, is_do_not_translate, note, updated_at
                 FROM glossary_terms
                 WHERE book_id IS NULL
                 ORDER BY updated_at DESC",
            )?;
            let rows = stmt.query_map([], map_glossary)?;
            for r in rows {
                out.push(r?);
            }
        }
        Ok(out)
    })
}

pub fn upsert_glossary_term(
    db: &DbManager,
    input: SaveGlossaryInput,
) -> AppResult<GlossaryTermItem> {
    if input.source_term.trim().is_empty() {
        return Err(AppError::Validation("原文术语不能为空".to_string()));
    }
    if !input.is_do_not_translate && input.target_term.trim().is_empty() {
        return Err(AppError::Validation("请填写目标译名，或勾选禁翻".into()));
    }
    let id = input.id.unwrap_or_else(|| Uuid::new_v4().to_string());
    let out_id = id.clone();
    db.write(move |conn| {
        let duplicate: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM glossary_terms WHERE book_id IS ?1 AND source_term = ?2 AND id <> ?3)",
            params![input.book_id, input.source_term.trim(), id], |row| row.get(0))?;
        if duplicate {
            return Err(AppError::Validation("此范围已有同名术语，请编辑已有项".into()));
        }
        let now = Utc::now().to_rfc3339();
        conn.execute(
            "INSERT INTO glossary_terms (id, book_id, source_term, target_term, is_do_not_translate, note, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(id) DO UPDATE SET
               book_id = excluded.book_id,
               source_term = excluded.source_term,
               target_term = excluded.target_term,
               is_do_not_translate = excluded.is_do_not_translate,
               note = excluded.note,
               updated_at = excluded.updated_at",
            params![
                id,
                input.book_id,
                input.source_term.trim(),
                input.target_term.trim(),
                if input.is_do_not_translate { 1 } else { 0 },
                input.note,
                now
            ],
        )?;
        Ok(())
    })?;

    db.read(|conn| {
        Ok(conn.query_row(
            "SELECT id, book_id, source_term, target_term, is_do_not_translate, note, updated_at
             FROM glossary_terms WHERE id = ?1",
            params![out_id],
            map_glossary,
        )?)
    })
}

pub fn delete_glossary_term(db: &DbManager, id: String) -> AppResult<()> {
    db.write(move |conn| {
        let affected = conn.execute("DELETE FROM glossary_terms WHERE id = ?1", params![id])?;
        if affected == 0 {
            return Err(AppError::NotFound("术语记录不存在".to_string()));
        }
        Ok(())
    })
}

/// 批量确认自动提取的书籍术语（严格区分大小写，不误伤人工备注 'Auto: ...'）
pub fn confirm_book_auto_glossary(db: &DbManager, book_id: String) -> AppResult<usize> {
    db.write(move |conn| {
        let now = Utc::now().to_rfc3339();
        let affected = conn.execute(
            "UPDATE glossary_terms
             SET note = CASE
                    WHEN note = 'auto' THEN NULL
                    WHEN substr(note, 1, 6) = 'auto: ' THEN NULLIF(substr(note, 7), '')
                    WHEN substr(note, 1, 5) = 'auto:' THEN NULLIF(ltrim(substr(note, 6)), '')
                    ELSE note
                 END,
                 updated_at = ?2
             WHERE book_id = ?1 AND (note = 'auto' OR substr(note, 1, 5) = 'auto:')",
            params![book_id, now],
        )?;
        Ok(affected)
    })
}

/// 丢弃所有尚未确认的自动提取书籍术语（严格区分大小写）
pub fn discard_book_auto_glossary(db: &DbManager, book_id: String) -> AppResult<usize> {
    db.write(move |conn| {
        let affected = conn.execute(
            "DELETE FROM glossary_terms WHERE book_id = ?1 AND (note = 'auto' OR substr(note, 1, 5) = 'auto:')",
            params![book_id],
        )?;
        Ok(affected)
    })
}

pub fn upsert_prompt_template(
    db: &DbManager,
    input: SavePromptTemplateInput,
) -> AppResult<PromptTemplateItem> {
    if input.name.trim().is_empty() {
        return Err(AppError::Validation("模板名称不能为空".to_string()));
    }
    if !matches!(
        input.category.as_str(),
        "ja_casual" | "ko_webtoon" | "literal" | "custom"
    ) {
        return Err(AppError::Validation("无效的模板分类".to_string()));
    }
    let id = input.id.unwrap_or_else(|| Uuid::new_v4().to_string());
    let out_id = id.clone();

    db.write(move |conn| {
        let existing_builtin: Option<i64> = conn
            .query_row(
                "SELECT is_builtin FROM prompt_templates WHERE id = ?1",
                params![id],
                |r| r.get(0),
            )
            .ok();
        if existing_builtin == Some(1) {
            return Err(AppError::Validation(
                "内置模板不可覆盖修改，请新建自定义模板".to_string(),
            ));
        }
        let now = Utc::now().to_rfc3339();
        conn.execute(
            "INSERT INTO prompt_templates (id, name, category, system_prompt, user_prompt, is_builtin, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, 0, ?6)
             ON CONFLICT(id) DO UPDATE SET
               name = excluded.name,
               category = excluded.category,
               system_prompt = excluded.system_prompt,
               user_prompt = excluded.user_prompt,
               updated_at = excluded.updated_at",
            params![
                id,
                input.name.trim(),
                input.category,
                input.system_prompt,
                input.user_prompt,
                now
            ],
        )?;
        Ok(())
    })?;

    db.read(|conn| {
        Ok(conn.query_row(
            "SELECT id, name, category, system_prompt, user_prompt, is_builtin, updated_at
             FROM prompt_templates WHERE id = ?1",
            params![out_id],
            |row| {
                Ok(PromptTemplateItem {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    category: row.get(2)?,
                    system_prompt: row.get(3)?,
                    user_prompt: row.get(4)?,
                    is_builtin: row.get::<_, i64>(5)? != 0,
                    updated_at: row.get(6)?,
                })
            },
        )?)
    })
}

pub fn delete_prompt_template(db: &DbManager, id: String) -> AppResult<()> {
    db.write(move |conn| {
        let affected = conn.execute(
            "DELETE FROM prompt_templates WHERE id = ?1 AND is_builtin = 0",
            params![id],
        )?;
        if affected == 0 {
            return Err(AppError::Validation("内置模板不可删除或模板不存在".to_string()));
        }
        Ok(())
    })
}
