use super::source_guard::valid_id;
use crate::error::{AppError, AppResult};
use rusqlite::Connection;
use std::{collections::HashSet, fs, path::Path};
const REQUIRED_PROBES: [(&str, &str); 11] = [
    (
        "books",
        "SELECT id, title, source_type, source_path, language_hint, page_count, cover_page_id, sfx_policy, description, is_quick_workspace, created_at, updated_at FROM books LIMIT 1",
    ),
    (
        "chapters",
        "SELECT id, book_id, title, sort_order, source_type, source_path, page_count, created_at, updated_at FROM chapters LIMIT 1",
    ),
    (
        "pages",
        "SELECT id, book_id, chapter_id, page_index, rel_path, width, height, is_webtoon_strip, status, translate_status, inpaint_status, error_stage, error_message, page_locked, is_trashed, clean_image_path, updated_at FROM pages LIMIT 1",
    ),
    (
        "tags",
        "SELECT id, name, color, created_at FROM tags LIMIT 1",
    ),
    (
        "book_tags",
        "SELECT book_id, tag_id FROM book_tags LIMIT 1",
    ),
    (
        "regions",
        "SELECT id, page_id, sort_order, panel_index, bbox_x, bbox_y, bbox_w, bbox_h, polygon_json, in_bubble, is_sfx, source_text, translated_text, font_family, font_size, writing_mode, text_color, stroke_color, bg_color, stroke_width, rotation, line_height, letter_spacing, text_align, style_json, inpaint_mode, translation_locked, inpaint_locked, region_locked, manual_edited, updated_at FROM regions LIMIT 1",
    ),
    (
        "glossary_terms",
        "SELECT id, book_id, source_term, target_term, is_do_not_translate, note, updated_at FROM glossary_terms LIMIT 1",
    ),
    (
        "prompt_templates",
        "SELECT id, name, category, system_prompt, user_prompt, is_builtin, updated_at FROM prompt_templates LIMIT 1",
    ),
    (
        "issue_markers",
        "SELECT id, book_id, page_id, region_id, pos_x, pos_y, kind, note, state, created_at, resolved_at FROM issue_markers LIMIT 1",
    ),
    (
        "reading_state",
        "SELECT book_id, current_page_index, scroll_offset_y, read_direction, layout_mode, bookmarks_json, updated_at FROM reading_state LIMIT 1",
    ),
    ("app_settings", "SELECT key, value_json, updated_at FROM app_settings LIMIT 1"),
];

