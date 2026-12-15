use chrono::Utc;
use rusqlite::{params, Transaction};

use crate::db::pool::DbManager;
use crate::error::AppResult;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BranchState {
    Pending,
    Done,
    Skipped,
    Failed,
}

impl BranchState {
    pub fn parse(s: &str) -> Self {
        match s {
            "done" => Self::Done,
            "skipped" => Self::Skipped,
            "failed" => Self::Failed,
            _ => Self::Pending,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Done => "done",
            Self::Skipped => "skipped",
            Self::Failed => "failed",
        }
    }
}

pub fn derive_branch_outcome(translate_status: &str, inpaint_status: &str) -> (&'static str, Option<&'static str>) {
    use BranchState::*;
    match (BranchState::parse(translate_status), BranchState::parse(inpaint_status)) {
        (Failed, Failed) => ("failed", Some("translate,inpaint")),
        (Failed, _) => ("failed", Some("translate")),
        (_, Failed) => ("failed", Some("inpaint")),
        (Done | Skipped, Done | Skipped) => ("done", None),
        (Done | Skipped, _) => ("translated", None),
        (_, Done | Skipped) => ("inpainted", None),
        _ => ("ocr_done", None),
    }
}

/// 检测/OCR 阶段推进时，重置双分支为 pending，防止失败重试时读取旧的 done 跳过翻/擦
pub fn update_page_mid_status(db: &DbManager, page_id: String, status: String) -> AppResult<()> {
    db.write(move |conn| {
        let now = Utc::now().to_rfc3339();
        conn.execute(
            "UPDATE pages
             SET status = ?1, translate_status = 'pending', inpaint_status = 'pending',
                 error_stage = NULL, error_message = NULL, updated_at = ?2
             WHERE id = ?3",
            params![status, now, page_id],
        )?;
        Ok(())
    })
}

/// 5A 翻译分支完成后独立落盘，并与当前擦除分支状态合成页级 status
pub fn update_page_translate_result(
    db: &DbManager,
    page_id: String,
    translate_status: BranchState,
    error_msg: Option<String>,
) -> AppResult<()> {
    let tr_str = translate_status.as_str().to_string();
    db.write(move |conn| {
        let now = Utc::now().to_rfc3339();
        let tx = conn.transaction()?;
        set_translate_state(&tx, &page_id, &tr_str, error_msg, &now)?;
        tx.commit()?;
        Ok(())
    })
}

/// 在事务内落盘翻译分支状态，并与当前擦除分支状态合成页级 status
pub(crate) fn set_translate_state(tx: &Transaction<'_>, page_id: &str, tr_str: &str, error_msg: Option<String>, now: &str) -> AppResult<()> {
    let (inp_status, old_err): (String, Option<String>) = tx.query_row(
        "SELECT inpaint_status, error_message FROM pages WHERE id = ?1",
        params![page_id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let (final_status, err_stage) = derive_branch_outcome(tr_str, &inp_status);
    let merged_err = merge_branch_error(true, error_msg, inp_status == "failed", old_err);
    tx.execute(
        "UPDATE pages SET status = ?1, translate_status = ?2, error_stage = ?3, error_message = ?4, updated_at = ?5 WHERE id = ?6",
        params![final_status, tr_str, err_stage, merged_err, now, page_id],
    )?;
    Ok(())
}

/// 在同一事务内写回一页译文并落盘翻译分支状态：两步要么都生效、要么都不生效，
/// 不会留下「译文已写入、页面仍是 pending」的半完成状态（那会让漏翻的页面从「重跑失败页」里消失）
pub fn commit_page_translation(
    db: &DbManager,
    page_id: String,
    pairs: Vec<(String, String)>,
    translate_status: BranchState,
    error_msg: Option<String>,
) -> AppResult<()> {
    let tr_str = translate_status.as_str().to_string();
    db.write(move |conn| {
        let now = Utc::now().to_rfc3339();
        let tx = conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                "UPDATE regions SET translated_text = ?1,
                 style_json = json_remove(CASE WHEN json_valid(style_json) THEN style_json ELSE '{}' END, '$.translation_pending', '$.review_status', '$.review_hash'),
                 updated_at = ?2 WHERE id = ?3 AND translation_locked = 0 AND (manual_edited = 0 OR trim(translated_text) = '')",
            )?;
            for (rid, txt) in &pairs {
                stmt.execute(params![txt, now, rid])?;
            }
        }
        set_translate_state(&tx, &page_id, &tr_str, error_msg, &now)?;
        tx.commit()?;
        Ok(())
    })
}

