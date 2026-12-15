use crate::db::{models_pipeline::RegionItem, repo_page_status::set_translate_state, DbManager};
use crate::error::{AppError, AppResult};
use std::{collections::HashMap, sync::Arc};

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

/// 判定是否为纯标点/符号气泡（不含任何字母、数字或CJK文字），避免模型返回空列表引发误判漏翻
pub fn is_symbol_only_source(source: &str) -> bool {
    let trimmed = source.trim();
    !trimmed.is_empty() && !trimmed.chars().any(|c| c.is_alphanumeric())
}

/// 纯符号气泡直通文本：连续英文/日文点号（含空格间隔如 `. . .`、`· · ·`）统一转为规范双省略号 `"……"`
pub fn passthrough_symbol_text(source: &str) -> String {
    let trimmed = source.trim();
    let compact: Vec<char> = trimmed.chars().filter(|c| !c.is_whitespace()).collect();
    if compact.len() >= 2 && compact.iter().all(|c| matches!(c, '.' | '。' | '·')) {
        "……".to_string()
    } else {
        trimmed.to_string()
    }
}

pub(super) async fn save(
    db: &Arc<DbManager>,
    rows: &[&RegionItem],
    texts: &HashMap<String, String>,
    expected: Option<&HashMap<String, String>>,
    state: &'static str,
    single: bool,
) -> AppResult<()> {
    if texts.is_empty() {
        return Ok(());
    }
    let changes: Vec<_> = rows
        .iter()
        .filter_map(|r| {
            Some((
                r.id.clone(),
                r.page_id.clone(),
                r.source_text.clone(),
                expected
                    .and_then(|m| m.get(&r.id))
                    .unwrap_or(&r.translated_text)
                    .clone(),
                texts.get(&r.id)?.clone(),
                r.manual_edited,
            ))
        })
        .collect();
    let db = db.clone();
    tokio::task::spawn_blocking(move || db.write(move |c| {
        let tx = c.transaction()?;
        let now = chrono::Utc::now().to_rfc3339();
        for (id, pid, source, old, new, manual) in changes {
            let n = tx.execute(
                "UPDATE regions SET translated_text=?1,updated_at=?2,
                style_json=json_set(json_remove(CASE WHEN json_valid(style_json) THEN style_json ELSE '{}' END,
                '$.translation_pending'),'$.review_status',?3,'$.review_hash',?10)
                WHERE id=?5 AND page_id=?6 AND source_text=?7 AND translated_text=?8 AND translation_locked=0
                AND manual_edited=?9 AND (?4 OR manual_edited=0 OR translated_text='' OR ?3 IN ('completed','failed')) AND EXISTS(SELECT 1 FROM pages WHERE id=?6 AND page_locked=0)",
                rusqlite::params![new, now, state, single, id, pid, source, old, manual, fingerprint(&id, &source, &new)],
            )?;
            if single && state != "pending" {
                reconcile(&tx, &pid, &now)?;
            }
            if n != 1 {
                return Err(AppError::Validation("气泡已修改或锁定，已停止回写".into()));
            }
        }
        tx.commit()?;
        Ok(())
    }))
    .await
    .map_err(|e| AppError::Channel(e.to_string()))?
}

