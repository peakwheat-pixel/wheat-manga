use std::fs;
use std::sync::Arc;

use candle_core::{Device, Tensor};

use crate::ai::color::analyze_region_style;
use crate::ai::detector_post::{decode_rle_to_mask, mask_to_rle};
use crate::ai::inpaint_lama::reflection_pad2d;
use crate::ai::traits::{ImageBuffer, InpaintEngine, InpaintStrategy, MaskBuffer};
use crate::ai::translate::{parse_translation_json, TranslateBubbleInput};
use crate::db::models_pipeline::SavePromptTemplateInput;
use crate::db::paths::AppPaths;
use crate::db::repo_books::{insert_imported_book, list_pages, NewBookInput, NewPageInput};
use crate::db::repo_glossary::upsert_prompt_template;
use crate::db::repo_page_status::{
    mark_page_failed, update_page_clean_path_only, update_page_inpaint_result,
    update_page_mid_status, update_page_translate_result, BranchState,
};
use crate::db::DbManager;
use crate::error::AppResult;
use crate::media::importer::is_ignored_archive_entry;
use crate::media::reader::{query_book_cover_page_id, resolve_folder_page_path};
use crate::pipeline::mask_utils::{decode_rgb_image, run_page_inpaint, PageInpaintJob};

fn tmp_dir(name: &str) -> crate::tests::TempDirGuard {
    crate::tests::TempDirGuard::new(&format!("nmv2-audit-{name}"))
}

#[test]
fn test_phase1_security_cover_and_archive_filters() {
    let root = tmp_dir("sec");
    let paths = AppPaths::from_root(root.clone(), false).unwrap();
    let db = DbManager::open(paths).unwrap();
    let sub = root.join("manga");
    fs::create_dir_all(&sub).unwrap();
    fs::write(sub.join("01.png"), b"ok").unwrap();

    // folder 合法与非法路径拦截
    assert!(resolve_folder_page_path(&sub, "01.png").is_ok());
    assert!(resolve_folder_page_path(&sub, "../secret.txt").is_err());
    assert!(resolve_folder_page_path(&sub, "C:/Windows/win.ini").is_err());

    // macOS 元数据条目过滤
    assert!(is_ignored_archive_entry("__MACOSX/ch1/._01.png"));
    assert!(is_ignored_archive_entry("ch1/._page.jpg"));
    assert!(!is_ignored_archive_entry("ch1/001.png"));

    // 封面跳过被标记为 trashed 的页面
    insert_imported_book(&db, NewBookInput {
        id: "b-cov".into(), title: "Cover".into(), source_type: "folder".into(),
        source_path: sub.to_string_lossy().into(), language_hint: "ja".into(), sfx_policy: "skip".into(),
        pages: vec![
            NewPageInput { id: "p0".into(), page_index: 0, rel_path: "01.png".into(), width: 100, height: 100, is_webtoon_strip: false },
            NewPageInput { id: "p1".into(), page_index: 1, rel_path: "01.png".into(), width: 100, height: 100, is_webtoon_strip: false },
        ],
    }).unwrap();
    db.write(|c| { c.execute("UPDATE pages SET is_trashed = 1 WHERE id = 'p0'", [])?; Ok(()) }).unwrap();
    assert_eq!(query_book_cover_page_id(&db, "b-cov").unwrap(), "p1");

}

#[test]
fn test_phase2_state_reset_independent_branch_and_builtin_guard() {
    let root = tmp_dir("state");
    let db = DbManager::open(AppPaths::from_root(root.clone(), false).unwrap()).unwrap();
    insert_imported_book(&db, NewBookInput {
        id: "b-st".into(), title: "S".into(), source_type: "folder".into(),
        source_path: root.to_string_lossy().into(), language_hint: "ja".into(), sfx_policy: "skip".into(),
        pages: vec![NewPageInput { id: "p-st".into(), page_index: 0, rel_path: "1.png".into(), width: 100, height: 100, is_webtoon_strip: false }],
    }).unwrap();

    update_page_translate_result(&db, "p-st".into(), BranchState::Done, None).unwrap();
    update_page_inpaint_result(&db, "p-st".into(), BranchState::Done, Some("cache/clean/b-st/p-st.png".into()), None).unwrap();
    // 已有底图丢失时 list_pages 应报 clean_file_missing = true
    assert!(list_pages(&db, "b-st").unwrap()[0].clean_file_missing);

    // 若重新检测失败，必须重置 translate_status/inpaint_status 为 pending，不能留着旧 done 导致重试跳过
    mark_page_failed(&db, "p-st".into(), "detect".into(), "boom".into()).unwrap();
    let p_after = list_pages(&db, "b-st").unwrap().pop().unwrap();
    assert_eq!(p_after.translate_status, "pending");
    assert_eq!(p_after.inpaint_status, "pending");

    // 单分支实时落盘与 clean_path_only 不误标 done
    update_page_mid_status(&db, "p-st".into(), "ocr_done".into()).unwrap();
    update_page_clean_path_only(&db, "p-st".into(), "cache/clean/b-st/p-st.png".into()).unwrap();
    assert_eq!(list_pages(&db, "b-st").unwrap()[0].inpaint_status, "pending");
    update_page_inpaint_result(&db, "p-st".into(), BranchState::Done, Some("cache/clean/b-st/p-st.png".into()), None).unwrap();
    assert_eq!(list_pages(&db, "b-st").unwrap()[0].status, "inpainted");

    // 内置模板禁止覆写静默成功，应返回明确校验错误
    let err = upsert_prompt_template(&db, SavePromptTemplateInput {
        id: Some("builtin-ja-casual".into()), name: "篡改".into(), category: "ja_casual".into(),
        system_prompt: "x".into(), user_prompt: "y".into(),
    }).unwrap_err();
    assert!(err.to_string().contains("内置模板"));

}

