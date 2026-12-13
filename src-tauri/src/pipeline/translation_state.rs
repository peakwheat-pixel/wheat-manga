use crate::db::{repo_page_status::set_translate_state, DbManager};
use crate::error::AppResult;

/// 仅消除已解决的翻译错误。不得覆盖独立的 OCR、检测和擦除状态。
pub(crate) fn reconcile(tx: &rusqlite::Transaction<'_>, pid: &str, now: &str) -> AppResult<()> {
    let (status, stage): (String, Option<String>) = tx.query_row(
        "SELECT translate_status,error_stage FROM pages WHERE id=?1",
        [pid],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    if matches!(stage.as_deref(), Some("detect" | "ocr")) {
        return Ok(());
    }
    let (review,missing):(i64,i64)=tx.query_row(
        "SELECT count(*) FILTER(WHERE json_extract(r.style_json,'$.review_status') IN ('pending','failed')),
          count(*) FILTER(WHERE json_extract(r.style_json,'$.translation_pending') OR trim(r.translated_text)='')
         FROM regions r JOIN pages p ON p.id=r.page_id JOIN books b ON b.id=p.book_id
         WHERE p.id=?1 AND trim(r.source_text)<>'' AND r.translation_locked=0 AND NOT (b.sfx_policy='skip' AND r.is_sfx)",
        [pid],|row|Ok((row.get(0)?,row.get(1)?)))?;
    if review > 0 {
        set_translate_state(
            tx,
            pid,
            "failed",
            Some(format!("翻译失败：校对未完成（{review} 处），已保留初稿")),
            now,
        )?;
    } else if missing > 0 && (status == "failed" || tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM regions WHERE page_id=?1 AND json_extract(style_json,'$.translation_pending'))",
        [pid], |row| row.get::<_,bool>(0))?) {
        set_translate_state(
            tx,
            pid,
            "failed",
            Some(format!("部分气泡漏翻（共 {missing} 处，可重试补翻）")),
            now,
        )?;
    } else if missing == 0 && matches!(status.as_str(), "pending" | "failed") {
        set_translate_state(tx, pid, "done", None, now)?;
    }
    Ok(())
}

pub fn refresh(db: &DbManager, pid: &str) -> AppResult<()> {
    let pid = pid.to_owned();
    db.write(move |c| {
        let tx = c.transaction()?;
        reconcile(&tx, &pid, &chrono::Utc::now().to_rfc3339())?;
        tx.commit()?;
        Ok(())
    })
}
