use chrono::Utc;
use rusqlite::{params, Row};
use uuid::Uuid;

use crate::db::models_workbench::{CreateIssueMarkerInput, IssueMarkerItem, UpdateIssueMarkerInput};
use crate::db::pool::DbManager;
use crate::error::{AppError, AppResult};

fn validate_kind(kind: &str) -> AppResult<()> {
    if !matches!(kind, "translation" | "inpaint" | "typeset" | "ocr" | "other") {
        return Err(AppError::Validation(format!("无效的问题打点类型: {kind}")));
    }
    Ok(())
}

fn validate_state(state: &str) -> AppResult<()> {
    if !matches!(state, "open" | "resolved") {
        return Err(AppError::Validation(format!("无效的问题打点状态: {state}")));
    }
    Ok(())
}

fn map_issue(row: &Row<'_>) -> rusqlite::Result<IssueMarkerItem> {
    Ok(IssueMarkerItem {
        id: row.get(0)?,
        book_id: row.get(1)?,
        page_id: row.get(2)?,
        region_id: row.get(3)?,
        pos_x: row.get(4)?,
        pos_y: row.get(5)?,
        kind: row.get(6)?,
        note: row.get(7)?,
        state: row.get(8)?,
        created_at: row.get(9)?,
        resolved_at: row.get(10)?,
    })
}

pub fn list_issue_markers(
    db: &DbManager,
    book_id: &str,
    page_id: Option<&str>,
    state: Option<&str>,
) -> AppResult<Vec<IssueMarkerItem>> {
    if let Some(st) = state.filter(|s| !s.is_empty()) {
        validate_state(st)?;
    }
    db.read(|conn| {
        let mut stmt = conn.prepare(
            "SELECT id, book_id, page_id, region_id, pos_x, pos_y, kind, note, state, created_at, resolved_at
             FROM issue_markers
             WHERE book_id = ?1
               AND (?2 IS NULL OR page_id = ?2)
               AND (?3 IS NULL OR state = ?3)
             ORDER BY CASE state WHEN 'open' THEN 0 ELSE 1 END, created_at DESC",
        )?;
        let pid_opt = page_id.filter(|s| !s.is_empty());
        let st_opt = state.filter(|s| !s.is_empty());
        let rows = stmt.query_map(params![book_id, pid_opt, st_opt], map_issue)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    })
}

pub fn create_issue_marker(db: &DbManager, input: CreateIssueMarkerInput) -> AppResult<IssueMarkerItem> {
    validate_kind(&input.kind)?;
    let px = input.pos_x.map(|v| v.clamp(0.0, 1.0));
    let py = input.pos_y.map(|v| v.clamp(0.0, 1.0));
    let id = Uuid::new_v4().to_string();
    let now = Utc::now().to_rfc3339();
    let note = input.note.trim().to_string();
    let region_id = input.region_id.filter(|s| !s.is_empty());

    db.write(move |conn| {
        let belongs: i64 = conn.query_row(
            "SELECT COUNT(*) FROM pages WHERE id = ?1 AND book_id = ?2",
            params![input.page_id, input.book_id],
            |r| r.get(0),
        )?;
        if belongs == 0 {
            return Err(AppError::NotFound("目标页面不属于当前书籍或不存在".to_string()));
        }
        if let Some(ref rid) = region_id {
            let reg_ok: i64 = conn.query_row(
                "SELECT COUNT(*) FROM regions WHERE id = ?1 AND page_id = ?2",
                params![rid, input.page_id],
                |r| r.get(0),
            )?;
            if reg_ok == 0 {
                return Err(AppError::Validation("关联气泡不存在或不属于当前页面".to_string()));
            }
        }
        conn.execute(
            "INSERT INTO issue_markers (id, book_id, page_id, region_id, pos_x, pos_y, kind, note, state, created_at, resolved_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'open', ?9, NULL)",
            params![id, input.book_id, input.page_id, region_id, px, py, input.kind, note, now],
        )?;
        conn.query_row(
            "SELECT id, book_id, page_id, region_id, pos_x, pos_y, kind, note, state, created_at, resolved_at
             FROM issue_markers WHERE id = ?1",
            params![id],
            map_issue,
        )
        .map_err(AppError::from)
    })
}

pub fn update_issue_marker(db: &DbManager, input: UpdateIssueMarkerInput) -> AppResult<IssueMarkerItem> {
    validate_kind(&input.kind)?;
    validate_state(&input.state)?;
    let now = Utc::now().to_rfc3339();
    let resolved_at = (input.state == "resolved").then(|| now.clone());
    let note = input.note.trim().to_string();

    db.write(move |conn| {
        let affected = conn.execute(
            "UPDATE issue_markers SET kind = ?1, note = ?2, state = ?3, resolved_at = ?4 WHERE id = ?5",
            params![input.kind, note, input.state, resolved_at, input.id],
        )?;
        if affected == 0 {
            return Err(AppError::NotFound("目标问题标记不存在".to_string()));
        }
        conn.query_row(
            "SELECT id, book_id, page_id, region_id, pos_x, pos_y, kind, note, state, created_at, resolved_at
             FROM issue_markers WHERE id = ?1",
            params![input.id],
            map_issue,
        )
        .map_err(AppError::from)
    })
}

pub fn delete_issue_marker(db: &DbManager, id: String) -> AppResult<()> {
    db.write(move |conn| {
        let affected = conn.execute("DELETE FROM issue_markers WHERE id = ?1", params![id])?;
        if affected == 0 {
            return Err(AppError::NotFound("目标问题标记不存在".to_string()));
        }
        Ok(())
    })
}
