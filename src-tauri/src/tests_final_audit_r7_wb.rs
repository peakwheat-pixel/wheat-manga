//! 第七轮：撤销快照守卫（P1-M）的反例固化

use std::fs;

use crate::db::models_pipeline::RegionItem;
use crate::db::models_workbench::CreateRegionInput;
use crate::db::repo_regions::list_page_regions;
use crate::db::repo_workbench::create_region;
use crate::db::repo_workbench_sync::{sync_checked, IssueLink, SnapshotGuard};
use crate::error::AppResult;
use crate::tests_final_audit::tmp_fa;
use crate::tests_final_audit_r7::{imported_book, page};

/// 撤销快照必须与当前页逐框对得上：基线缺框、版本过期或打点关联变化都整笔拒绝，
/// 不能拿一份旧快照把别的框覆盖或删掉
#[test]
fn test_r7_p1_m_stale_or_partial_snapshot_is_rejected_as_a_whole() {
    let (root, _, db) = tmp_fa("r7-snapshot-guard");
    let book = imported_book(&root, &db);
    let p = page(&db, &book.id);
    let mk = |text: &str| {
        create_region(&db, CreateRegionInput {
            page_id: p.id.clone(), bbox_x: 0.1, bbox_y: 0.1, bbox_w: 0.3, bbox_h: 0.3, in_bubble: true, is_sfx: false,
            writing_mode: "horizontal".into(), source_text: Some("原文".into()), translated_text: Some(text.into()),
        }).unwrap()
    };
    mk("甲");
    mk("乙");
    // 页面上另有一个未关联气泡的问题打点
    db.write({
        let (bid, pid) = (book.id.clone(), p.id.clone());
        move |c| {
            c.execute(
                "INSERT INTO issue_markers (id, book_id, page_id, region_id, pos_x, pos_y, kind, note, state, created_at)
                 VALUES ('m1', ?1, ?2, NULL, 0.5, 0.5, 'other', '', 'open', '')",
                [bid, pid],
            )?;
            Ok(())
        }
    })
    .unwrap();

    let current = list_page_regions(&db, &p.id).unwrap();
    // 一次「撤销」：改写第一个框，并把第二个框一并删掉
    let mut target = vec![current[0].clone()];
    target[0].translated_text = "改写".into();
    let link = || IssueLink { id: "m1".into(), region_id: None };
    let attempt = |expected: Vec<RegionItem>, expected_links: Vec<IssueLink>| {
        sync_checked(&db, p.id.clone(), p.updated_at.clone(), target.clone(), Some(SnapshotGuard {
            expected_regions: expected, links: vec![link()], expected_links,
        }))
        .map(|_| ())
    };
    let rejected = |res: AppResult<()>, what: &str| {
        assert!(res.unwrap_err().to_string().contains(what), "应被拒绝");
        let rows = list_page_regions(&db, &p.id).unwrap();
        let texts: Vec<&str> = rows.iter().map(|r| r.translated_text.as_str()).collect();
        assert_eq!(texts, vec!["甲", "乙"], "被拒绝的快照不得改动任何框");
    };
    let mut stale = current.clone();
    stale[1].updated_at = "2000-01-01T00:00:00Z".into();

    rejected(attempt(current.clone(), vec![]), "已变更");
    rejected(attempt(vec![current[0].clone()], vec![link()]), "已变更");
    rejected(attempt(stale, vec![link()]), "已变更");

    // 基线完整时才放行，并且只删掉目标快照之外的框
    attempt(current, vec![link()]).unwrap();
    let rows = list_page_regions(&db, &p.id).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].translated_text, "改写");
    drop(db);
    let _ = fs::remove_dir_all(root);
}
