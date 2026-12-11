//! G2 审核修复回归：排版框扩展不 panic（NM-002）、检测输出维度校验（NM-025）、模型配置钳制（NM-026）

use serde_json::json;

use crate::ai::detector_bbox::expand_region_bbox;
use crate::ai::detector_post::{check_rfdetr_output_shapes, check_rtdetr_output_shapes, clamp_tile_overlap};
use crate::ai::detector_rtdetr::{resolve_input_size, resolve_tiling_ratio};
use crate::ai::ocr_hayai::clamp_max_new_tokens;
use crate::error::AppError;

#[test]
fn expand_region_bbox_edge_cases_do_not_panic() {
    let inside = [0.4, 0.4, 0.2, 0.2];
    let cases: Vec<([f32; 4], Option<[f32; 4]>, bool)> = vec![
        ([1.0, 1.0, 0.0, 0.0], None, false),
        ([0.999, 0.5, 0.05, 0.1], None, false),
        ([f32::NAN, 0.1, 0.1, 0.1], None, false),
        (inside, Some([0.997, 0.2, 0.05, 0.1]), true),
        (inside, Some([0.997, 0.2, 0.05, 0.1]), false),
        (inside, Some([0.2, 0.2, 0.05, f32::NAN]), true),
        ([f32::NEG_INFINITY, 0.1, 0.1, 0.1], Some([0.1, 0.1, 0.8, 0.8]), true),
    ];
    for (text, bubble, solo) in cases {
        let out = expand_region_bbox(text, bubble, solo);
        for (i, v) in out.iter().enumerate() {
            assert!(
                v.is_finite() && (0.0..=1.0).contains(v),
                "expand_region_bbox({text:?}, {bubble:?}, {solo}) 的第 {i} 个分量不在 0..=1: {out:?}"
            );
        }
    }

    // 正常输入的结果不受修复影响：四周按 10% / 8% 外扩
    let out = expand_region_bbox(inside, None, false);
    let want = [0.38, 0.384, 0.24, 0.232];
    for (got, exp) in out.iter().zip(want) {
        assert!((got - exp).abs() < 1e-5, "正常输入的扩展结果变了: {out:?}");
    }
}

#[test]
fn infer_rejects_mismatched_output_shape() {
    assert_eq!(check_rfdetr_output_shapes(&[1, 300, 4], &[1, 300, 4], &[1, 300, 288, 288], 4).unwrap(), 300);
    let rfdetr_bad = |dets: &[usize], labels: &[usize], masks: &[usize]| {
        matches!(check_rfdetr_output_shapes(dets, labels, masks, 4), Err(AppError::Validation(_)))
    };
    // 类别维只需 >= 阈值数组覆盖的类别数：主力权重的分类头是 5 通道、model.json 只声明 4 个类名，
    // 多出来的通道不参与判定，但输出本身合法（曾经因为要求严格相等而让所有检测失败）
    assert_eq!(check_rfdetr_output_shapes(&[1, 300, 4], &[1, 300, 5], &[1, 300, 288, 288], 4).unwrap(), 300);
    assert!(rfdetr_bad(&[1, 300, 4], &[1, 300, 3], &[1, 300, 288, 288]), "类别数少于阈值数组长度");
    assert!(rfdetr_bad(&[1, 300, 4], &[1, 300, 4], &[1, 100, 288, 288]), "masks 的 query 数不符");
    assert!(rfdetr_bad(&[1, 300, 4], &[1, 100, 4], &[1, 300, 288, 288]), "labels 的 query 数不符");
    assert!(rfdetr_bad(&[300, 4], &[1, 300, 4], &[1, 300, 288, 288]), "dets 维度数不符");
    assert!(rfdetr_bad(&[1, 300, 4], &[1, 300, 4], &[1, 300, 288]), "masks 维度数不符");
    assert!(rfdetr_bad(&[], &[1, 300, 4], &[1, 300, 288, 288]), "空 shape");
    assert!(rfdetr_bad(&[2, 300, 4], &[1, 300, 4], &[1, 300, 288, 288]), "batch 不为 1");

    assert_eq!(check_rtdetr_output_shapes(&[1, 300], &[1, 300], &[1, 300, 4]).unwrap(), 300);
    let rtdetr_bad = |labels: &[usize], scores: &[usize], boxes: &[usize]| {
        matches!(check_rtdetr_output_shapes(labels, scores, boxes), Err(AppError::Validation(_)))
    };
    assert!(rtdetr_bad(&[1, 300], &[1, 300], &[1, 300, 5]), "boxes 最后一维不是 4");
    assert!(rtdetr_bad(&[1, 300], &[1, 100], &[1, 300, 4]), "scores 的 query 数不符");
    assert!(rtdetr_bad(&[1, 300], &[1, 300], &[300, 4]), "boxes 维度数不符");
    assert!(rtdetr_bad(&[300], &[1, 300], &[1, 300, 4]), "labels 维度数不符");
}

fn u64_at(doc: &serde_json::Value, section: &str, key: &str) -> Option<u64> {
    doc.get(section).and_then(|s| s.get(key)).and_then(|v| v.as_u64())
}

#[test]
fn plugin_defaults_are_clamped() {
    let over = json!({"input": {"size": 16384, "tile_overlap": 100000}, "defaults": {"max_new_tokens": 100000}});
    let under = json!({"input": {"size": 64, "tile_overlap": 0}, "defaults": {"max_new_tokens": 1}});
    let plain = json!({"input": {}, "defaults": {}});

    // RT-DETR 的 input_size：320..=2048
    let size = |doc: &serde_json::Value| resolve_input_size(doc.get("input"));
    assert_eq!(size(&over), 2048);
    assert_eq!(size(&under), 320);
    assert_eq!(size(&plain), 640);

    // tile_overlap：16..=512，且不超过输入边长的一半
    let overlap = |doc: &serde_json::Value, input_size: u32| clamp_tile_overlap(u64_at(doc, "input", "tile_overlap"), input_size);
    assert_eq!(overlap(&under, 640), 16);
    assert_eq!(overlap(&over, 2048), 512);
    assert_eq!(overlap(&over, 640), 320, "不得超过输入边长的一半");
    assert_eq!(overlap(&plain, 1152), 128);

    // Hayai v2.5 的 max_new_tokens：64..=1024
    let steps = |doc: &serde_json::Value| clamp_max_new_tokens(u64_at(doc, "defaults", "max_new_tokens"));
    assert_eq!(steps(&over), 1024);
    assert_eq!(steps(&under), 64);
    assert_eq!(steps(&plain), 256);
}

#[test]
fn invalid_rtdetr_tiling_ratio_falls_back_to_default() {
    for (value, expected) in [(1.49, 4.0), (1.5, 1.5), (30.0, 30.0), (64.0, 64.0), (64.01, 4.0), (1e100, 4.0)] {
        assert_eq!(resolve_tiling_ratio(Some(&json!({ "dynamic_tiling_ratio": value }))), expected);
    }
    assert_eq!(resolve_tiling_ratio(Some(&json!({ "dynamic_tiling_ratio": "64" }))), 4.0);
    assert_eq!(resolve_tiling_ratio(None), 4.0);
}
