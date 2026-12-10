//! G11 审核修复回归：删除供应商先删凭据再删库记录（NM-084）、剩余设置键的值域校验（NM-082）。
//! NM-083（同步 command 改 async + spawn_blocking）依赖 Tauri `State`，无法在单测中构造，只由编译门禁与人工验证覆盖。

use std::path::Path;

use serde_json::json;

use crate::commands::settings::delete_provider_record;
use crate::commands::settings_validation::save_setting_validated;
use crate::db::paths::AppPaths;
use crate::db::repo_settings::{get_all_settings, set_setting};
use crate::db::DbManager;
use crate::error::AppError;

fn open_db(root: &Path) -> DbManager {
    DbManager::open(AppPaths::from_root(root.to_path_buf(), false).unwrap()).unwrap()
}

/// 在库里登记两个供应商
fn seed_providers(db: &DbManager) {
    set_setting(
        db,
        "translation.providers".into(),
        json!([
            { "provider_id": "provider-a", "name": "A", "base_url": "https://example.invalid/v1", "model": "m", "vlm_enabled": false, "disable_thinking": false },
            { "provider_id": "provider-b", "name": "B", "base_url": "https://example.invalid/v1", "model": "m", "vlm_enabled": false, "disable_thinking": false }
        ]),
    )
    .unwrap();
}

fn stored_provider_ids(db: &DbManager) -> Vec<String> {
    let settings = get_all_settings(db).unwrap();
    settings["translation.providers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["provider_id"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn delete_provider_removes_secret_first() {
    let root = crate::tests::TempDirGuard::new("nmv2-fix-g11-delete-provider");
    let db = open_db(&root);
    seed_providers(&db);

    // 凭据删除失败：必须返回错误，且库里的供应商原样保留（不留下孤儿凭据，界面也不误报）
    let mut attempted = Vec::new();
    let err = delete_provider_record(&db, "provider-a", |account| {
        attempted.push(account.to_string());
        Err(AppError::Keyring("injected keyring failure".into()))
    })
    .err()
    .expect("凭据删除失败时删除供应商必须报错");
    assert!(matches!(err, AppError::Keyring(_)), "{err:?}");
    assert_eq!(attempted, vec!["provider:provider-a".to_string()], "应先尝试删除该供应商的凭据");
    assert_eq!(stored_provider_ids(&db), vec!["provider-a", "provider-b"], "凭据删除失败时库记录不得变动");

    // 凭据删除成功后才删库记录，且只动被删的那一个
    delete_provider_record(&db, "provider-a", |_| Ok(())).unwrap();
    assert_eq!(stored_provider_ids(&db), vec!["provider-b"]);
}

#[test]
fn reject_invalid_setting_values() {
    let root = crate::tests::TempDirGuard::new("nmv2-fix-g11-setting-values");
    let db = open_db(&root);

    let bad = [
        ("default.sfx_policy", json!("SKIP")),
        ("default.sfx_policy", json!(null)),
        ("inpaint.strategy", json!(123)),
        ("inpaint.strategy", json!("custom")),
        ("translation.timeout_secs", json!(5)),
        ("translation.timeout_secs", json!(120.5)),
        ("translation.timeout_secs", json!("120")),
        ("translation.active_provider_id", json!("")),
        ("translation.active_provider_id", json!("bad id!")),
        ("model.active.detector", json!("has space")),
        ("model.active.ocr", json!(7)),
        ("model.active.inpaint", json!({})),
        ("typeset.default_font_family", json!(["a"])),
        ("typeset.default_line_height", json!(0.1)),
        ("typeset.default_line_height", json!("1.2")),
        ("typeset.default_stroke_width", json!(-1.0)),
    ];
    for (key, value) in bad {
        // 部分键（如 default.sfx_policy）在建库时带有默认值，所以断言的是「值未被改动」而非「键不存在」
        let before = get_all_settings(&db).unwrap().get(key).cloned();
        let err = save_setting_validated(&db, key.into(), value.clone())
            .err()
            .unwrap_or_else(|| panic!("{key} = {value} 应被拒绝"));
        assert!(matches!(err, AppError::Validation(_)), "{key} 应返回 Validation 错误，实际 {err:?}");
        assert_eq!(get_all_settings(&db).unwrap().get(key).cloned(), before, "{key} 被拒绝后不得改动已存的值");
    }

    // 前端会发出的合法取值必须照常保存
    let ok = [
        ("default.sfx_policy", json!("skip")),
        ("default.sfx_policy", json!("translate")),
        ("inpaint.strategy", json!("lama")),
        ("inpaint.strategy", json!("auto")),
        ("inpaint.strategy", json!("solid_fill")),
        ("translation.timeout_secs", json!(60)),
        ("translation.timeout_secs", json!(600)),
        ("translation.active_provider_id", json!("ollama-local")),
        ("translation.active_provider_id", json!("basalt-qwen4")),
        ("model.active.detector", json!("")),
        ("model.active.inpaint", json!("koharu-layout-rfdetr-seg-2xl-1152-onnx")),
        ("model.active.upscale", json!("hayai-ocr-v2.5-nova-onnx")),
        ("typeset.default_font_family", json!("")),
        ("typeset.default_font_family", json!("思源黑体")),
        ("typeset.default_line_height", json!(1.15)),
        ("typeset.default_stroke_width", json!(0)),
    ];
    for (key, value) in ok {
        save_setting_validated(&db, key.into(), value.clone())
            .unwrap_or_else(|e| panic!("{key} = {value} 应被接受: {e}"));
        assert_eq!(get_all_settings(&db).unwrap().get(key), Some(&value), "{key}");
    }
}