/// 5B 擦除分支完成后独立落盘，并与当前翻译分支状态合成页级 status
pub fn update_page_inpaint_result(
    db: &DbManager,
    page_id: String,
    inpaint_status: BranchState,
    clean_image_path: Option<String>,
    error_msg: Option<String>,
) -> AppResult<()> {
    let inp_str = inpaint_status.as_str().to_string();
    db.write(move |conn| {
        let now = Utc::now().to_rfc3339();
        let tx = conn.transaction()?;
        let (tr_status, old_err): (String, Option<String>) = tx.query_row(
            "SELECT translate_status, error_message FROM pages WHERE id = ?1",
            params![page_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let (final_status, err_stage) = derive_branch_outcome(&tr_status, &inp_str);
        let merged_err = merge_branch_error(false, error_msg, tr_status == "failed", old_err);
        tx.execute(
            "UPDATE pages
             SET status = ?1, inpaint_status = ?2, clean_image_path = COALESCE(?3, clean_image_path),
                 error_stage = ?4, error_message = ?5, updated_at = ?6
             WHERE id = ?7",
            params![final_status, inp_str, clean_image_path, err_stage, merged_err, now, page_id],
        )?;
        tx.commit()?;
        Ok(())
    })
}

fn merge_branch_error(is_translate: bool, cur_err: Option<String>, other_failed: bool, old_err: Option<String>) -> Option<String> {
    let mut parts: Vec<String> = old_err
        .unwrap_or_default()
        .split(" | ")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .filter(|s| {
            let own = if is_translate {
                s.starts_with("翻译失败") || s.contains("漏翻") || s.starts_with("写回译文失败")
            } else {
                s.starts_with("擦除失败")
            };
            !own && (other_failed || s.contains("漏翻"))
        })
        .map(ToString::to_string)
        .collect();
    if let Some(cur) = cur_err.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
        if !parts.contains(&cur) {
            parts.push(cur);
        }
    }
    (!parts.is_empty()).then(|| parts.join(" | "))
}

/// 保留用于整页汇总更新与单元测试验证
pub fn update_page_branch_results(
    db: &DbManager,
    page_id: String,
    translate_status: String,
    inpaint_status: String,
    clean_image_path: Option<String>,
    error_msg: Option<String>,
) -> AppResult<()> {
    db.write(move |conn| {
        let now = Utc::now().to_rfc3339();
        let (final_status, err_stage) = derive_branch_outcome(&translate_status, &inpaint_status);
        conn.execute(
            "UPDATE pages
             SET status = ?1, translate_status = ?2, inpaint_status = ?3,
                 clean_image_path = COALESCE(?4, clean_image_path),
                 error_stage = ?5, error_message = ?6, updated_at = ?7
             WHERE id = ?8",
            params![final_status, translate_status, inpaint_status, clean_image_path, err_stage, error_msg, now, page_id],
        )?;
        Ok(())
    })
}

pub fn update_page_inpaint_done(db: &DbManager, page_id: String, clean_image_path: String) -> AppResult<()> {
    update_page_inpaint_result(db, page_id, BranchState::Done, Some(clean_image_path), None)
}

/// 首擦完成前执行单框重擦时仅刷新底图路径，不误标整页 inpaint_status 为 done
pub fn update_page_clean_path_only(db: &DbManager, page_id: String, clean_image_path: String) -> AppResult<()> {
    db.write(move |conn| {
        let now = Utc::now().to_rfc3339();
        conn.execute(
            "UPDATE pages SET clean_image_path = ?1, updated_at = ?2 WHERE id = ?3",
            params![clean_image_path, now, page_id],
        )?;
        Ok(())
    })
}

pub fn mark_page_failed(db: &DbManager, page_id: String, stage: String, message: String) -> AppResult<()> {
    db.write(move |conn| {
        let now = Utc::now().to_rfc3339();
        if matches!(stage.as_str(), "detect" | "ocr") {
            conn.execute(
                "UPDATE pages
                 SET status = 'failed', translate_status = 'pending', inpaint_status = 'pending',
                     error_stage = ?1, error_message = ?2, updated_at = ?3
                 WHERE id = ?4",
                params![stage, message, now, page_id],
            )?;
        } else {
            conn.execute(
                "UPDATE pages SET status = 'failed', error_stage = ?1, error_message = ?2, updated_at = ?3 WHERE id = ?4",
                params![stage, message, now, page_id],
            )?;
        }
        Ok(())
    })
}

/// 已完成擦除、等待翻译是错峰队列的正常断点。仅回滚旧版自动合成的失败标记。
pub fn recover_interrupted_pages(db: &DbManager) -> AppResult<usize> {
    db.write(move |conn| {
        let now = Utc::now().to_rfc3339();
        let tx = conn.transaction()?;
        tx.execute(
            "UPDATE pages SET status='inpainted', translate_status='pending',
                error_message=NULL, error_stage=NULL
             WHERE status='failed' AND translate_status='failed' AND inpaint_status='done'
               AND error_stage='interrupted' AND error_message='上次运行异常中断，可一键重跑失败页'",
            [],
        )?;
        let affected = tx.execute(
            "UPDATE pages
             SET status = 'failed',
                 translate_status = CASE WHEN translate_status = 'pending' THEN 'failed' ELSE translate_status END,
                 inpaint_status = CASE WHEN inpaint_status = 'pending' THEN 'failed' ELSE inpaint_status END,
                 error_stage = CASE status WHEN 'detected' THEN 'ocr' ELSE COALESCE(error_stage, 'interrupted') END,
                 error_message = COALESCE(error_message, '上次运行异常中断，可一键重跑失败页'),
                 updated_at = ?1
             WHERE status IN ('detected', 'ocr_done', 'translated', 'inpainted')
               AND NOT (status='inpainted' AND inpaint_status='done' AND translate_status='pending'
                        AND error_stage IS NULL AND error_message IS NULL)",
            params![now],
        )?;
        tx.commit()?;
        Ok(affected)
    })
}

/// 局部 OCR 错误在两条分支写回后记录，保留已经完成的分支进度。
pub fn mark_partial_ocr_failure(db: &DbManager, page_id: String, message: String) -> AppResult<()> {
    db.write(move |conn| {
        conn.execute(
            "UPDATE pages SET status='failed', error_stage='ocr', error_message=?1, updated_at=?2 WHERE id=?3",
            params![message, Utc::now().to_rfc3339(), page_id],
        )?;
        Ok(())
    })
}