pub(super) fn fingerprint(id: &str, source: &str, draft: &str) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(serde_json::json!([id, source, draft]).to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::{translate::LlmEndpointConfig, translation_mode::TranslationMode};
    use crate::pipeline::translation_job::{Action, Job};

    #[test]
    fn symbol_only_detection_and_normalization_work() {
        for sym in ["...", "..", "……", "！？", "?!", "♡", "—"] {
            assert!(is_symbol_only_source(sym), "expected symbol-only: {sym}");
        }
        assert_eq!(passthrough_symbol_text("..."), "……");
        assert_eq!(passthrough_symbol_text(" .. "), "……");
        assert_eq!(passthrough_symbol_text(". . ."), "……");
        assert_eq!(passthrough_symbol_text("· · ·"), "……");
        assert_eq!(passthrough_symbol_text("！？"), "！？");
        for txt in ["", "   ", "123", "A...", "어...", "...あ", "...啊"] {
            assert!(!is_symbol_only_source(txt), "must NOT skip real text: {txt}");
        }
    }

    #[tokio::test]
    async fn symbol_only_bubble_bypasses_llm_request_and_clears_pending() {
        let (_root, _paths, db) = crate::tests_final_audit::tmp_fa("sym_pass");
        let (book_id, page_id, reg_id) = ("b1", "p1", "r1");
        let now = chrono::Utc::now().to_rfc3339();
        db.write(move |c| {
            c.execute("INSERT INTO books(id,title,source_type,source_path,language_hint,page_count,created_at,updated_at) VALUES(?1,'T','folder','/tmp/t','ko',1,?2,?2)", rusqlite::params![book_id, now])?;
            c.execute("INSERT INTO pages(id,book_id,page_index,rel_path,width,height,status,translate_status,inpaint_status,updated_at) VALUES(?1,?2,0,'1.png',690,2600,'inpainted','pending','done',?3)", rusqlite::params![page_id, book_id, now])?;
            c.execute("INSERT INTO regions(id,page_id,sort_order,bbox_x,bbox_y,bbox_w,bbox_h,source_text,translated_text,style_json,updated_at) VALUES(?1,?2,0,0.1,0.1,0.2,0.1,'...','','{\"translation_pending\":true}',?3)", rusqlite::params![reg_id, page_id, now])?;
            Ok(())
        }).unwrap();
        let rows = crate::db::repo_regions::list_page_regions(&db, page_id).unwrap();
        let refs: Vec<_> = rows.iter().collect();
        let cfg = LlmEndpointConfig {
            base_url: "http://127.0.0.1:1/v1".into(),
            model: "dummy".into(),
            api_key: None,
            mode: TranslationMode::VisionReview,
            provider_id: Some("test".into()),
            disable_thinking: true,
            timeout_secs: 5,
        };
        let tpl = crate::db::repo_settings::list_prompt_templates(&db).unwrap().into_iter().next().unwrap();
        let client = reqwest::Client::new();
        let job = Job { db: &db, client: &client, cfg: &cfg, template: &tpl, glossary: &[], image: None, action: Action::Translate };
        let out = job.run(&refs, &[0], &[]).await.expect("纯符号气泡不应发起 HTTP 请求");
        assert_eq!(out.translations.get(reg_id).map(String::as_str), Some("……"));
        let after = crate::db::repo_regions::list_page_regions(&db, page_id).unwrap();
        assert_eq!(after[0].translated_text, "……");
        let style: serde_json::Value = serde_json::from_str(&after[0].style_json).unwrap();
        assert!(style.get("translation_pending").is_none());
        assert_eq!(style["review_status"], "not_required");

        // Action::Review 保留已有译文并标记 completed；Action::Suggest 不写库
        db.write(|c| {
            c.execute("UPDATE regions SET translated_text='……（沉默）', style_json='{\"review_status\":\"pending\"}' WHERE id='r1'", [])?;
            Ok(())
        }).unwrap();
        let rows2 = crate::db::repo_regions::list_page_regions(&db, page_id).unwrap();
        let refs2: Vec<_> = rows2.iter().collect();
        let suggest = Job { db: &db, client: &client, cfg: &cfg, template: &tpl, glossary: &[], image: None, action: Action::Suggest }
            .run(&refs2, &[0], &[]).await.expect("Suggest 不应请求 LLM");
        assert_eq!(suggest.translations.get(reg_id).map(String::as_str), Some("……（沉默）"));
        let rev = Job { db: &db, client: &client, cfg: &cfg, template: &tpl, glossary: &[], image: None, action: Action::Review }
            .run(&refs2, &[0], &[]).await.expect("Review 不应请求 LLM");
        assert_eq!(rev.translations.get(reg_id).map(String::as_str), Some("……（沉默）"));
        let final_r = crate::db::repo_regions::list_page_regions(&db, page_id).unwrap();
        assert_eq!(final_r[0].translated_text, "……（沉默）");
        let st2: serde_json::Value = serde_json::from_str(&final_r[0].style_json).unwrap();
        assert_eq!(st2["review_status"], "completed");
    }
}
