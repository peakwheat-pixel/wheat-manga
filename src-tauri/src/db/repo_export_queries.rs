//! 导出链路专用轻量查询：避免逐页全表扫描与目录遍历

use std::collections::{HashMap, HashSet};

use rusqlite::params;

use crate::db::models_pipeline::RegionItem;
use crate::db::pool::DbManager;
use crate::db::repo_regions::map_region;
use crate::error::AppResult;

const REGION_BATCH_CHUNK: usize = 500;

/// 轻量读取整本书的合法页面 ID 集合（仅查主键，不扫磁盘缓存目录）
pub fn list_book_page_ids(db: &DbManager, book_id: &str) -> AppResult<HashSet<String>> {
    db.read(|conn| {
        let mut stmt = conn.prepare("SELECT id FROM pages WHERE book_id = ?1 AND is_trashed = 0")?;
        let rows = stmt.query_map(params![book_id], |row| row.get::<_, String>(0))?;
        let mut ids = HashSet::new();
        for row in rows {
            ids.insert(row?);
        }
        Ok(ids)
    })
}

/// 按页 ID 批量查询气泡列表，返回按 page_id 分组的映射（每页内仍按 sort_order 升序）
pub fn list_pages_regions_batch(
    db: &DbManager,
    page_ids: &[String],
) -> AppResult<HashMap<String, Vec<RegionItem>>> {
    if page_ids.is_empty() {
        return Ok(HashMap::new());
    }
    db.read(|conn| {
        let mut grouped: HashMap<String, Vec<RegionItem>> = HashMap::with_capacity(page_ids.len());
        for chunk in page_ids.chunks(REGION_BATCH_CHUNK) {
            let placeholders = (1..=chunk.len())
                .map(|i| format!("?{i}"))
                .collect::<Vec<_>>()
                .join(", ");
            let sql = format!(
                "SELECT id, page_id, sort_order, panel_index, bbox_x, bbox_y, bbox_w, bbox_h,
                        polygon_json, in_bubble, is_sfx, source_text, translated_text, font_family,
                        font_size, writing_mode, text_color, stroke_color, bg_color, stroke_width,
                        rotation, line_height, letter_spacing, text_align, style_json, inpaint_mode,
                        translation_locked, inpaint_locked, region_locked, manual_edited, updated_at
                 FROM regions
                 WHERE page_id IN ({placeholders})
                 ORDER BY page_id ASC, sort_order ASC"
            );
            let mut stmt = conn.prepare(&sql)?;
            let params_vec: Vec<&dyn rusqlite::ToSql> =
                chunk.iter().map(|id| id as &dyn rusqlite::ToSql).collect();
            let rows = stmt.query_map(params_vec.as_slice(), map_region)?;
            for row in rows {
                let item = row?;
                grouped.entry(item.page_id.clone()).or_default().push(item);
            }
        }
        Ok(grouped)
    })
}
