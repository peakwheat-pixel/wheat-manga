//! 第七轮：擦除锁范围（P1-I）与单框重擦状态（P1-L）的反例固化

use std::fs;
use std::sync::Arc;

use crate::ai::engine_hub::EngineHub;
use crate::ai::traits::{DetectedRegion, InpaintStrategy};
use crate::db::models_workbench::CreateRegionInput;
use crate::db::repo_books::list_books;
use crate::db::repo_regions::{list_page_regions, replace_unlocked_regions, DetectedRegionInsert};
use crate::db::repo_workbench::create_region;
use crate::media::reader::read_page_raw;
use crate::pipeline::mask_utils::{decode_rgb_image, run_page_inpaint_filtered, PageInpaintJob};
use crate::pipeline::region_ops::{match_rle_to_saved_regions, re_inpaint_single_region};
use crate::tests_final_audit::tmp_fa;
use crate::tests_final_audit_r7::{clean_pixel, imported_book, page, registry, ERASED, ORIGINAL, WhiteInp};

fn saved_box(x: f64) -> DetectedRegionInsert {
    DetectedRegionInsert {
        sort_order: 0, panel_index: None, bbox_x: x, bbox_y: 0.2, bbox_w: 0.25, bbox_h: 0.5,
        polygon_json: None, in_bubble: true, is_sfx: false, writing_mode: "vertical".into(),
    }
}

fn detected(x: f64, rle: Option<Vec<u8>>) -> DetectedRegion {
    DetectedRegion {
        bbox: [x as f32, 0.2, 0.25, 0.5], polygon: None, mask_rle: rle, panel_index: None,
        in_bubble: true, is_sfx: false, confidence: 0.9,
    }
}

/// 新检测到的分割掩膜只能套用到「位置完全一致且唯一、未被人工编辑或锁定」的框上。
/// 按左上角近似匹配会把一个框的掩膜套到相邻框上，缩小擦除锁的保护范围
#[test]
fn test_r7_p1_i_rle_matches_only_exact_unique_untouched_box() {
    let (root, _, db) = tmp_fa("r7-rle-match");
    let book = imported_book(&root, &db);
    let p = page(&db, &book.id);
    let saved = replace_unlocked_regions(&db, p.id.clone(), vec![saved_box(0.1), saved_box(0.5)]).unwrap();
    let (s1, s2) = (&saved[0], &saved[1]);
    fn ids(d: &[DetectedRegion], saved: &[crate::db::models_pipeline::RegionItem]) -> Vec<String> {
        let mut v: Vec<String> = match_rle_to_saved_regions(d, saved).into_keys().collect();
        v.sort();
        v
    }

    let mut both = vec![s1.id.clone(), s2.id.clone()];
    both.sort();
    assert_eq!(ids(&[detected(0.1, Some(vec![1])), detected(0.5, Some(vec![2]))], &saved), both);
    assert_ne!(ids(&[detected(0.104, Some(vec![1])), detected(0.5, Some(vec![2]))], &saved), both, "位置偏移的框不得套用掩膜");
    assert!(ids(&[detected(0.1, Some(vec![1])), detected(0.1, Some(vec![3]))], &saved).is_empty(), "两个检测结果落在同一框上时不唯一");
    assert!(ids(&[detected(0.1, None)], &saved).is_empty(), "没有掩膜的检测结果不产生条目");
    let sfx = DetectedRegion { is_sfx: true, ..detected(0.1, Some(vec![1])) };
    assert!(ids(&[sfx], &saved).is_empty(), "拟声词属性不同的框不匹配");

    for (sql, what) in [
        ("UPDATE regions SET inpaint_locked = 1 WHERE id = ?1", "擦锁"),
        ("UPDATE regions SET inpaint_locked = 0, manual_edited = 1 WHERE id = ?1", "人工编辑"),
    ] {
        let rid = s1.id.clone();
        db.write(move |c| {
            c.execute(sql, [rid])?;
            Ok(())
        })
        .unwrap();
        let current = list_page_regions(&db, &p.id).unwrap();
        assert!(ids(&[detected(0.1, Some(vec![1]))], &current).is_empty(), "{what}的框不再接受检测掩膜");
    }
    drop(db);
    let _ = fs::remove_dir_all(root);
}

