//! G1 审核修复回归：还原笔刷尊重擦除锁（NM-001），笔刷提交先查整页锁再替换底图文件（NM-099）

use std::fs;
use std::path::{Path, PathBuf};

use image::RgbImage;

use crate::ai::traits::ImageBuffer;
use crate::db::paths::AppPaths;
use crate::db::repo_books::list_pages;
use crate::db::repo_regions::{list_page_regions, replace_unlocked_regions, DetectedRegionInsert};
use crate::db::repo_workbench::set_page_locked;
use crate::db::DbManager;
use crate::error::AppError;
use crate::media::importer::import_folder;
use crate::pipeline::brush_ops::{commit_brush_clean_page, restore_clean_brush_sync, BrushStrokePoint};
use crate::pipeline::mask_utils::build_region_mask;

const SIZE: u32 = 120;
const RAW: [u8; 3] = [50, 60, 70];
const WHITE: [u8; 3] = [255, 255, 255];

/// 120x120 纯色原图 + 右侧 [0.55..0.85, 0.2..0.8] 的文本框 + 全白擦除底图（等效于涂抹笔刷改写后的底图）
fn setup_brush_page(root: &Path) -> (DbManager, String, String, PathBuf) {
    let paths = AppPaths::from_root(root.to_path_buf(), false).unwrap();
    let db = DbManager::open(paths).unwrap();
    let src = root.join("m");
    fs::create_dir_all(&src).unwrap();
    RgbImage::from_pixel(SIZE, SIZE, image::Rgb(RAW)).save(src.join("01.png")).unwrap();
    let book = import_folder(&db, &src, "ja".into(), "skip".into()).unwrap();
    let page = list_pages(&db, &book.id).unwrap().pop().unwrap();
    replace_unlocked_regions(&db, page.id.clone(), vec![
        DetectedRegionInsert { sort_order: 0, panel_index: None, bbox_x: 0.55, bbox_y: 0.2, bbox_w: 0.3, bbox_h: 0.6, polygon_json: None, in_bubble: true, is_sfx: false, writing_mode: "vertical".into() },
    ]).unwrap();
    let clean_file = db.checked_clean_target(&book.id, &page.id).unwrap();
    RgbImage::from_pixel(SIZE, SIZE, image::Rgb(WHITE)).save(&clean_file).unwrap();
    db.write({
        let (pid, rel) = (page.id.clone(), format!("cache/clean/{}/{}.png", book.id, page.id));
        move |conn| {
            conn.execute("UPDATE pages SET clean_image_path = ?1 WHERE id = ?2", rusqlite::params![rel, pid])?;
            Ok(())
        }
    }).unwrap();
    (db, book.id, page.id, clean_file)
}

#[test]
fn restore_brush_respects_inpaint_locked() {
    let root = crate::tests::TempDirGuard::new("nmv2-fix-g1-restore-lock");
    let (db, book_id, page_id, clean_file) = setup_brush_page(&root);
    let region = list_page_regions(&db, &page_id).unwrap().remove(0);
    db.write({
        let id = region.id.clone();
        move |conn| { conn.execute("UPDATE regions SET inpaint_locked = 1 WHERE id = ?1", [id])?; Ok(()) }
    }).unwrap();

    // 还原笔刷从左侧划入锁定框内部
    let strokes = vec![BrushStrokePoint { x: 0.15, y: 0.5 }, BrushStrokePoint { x: 0.70, y: 0.5 }];
    restore_clean_brush_sync(&db, &page_id, &strokes, 0.08).unwrap();

    let clean = image::open(&clean_file).unwrap().to_rgb8();
    // 锁定框 [66..102, 24..96] 及其 5px 保护外环内像素全部保持不变
    let protected = build_region_mask(SIZE, SIZE, &[&region], None, 5);
    for (idx, m) in protected.data.iter().enumerate() {
        if *m != 0 {
            let (x, y) = ((idx as u32) % SIZE, (idx as u32) / SIZE);
            assert_eq!(clean.get_pixel(x, y).0, WHITE, "锁定框及 5px 外环内像素不得被还原: ({x},{y})");
        }
    }
    // 硬编码采样，避免期望值完全由 build_region_mask 自己给出
    assert_eq!(clean.get_pixel(80, 60).0, WHITE, "锁定框内");
    assert_eq!(clean.get_pixel(63, 60).0, WHITE, "保护外环内");
    // 外环之外、被笔刷划过的像素等于原图
    assert_eq!(clean.get_pixel(60, 60).0, RAW, "外环外紧邻处应被还原");
    assert_eq!(clean.get_pixel(59, 60).0, RAW);
    assert_eq!(clean.get_pixel(20, 60).0, RAW);
    // 笔刷未划到处保持原底图
    assert_eq!(clean.get_pixel(20, 10).0, WHITE);
    assert_eq!(clean.get_pixel(SIZE - 1, SIZE - 1).0, WHITE);

    // 整条轨迹完全落在保护区内：返回 Validation，且不触碰底图文件与 updated_at
    let before_page = list_pages(&db, &book_id).unwrap().pop().unwrap();
    let before_bytes = fs::read(&clean_file).unwrap();
    let err = restore_clean_brush_sync(&db, &page_id, &[BrushStrokePoint { x: 0.70, y: 0.50 }], 0.03).unwrap_err();
    assert!(matches!(err, AppError::Validation(_)), "完全落在锁定保护区内应返回 Validation，实际: {err:?}");
    assert_eq!(fs::read(&clean_file).unwrap(), before_bytes, "不得覆写底图");
    assert_eq!(list_pages(&db, &book_id).unwrap().pop().unwrap().updated_at, before_page.updated_at);
}

#[test]
fn brush_commit_does_not_write_when_page_locked() {
    let root = crate::tests::TempDirGuard::new("nmv2-fix-g1-commit-lock");
    let (db, book_id, page_id, clean_file) = setup_brush_page(&root);
    let before_page = list_pages(&db, &book_id).unwrap().pop().unwrap();
    let before_bytes = fs::read(&clean_file).unwrap();

    // 保存前页面已在别处被整页锁定：直接走提交函数，覆盖「入口检查之后才上锁」的窗口
    set_page_locked(&db, page_id.clone(), true).unwrap();
    let next = ImageBuffer { width: SIZE, height: SIZE, rgb: vec![0u8; (SIZE * SIZE * 3) as usize] };
    let err = commit_brush_clean_page(&db, &book_id, &page_id, &next, "locked").unwrap_err();
    assert!(matches!(err, AppError::Validation(_)), "整页锁定时应返回 Validation，实际: {err:?}");
    assert_eq!(fs::read(&clean_file).unwrap(), before_bytes, "整页锁定时不得覆写磁盘上的底图");
    assert_eq!(list_pages(&db, &book_id).unwrap().pop().unwrap().updated_at, before_page.updated_at);

    // 拒绝后不得残留临时文件
    let leftovers: Vec<_> = fs::read_dir(clean_file.parent().unwrap()).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(leftovers.len(), 1, "缓存目录里只应剩原来的底图");
}