pub(super) fn verify_staged_backup_db(
    staged_db: &Path,
    manifest_path: &Path,
    has_staged_cache: bool,
) -> AppResult<()> {
    if manifest_path.is_file() {
        let raw = fs::read_to_string(manifest_path)
            .map_err(|e| AppError::Validation(format!("读取备份清单失败: {e}")))?;
        let val: serde_json::Value =
            serde_json::from_str(&raw).map_err(|e| AppError::Validation(format!("备份清单 JSON 非法: {e}")))?;
        if val.get("schema_version").and_then(|v| v.as_u64()) != Some(1) {
            return Err(AppError::Validation(
                "不支持的备份清单 schema_version".to_string(),
            ));
        }
        let decl = val
            .get("includes_clean_cache")
            .and_then(|v| v.as_bool())
            .ok_or_else(|| AppError::Validation("备份清单缺少 includes_clean_cache 字段".to_string()))?;
        if decl != has_staged_cache {
            return Err(AppError::Validation(format!(
                "备份清单与包内容不一致（includes_clean_cache={decl}，实际缓存目录存在={has_staged_cache}）"
            )));
        }
    }

    let check_conn = Connection::open(staged_db)?;
    check_conn.execute_batch("PRAGMA trusted_schema=OFF;")?;
    let integrity: String = check_conn.query_row("PRAGMA integrity_check;", [], |r| r.get(0))?;
    if integrity.to_lowercase() != "ok" {
        return Err(AppError::Validation(format!("备份库完整性校验失败: {integrity}")));
    }
    let fk_bad: bool = check_conn
        .prepare("PRAGMA foreign_key_check;")?
        .query_map([], |_| Ok(()))?
        .next()
        .is_some();
    if fk_bad {
        return Err(AppError::Validation(
            "备份数据库存在外键引用一致性错误，已拒绝导入".to_string(),
        ));
    }

    let mut stmt = check_conn.prepare("SELECT name FROM sqlite_master WHERE type = 'table'")?;
    let tables: HashSet<String> = stmt
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<Result<HashSet<_>, _>>()?;
    for (table, probe_sql) in REQUIRED_PROBES {
        if !tables.contains(table) {
            return Err(AppError::Validation(format!(
                "备份数据库缺少核心应用表 `{table}`，已拒绝导入非本应用库文件"
            )));
        }
        let mut q = check_conn
            .prepare(probe_sql)
            .map_err(|e| AppError::Validation(format!("备份数据库表 `{table}` 缺少必要业务列: {e}")))?;
        let mut rows = q.query([])?;
        let _ = rows.next()?;
    }
    let expected = Connection::open_in_memory()?;
    super::schema::init_schema_and_seeds(&expected)?;
    // 旧版备份尚无译名表，重新打开数据库时补建。
    if !tables.contains("book_titles") {
        expected.execute_batch("DROP TABLE book_titles")?;
    }
    if schema(&check_conn)? != schema(&expected)? {
        return Err(AppError::Validation(
            "备份结构与应用不一致，拒绝附加触发器、视图或修改过的表".into(),
        ));
    }
    let mut expected_builtins = builtin_templates(&expected)?;
    // 早期备份可能缺少后续新增的内置模板（如成人题材、英文条漫），恢复后打开数据库会自动补齐。
    for opt_id in super::schema::OPTIONAL_LEGACY_BUILTIN_IDS {
        let present: bool = check_conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM prompt_templates WHERE id = ?1)",
            [opt_id],
            |r| r.get(0),
        )?;
        if !present {
            expected_builtins.retain(|row| row.0 != opt_id);
        }
    }
    if builtin_templates(&check_conn)? != expected_builtins {
        return Err(AppError::Validation("备份篡改了内置 Prompt 模板，已拒绝恢复".into()));
    }
    let mut ids = check_conn.prepare(
        "SELECT id FROM books UNION ALL SELECT id FROM chapters UNION ALL SELECT id FROM pages UNION ALL SELECT id FROM tags",
    )?;
    for row in ids.query_map([], |r| r.get::<_, String>(0))? {
        if !valid_id(&row?) {
            return Err(AppError::Validation("备份含非法书籍或页面 ID（或章节/标签 ID）".into()));
        }
    }
    let bad:bool=check_conn.query_row("SELECT EXISTS(
        SELECT 1 FROM pages WHERE clean_image_path IS NOT NULL AND clean_image_path <> 'cache/clean/'||book_id||'/'||id||'.png'
        UNION ALL SELECT 1 FROM pages p JOIN chapters c ON c.id=p.chapter_id WHERE c.book_id<>p.book_id
        UNION ALL SELECT 1 FROM books b WHERE cover_page_id IS NOT NULL AND NOT EXISTS(
            SELECT 1 FROM pages p WHERE p.id=b.cover_page_id AND p.book_id=b.id)
        UNION ALL SELECT 1 FROM issue_markers i JOIN pages p ON p.id=i.page_id
        LEFT JOIN regions r ON r.id=i.region_id WHERE p.book_id<>i.book_id OR r.page_id<>i.page_id
    )",[],|r|r.get(0))?;
    if bad {
        return Err(AppError::Validation("备份含跨页引用、跨书章节或非法缓存路径".into()));
    }
    let mut media = check_conn.prepare(
        "SELECT COALESCE(c.source_type, b.source_type), p.rel_path
         FROM pages p
         JOIN books b ON b.id = p.book_id
         LEFT JOIN chapters c ON c.id = p.chapter_id",
    )?;
    let mut rows = media.query([])?;
    while let Some(row) = rows.next()? {
        let kind: String = row.get(0)?;
        let rel: String = row.get(1)?;
        if matches!(kind.as_str(), "images" | "folder" | "zip" | "cbz")
            && !crate::media::importer::is_supported_image(Path::new(&rel))
        {
            return Err(AppError::Validation("备份含不支持的图片路径".into()));
        }
    }
    let mut geom = check_conn.prepare(
        "SELECT bbox_x, bbox_y, bbox_w, bbox_h, font_size, stroke_width, rotation, line_height, letter_spacing FROM regions",
    )?;
    let mut grows = geom.query([])?;
    while let Some(r) = grows.next()? {
        let (bx, by, bw, bh): (f64, f64, f64, f64) = (r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?);
        let (fsz, sw, rot, lh, ls): (Option<f64>, f64, f64, f64, f64) = (r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?, r.get(8)?);
        let valid_bbox = [bx, by, bw, bh].into_iter().all(f64::is_finite)
            && (0.0..=1.0).contains(&bx) && (0.0..=1.0).contains(&by)
            && bw > 0.0 && bw <= 1.0 && bh > 0.0 && bh <= 1.0
            && bx + bw <= 1.001 && by + bh <= 1.001;
        let valid_style = fsz.is_none_or(|v| v.is_finite() && (4.0..=512.0).contains(&v))
            && sw.is_finite() && (0.0..=64.0).contains(&sw)
            && rot.is_finite() && (-360.0..=360.0).contains(&rot)
            && lh.is_finite() && (0.5..=5.0).contains(&lh)
            && ls.is_finite() && (-50.0..=200.0).contains(&ls);
        if !valid_bbox || !valid_style {
            return Err(AppError::Validation("备份包含越界或非法的气泡几何/排版参数，已拒绝导入".into()));
        }
    }
    let bad_marker: bool = check_conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM issue_markers WHERE (pos_x IS NOT NULL AND (pos_x < 0 OR pos_x > 1)) OR (pos_y IS NOT NULL AND (pos_y < 0 OR pos_y > 1)))",
        [], |r| r.get(0),
    )?;
    if bad_marker {
        return Err(AppError::Validation("备份包含越界的 issue_markers 坐标".into()));
    }
    Ok(())
}