/// 擦除锁的保护范围必须覆盖锁定框的整个矩形：保存的多边形只覆盖左上角三角时，
/// 三角之外的框内像素同样不得被同页其它框的重擦改写
#[test]
fn test_r7_p1_i_locked_protection_covers_whole_box() {
    use image::Rgb;
    use crate::db::models_pipeline::RegionItem;
    const HAND_FIXED: [u8; 3] = [77, 88, 99];
    let (root, paths, db) = tmp_fa("r7-lock-poly");
    let book = imported_book(&root, &db);
    let p = page(&db, &book.id);
    let mk = |x: f64, w: f64| {
        create_region(&db, CreateRegionInput {
            page_id: p.id.clone(), bbox_x: x, bbox_y: x, bbox_w: w, bbox_h: w, in_bubble: true, is_sfx: false,
            writing_mode: "vertical".into(), source_text: Some("原文".into()), translated_text: Some("译文".into()),
        }).unwrap()
    };
    let (big, locked) = (mk(0.05, 0.9), mk(0.3, 0.2));
    let clean_path = paths.clean_cache_dir.join(&book.id).join(format!("{}.png", p.id));
    let rel = format!("cache/clean/{}/{}.png", book.id, p.id);
    let erase = |regions: &Vec<RegionItem>, only: Option<&str>| {
        let raw = decode_rgb_image(&read_page_raw(&db, &p.id).unwrap().bytes).unwrap();
        // 大框套住锁定框，掩膜膨胀后覆盖整页；擦除引擎一律涂白
        run_page_inpaint_filtered(&db, &PageInpaintJob {
            book_id: &book.id, page_id: &p.id, existing_clean_rel: Some(&rel), raw_rgb: &raw, regions,
            rle_map: None, sfx_skip: true, strategy: InpaintStrategy::Lama,
        }, only, None, || Ok(Arc::new(WhiteInp)))
        .unwrap();
    };

    // 第一遍：两框都未锁定，生成整页底图
    erase(&list_page_regions(&db, &p.id).unwrap(), None);
    // 模拟人工在锁定框内（含三角之外）精修着色，再锁定该框并写入一个只覆盖左上角三角的多边形
    let mut img = image::open(&clean_path).unwrap().to_rgb8();
    for y in 12..20 {
        for x in 12..20 {
            img.put_pixel(x, y, Rgb(HAND_FIXED));
        }
    }
    img.save(&clean_path).unwrap();
    let rid = locked.id.clone();
    db.write(move |c| {
        c.execute(
            "UPDATE regions SET inpaint_locked = 1, polygon_json = '[[0.3,0.3],[0.4,0.3],[0.3,0.4]]' WHERE id = ?1",
            [rid],
        )?;
        Ok(())
    })
    .unwrap();
    erase(&list_page_regions(&db, &p.id).unwrap(), Some(&big.id));

    // 锁定框占像素 [12,20]；三点都在框内、都在保存的三角之外
    for (x, y) in [(16, 16), (19, 19), (13, 19)] {
        assert_eq!(clean_pixel(&paths.clean_cache_dir, &p, x, y), HAND_FIXED, "({x},{y}) 属于锁定框，精修结果必须保留");
    }
    // 锁定框向外 5px 之外恢复擦除
    assert_eq!(clean_pixel(&paths.clean_cache_dir, &p, 26, 26), ERASED);
    assert_eq!(clean_pixel(&paths.clean_cache_dir, &p, 5, 5), ERASED);
    drop(db);
    let _ = fs::remove_dir_all(root);
}

/// 多框页的底图文件丢失但库里仍记为 done：单框重擦只能补出这一框，其余框仍是原图，
/// 必须把擦除状态改为 failed 并提示整页重擦，不能继续显示为完成
#[test]
fn test_r7_p1_l_single_re_inpaint_on_lost_clean_marks_page_failed() {
    let (root, paths, db) = tmp_fa("r7-lost-clean");
    let book = imported_book(&root, &db);
    let p = page(&db, &book.id);
    let mk = |x: f64| {
        create_region(&db, CreateRegionInput {
            page_id: p.id.clone(), bbox_x: x, bbox_y: 0.2, bbox_w: 0.2, bbox_h: 0.5, in_bubble: true, is_sfx: false,
            writing_mode: "vertical".into(), source_text: Some("原文".into()), translated_text: Some("译文".into()),
        }).unwrap()
    };
    let (_b1, b2) = (mk(0.1), mk(0.5));
    // 模拟曾经整页擦除完成、随后底图文件丢失
    let (pid, rel) = (p.id.clone(), format!("cache/clean/{}/{}.png", book.id, p.id));
    db.write(move |c| {
        c.execute(
            "UPDATE pages SET clean_image_path = ?1, inpaint_status = 'done', translate_status = 'done' WHERE id = ?2",
            [rel, pid],
        )?;
        Ok(())
    })
    .unwrap();

    let hub = Arc::new(EngineHub::new());
    hub.seed_mock_engines(None, None, None, None, Some("i"), Some(Arc::new(WhiteInp)));
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(re_inpaint_single_region(&db, &hub, &registry(), &b2.id, None)).unwrap();
    let after = page(&db, &book.id);
    assert_eq!(after.inpaint_status, "failed", "不能继续显示为完成");
    assert!(after.error_message.as_deref().is_some_and(|m| m.contains("原底图缺失")), "{:?}", after.error_message);
    assert_eq!(list_books(&db).unwrap()[0].failed_count, 1, "失败的页必须出现在待处理计数里");
    assert_eq!(clean_pixel(&paths.clean_cache_dir, &after, 22, 16), ERASED, "被点名的框已补擦");
    assert_eq!(clean_pixel(&paths.clean_cache_dir, &after, 6, 16), ORIGINAL, "其余框仍是原图");
    drop(hub);
    drop(db);
    let _ = fs::remove_dir_all(root);
}