struct PanicIfCalledInpainter;
impl InpaintEngine for PanicIfCalledInpainter {
    fn inpaint(&self, _rgb: &ImageBuffer, _mask: &MaskBuffer) -> AppResult<ImageBuffer> {
        panic!("全跳过/纯色场景不应加载或调用 LaMa");
    }
}

#[test]
fn test_phase2_narrow_pad_think_rle_color_and_lazy_lama() {
    // 1. 极窄图 (1x2) reflection_pad2d(pad=3) 必须产出严格 (7, 8)
    let narrow = Tensor::from_vec(vec![1.0_f32, 2.0], (1, 1, 2, 1), &Device::Cpu).unwrap();
    let padded = reflection_pad2d(&narrow, 3).unwrap();
    assert_eq!(padded.dims4().unwrap(), (1, 1, 8, 7));

    // 2. <think> 思考块剥离、部分漏翻回退原文、全无匹配报错
    let raw_llm = "<think>深度思考中...</think>\n```json\n{\"0\": \"你好\"}\n```";
    let bubbles = vec![TranslateBubbleInput { id: "a".into(), index: 0, source_text: "hello".into() }];
    assert_eq!(parse_translation_json(raw_llm, &bubbles).unwrap().get("a").unwrap(), "你好");
    let partial_bubbles = vec![
        TranslateBubbleInput { id: "a".into(), index: 0, source_text: "hello".into() },
        TranslateBubbleInput { id: "b".into(), index: 1, source_text: "world".into() },
    ];
    let partial_res = parse_translation_json(raw_llm, &partial_bubbles).unwrap();
    assert_eq!(partial_res.get("a").unwrap(), "你好");
    assert_eq!(partial_res.get("b").unwrap(), "world");
    let none_bubbles = vec![TranslateBubbleInput { id: "z".into(), index: 9, source_text: "none".into() }];
    assert!(parse_translation_json(raw_llm, &none_bubbles).is_err());

    // 3. mask_rle 长图切片编码与还原解码（校验边缘仅外扩 1*dil，无双重膨胀）
    let mut m288 = vec![-1.0_f32; 288 * 288];
    for y in 72..144 { for x in 72..144 { m288[y * 288 + x] = 2.0; } }
    let rle = mask_to_rle(&m288, &[0.25, 0.25, 0.25, 0.25], 0.5, 0.25).unwrap();
    let mut dst = vec![0u8; 100 * 400];
    assert!(decode_rle_to_mask(&rle, 100, 400, 2, &mut dst));
    assert_eq!(dst[230 * 100 + 35], 255);
    assert_eq!(dst[220 * 100 + 35], 0);
    assert_eq!(dst[20 * 100 + 35], 0);

    // 4. 空外环禁止误判低方差 & SVG 占位图提示可读
    let empty_buf = ImageBuffer { width: 4, height: 4, rgb: vec![] };
    assert!(!analyze_region_style(&empty_buf, [0.0, 0.0, 1.0, 1.0], "ja").outer_ring_low_variance);
    assert!(decode_rgb_image(b"<svg width=\"10\" height=\"10\"></svg>").is_err());

    // 5. 空目标惰性跳过 LaMa（PanicIfCalledInpainter 绝不触发）
    let root = tmp_dir("lazy");
    let db = DbManager::open(AppPaths::from_root(root.clone(), false).unwrap()).unwrap();
    // 擦除落盘前会校验页确实存在（N2）：补一条与下面 job 对应的真实页记录
    insert_imported_book(&db, NewBookInput {
        id: "b3".into(), title: "lazy".into(), source_type: "folder".into(),
        source_path: root.to_string_lossy().into(), language_hint: "ja".into(), sfx_policy: "skip".into(),
        pages: vec![NewPageInput { id: "p3".into(), page_index: 0, rel_path: "1.png".into(), width: 32, height: 32, is_webtoon_strip: false }],
    }).unwrap();
    let job = PageInpaintJob {
        book_id: "b3", page_id: "p3", existing_clean_rel: None,
        raw_rgb: &ImageBuffer { width: 32, height: 32, rgb: vec![255u8; 32 * 32 * 3] },
        regions: &[], rle_map: None, sfx_skip: true, strategy: InpaintStrategy::Lama, mask_dilate_offset: 0,
    };
    run_page_inpaint(&db, &job, || Ok(Arc::new(PanicIfCalledInpainter))).unwrap();
}