fn builtin_templates(c: &Connection) -> AppResult<Vec<(String, String, String, String, String)>> {
    let mut q = c.prepare("SELECT id, name, category, system_prompt, user_prompt FROM prompt_templates WHERE is_builtin = 1 ORDER BY id")?;
    let rows = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

fn schema(c: &Connection) -> AppResult<Vec<(String, String, String)>> {
    let mut q=c.prepare("SELECT type,name,sql FROM sqlite_schema WHERE sql IS NOT NULL AND name NOT GLOB 'sqlite_*' ORDER BY type,name")?;
    let rows = q.query_map([], |r| {
        let (kind, name, mut sql): (String, String, String) = (r.get(0)?, r.get(1)?, r.get(2)?);
        // 旧库迁移重命名这两张表时，SQLite 会给 DDL 中的表名加双引号；同时兼容早期未含 'en' 的 language_hint 枚举。
        if kind == "table" && matches!(name.as_str(), "books" | "pages") {
            let quoted_header = format!("CREATE TABLE \"{name}\" (");
            if let Some(body) = sql.strip_prefix(&quoted_header) {
                sql = format!("CREATE TABLE {name} ({body}");
            }
            if name == "books" {
                sql = sql.replace(
                    "CHECK (language_hint IN ('auto', 'ja', 'ko'))",
                    "CHECK (language_hint IN ('auto', 'ja', 'ko', 'en'))",
                );
            }
        }
        Ok((kind, name, sql.replace("\r\n", "\n")))
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}
