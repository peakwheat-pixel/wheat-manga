use std::collections::HashSet;
use std::fs::{self, File};
use std::path::Path;

use rusqlite::Connection;
use uuid::Uuid;
use zip::ZipArchive;

use crate::db::backup::{create_backup, validate_backup_filename};
use crate::db::models::RestoreBackupResult;
use crate::db::pool::DbManager;
use crate::db::SwapTail;
use crate::error::{AppError, AppResult};

const REQUIRED_PROBES: [(&str, &str); 8] = [
    (
        "books",
        "SELECT id, title, source_type, source_path, language_hint, page_count, cover_page_id, sfx_policy, created_at, updated_at FROM books LIMIT 1",
    ),
    (
        "pages",
        "SELECT id, book_id, page_index, rel_path, width, height, is_webtoon_strip, status, translate_status, inpaint_status, error_stage, error_message, page_locked, is_trashed, clean_image_path, updated_at FROM pages LIMIT 1",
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

fn verify_staged_backup_db(staged_db: &Path, manifest_path: &Path, has_staged_cache: bool) -> AppResult<()> {
    if manifest_path.is_file() {
        let raw = fs::read_to_string(manifest_path)
            .map_err(|e| AppError::Validation(format!("读取备份清单失败: {e}")))?;
        let val: serde_json::Value = serde_json::from_str(&raw)
            .map_err(|e| AppError::Validation(format!("备份清单 JSON 非法: {e}")))?;
        if val.get("schema_version").and_then(|v| v.as_u64()) != Some(1) {
            return Err(AppError::Validation("不支持的备份清单 schema_version".to_string()));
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
        return Err(AppError::Validation("备份数据库存在外键引用一致性错误，已拒绝导入".to_string()));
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
        let mut q = check_conn.prepare(probe_sql).map_err(|e| {
            AppError::Validation(format!("备份数据库表 `{table}` 缺少必要业务列: {e}"))
        })?;
        let mut rows = q.query([])?;
        let _ = rows.next()?;
    }
    Ok(())
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> AppResult<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let src_path = entry.path();
        let dst_path = dst.join(entry.file_name());
        if src_path.is_dir() {
            copy_dir_recursive(&src_path, &dst_path)?;
        } else if src_path.is_file() {
            fs::copy(&src_path, &dst_path)?;
        }
    }
    Ok(())
}

enum CacheSwapOutcome {
    /// 新缓存已就位、旧缓存移至 `old_cache` 暂存；由调用方在确认新库可用后再删除
    Swapped,
    PreservedOriginal(String),
    RollbackFailed(String),
}

fn swap_clean_cache(clean_dir: &Path, next_cache: &Path, old_cache: &Path) -> CacheSwapOutcome {
    let had_old = clean_dir.exists();
    if had_old {
        if let Err(e) = fs::rename(clean_dir, old_cache) {
            return CacheSwapOutcome::PreservedOriginal(format!(
                "数据库已恢复，但移出原有擦除底图缓存失败（已保留原缓存）: {e}"
            ));
        }
    }
    if let Err(err) = fs::rename(next_cache, clean_dir) {
        if had_old {
            if let Err(rb_err) = fs::rename(old_cache, clean_dir) {
                return CacheSwapOutcome::RollbackFailed(format!(
                    "擦除底图缓存切换失败且原缓存回滚失败（已回滚数据库，原缓存保留在 {}，请手工恢复）: swap={err}; rollback={rb_err}",
                    old_cache.display()
                ));
            }
        }
        return CacheSwapOutcome::PreservedOriginal(format!(
            "数据库已恢复，但擦除底图缓存切换失败（已回滚保留原缓存）: {err}"
        ));
    }
    CacheSwapOutcome::Swapped
}

/// 已就位的新缓存与旧库的共同提交尾：新库启动成功才删除旧缓存，旧库还原后把旧缓存换回
fn cache_swap_tail(clean_dir: &Path, next_cache: &Path, old_cache: &Path, had_old: bool) -> SwapTail {
    let (commit_old, rollback_clean, rollback_old, rollback_next) =
        (old_cache.to_path_buf(), clean_dir.to_path_buf(), old_cache.to_path_buf(), next_cache.to_path_buf());
    SwapTail::new(
        move || {
            let _ = fs::remove_dir_all(&commit_old);
        },
        move || {
            let _ = fs::remove_dir_all(&rollback_clean);
            let _ = fs::remove_dir_all(&rollback_next);
            if had_old && rollback_old.is_dir() {
                let _ = fs::rename(&rollback_old, &rollback_clean);
            }
        },
    )
}

fn rollback_sqlite_files(renamed: &[(std::path::PathBuf, std::path::PathBuf)], db_file: &Path) {
    let _ = fs::remove_file(db_file);
    for (orig, rb) in renamed {
        let _ = fs::rename(rb, orig);
    }
}

/// 恢复整库备份：列级+外键+清单校验 -> 预构建新代缓存 -> 自动留底 -> 同代排他切换库与缓存
pub fn restore_backup(db: &DbManager, filename: &str) -> AppResult<RestoreBackupResult> {
    validate_backup_filename(filename)?;
    let paths = db.paths().clone();
    let zip_path = paths.backups_dir.join(filename);
    if !zip_path.is_file() {
        return Err(AppError::NotFound("未找到指定的备份文件".to_string()));
    }

    let stage_id = Uuid::new_v4();
    let stage_dir = paths.backups_dir.join(format!(".restore-stage-{stage_id}"));
    let next_cache = paths.root.join(format!(".clean-next-{stage_id}"));
    let old_cache = paths.root.join(format!(".clean-old-{stage_id}"));
    fs::create_dir_all(&stage_dir)?;

    let res = (|| -> AppResult<RestoreBackupResult> {
        let mut archive = ZipArchive::new(File::open(&zip_path)?)?;
        let mut extracted_db = false;
        let mut saw_cache_entry = false;
        for i in 0..archive.len() {
            let mut file = archive.by_index(i)?;
            let Some(enclosed) = file.enclosed_name().map(|p| p.to_path_buf()) else {
                continue;
            };
            if enclosed.starts_with(Path::new("cache").join("clean")) {
                saw_cache_entry = true;
            }
            let out_path = stage_dir.join(&enclosed);
            if file.is_dir() {
                fs::create_dir_all(&out_path)?;
                continue;
            }
            if let Some(parent) = out_path.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut out = File::create(&out_path)?;
            std::io::copy(&mut file, &mut out)?;
            if enclosed == Path::new("library.sqlite") {
                extracted_db = true;
            }
        }

        let staged_db = stage_dir.join("library.sqlite");
        if !extracted_db || !staged_db.is_file() {
            return Err(AppError::Validation("备份包缺少 library.sqlite".to_string()));
        }
        let staged_cache = stage_dir.join("cache").join("clean");
        let has_staged_cache = saw_cache_entry || staged_cache.is_dir();
        verify_staged_backup_db(&staged_db, &stage_dir.join("manifest.json"), has_staged_cache)?;

        if has_staged_cache {
            if staged_cache.is_dir() {
                copy_dir_recursive(&staged_cache, &next_cache)?;
            } else {
                fs::create_dir_all(&next_cache)?;
            }
        }

        let _ = create_backup(db, false, "pre-restore")?;

        let had_old_cache = paths.clean_cache_dir.is_dir();
        let mut cache_restored = true;
        let mut warning = None;
        // 库文件与缓存同属一次排他切换：缓存只在此处把旧代移到暂存目录，提交/回滚交给二级提交尾
        db.replace_database_with_tail(|p| {
            let mut renamed: Vec<(std::path::PathBuf, std::path::PathBuf)> = Vec::new();
            for suffix in ["", "-wal", "-shm"] {
                let target = Path::new(&format!("{}{}", p.db_file.display(), suffix)).to_path_buf();
                if target.exists() {
                    let rb = Path::new(&format!("{}{}.rollback", p.db_file.display(), suffix)).to_path_buf();
                    let _ = fs::remove_file(&rb);
                    if let Err(e) = fs::rename(&target, &rb) {
                        for (orig, old_rb) in renamed {
                            let _ = fs::rename(&old_rb, &orig);
                        }
                        return Err(AppError::Io(e));
                    }
                    renamed.push((target, rb));
                }
            }
            if let Err(copy_err) = fs::copy(&staged_db, &p.db_file) {
                rollback_sqlite_files(&renamed, &p.db_file);
                return Err(AppError::Io(copy_err));
            }
            let mut tail = SwapTail::none();
            if has_staged_cache {
                match swap_clean_cache(&p.clean_cache_dir, &next_cache, &old_cache) {
                    CacheSwapOutcome::Swapped => {
                        tail = cache_swap_tail(&p.clean_cache_dir, &next_cache, &old_cache, had_old_cache);
                    }
                    CacheSwapOutcome::PreservedOriginal(msg) => {
                        cache_restored = false;
                        warning = Some(msg);
                    }
                    CacheSwapOutcome::RollbackFailed(msg) => {
                        rollback_sqlite_files(&renamed, &p.db_file);
                        return Err(AppError::Validation(msg));
                    }
                }
            }
            Ok(tail)
        })?;

        Ok(RestoreBackupResult { db_restored: true, cache_restored, warning })
    })();

    let _ = fs::remove_dir_all(&stage_dir);
    let _ = fs::remove_dir_all(&next_cache);
    res
}
