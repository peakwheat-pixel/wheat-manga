//! D20：检测输入张量构建函数（主力 RF-DETR、备选 RT-DETR）的行为回归。推理与对拍导出工具共用同一个
//! `build_input_tensor`，这里断言它的数值与内存布局，期望值独立写出，不从被测模块取常量。

use image::{Rgb, RgbImage};

use crate::ai::detector_rfdetr::build_input_tensor;

/// ImageNet 归一化的均值与标准差
const MEAN: [f64; 3] = [0.485, 0.456, 0.406];
const STD: [f64; 3] = [0.229, 0.224, 0.225];

fn normalized(rgb: [u8; 3], c: usize) -> f32 {
    ((rgb[c] as f64 / 255.0 - MEAN[c]) / STD[c]) as f32
}

/// 纯色图缩放后仍是同一颜色：形状是 (1, 3, size, size)，每个像素、每个通道都等于「该颜色减均值除以标准差」
#[test]
fn input_tensor_is_imagenet_normalized_for_every_pixel() {
    let color = [255u8, 128, 0];
    let tensor = build_input_tensor(&RgbImage::from_pixel(7, 5, Rgb(color)), 32);
    assert_eq!(tensor.dim(), (1, 3, 32, 32));
    for c in 0..3 {
        let want = normalized(color, c);
        for y in 0..32 {
            for x in 0..32 {
                assert!((tensor[[0, c, y, x]] - want).abs() < 1e-4, "通道 {c} 在 ({x}, {y}) 的值应为 {want}");
            }
        }
    }
    // 黑、白两端也符合公式
    let white = build_input_tensor(&RgbImage::from_pixel(3, 3, Rgb([255, 255, 255])), 8);
    let black = build_input_tensor(&RgbImage::from_pixel(3, 3, Rgb([0, 0, 0])), 8);
    for c in 0..3 {
        assert!((white[[0, c, 4, 4]] - normalized([255, 255, 255], c)).abs() < 1e-4);
        assert!((black[[0, c, 4, 4]] - normalized([0, 0, 0], c)).abs() < 1e-4);
    }
}

/// 通道在最前面、行优先：左半红、右半绿的图按原尺寸送入（缩放函数此时直通原像素），
/// 最左列、最右列的三个通道各自等于纯红、纯绿的归一化值，同一列上下一致
#[test]
fn input_tensor_lays_out_channels_before_pixels() {
    let (red, green) = ([230u8, 20, 20], [20u8, 230, 20]);
    let mut img = RgbImage::new(16, 16);
    for (x, _, px) in img.enumerate_pixels_mut() {
        *px = Rgb(if x < 8 { red } else { green });
    }
    let tensor = build_input_tensor(&img, 16);
    for c in 0..3 {
        assert!((tensor[[0, c, 2, 0]] - normalized(red, c)).abs() < 1e-4, "最左列是纯红，通道 {c}");
        assert!((tensor[[0, c, 2, 15]] - normalized(green, c)).abs() < 1e-4, "最右列是纯绿，通道 {c}");
        for x in 0..16 {
            assert!((tensor[[0, c, 0, x]] - tensor[[0, c, 15, x]]).abs() < 1e-5, "同一列上下应一致");
        }
    }
    // 行优先的连续切片里，同一行相邻元素的通道值与上面的索引结果一一对应
    let flat = tensor.as_slice().expect("张量应是行优先的连续布局");
    assert_eq!(flat.len(), 3 * 16 * 16);
    for c in 0..3 {
        for y in 0..16 {
            for x in 0..16 {
                assert_eq!(flat[c * 256 + y * 16 + x], tensor[[0, c, y, x]]);
            }
        }
    }
}

/// RT-DETR 的输入张量只缩放、不归一化：纯色图每个像素的三个通道就是该颜色除以 255，通道同样在最前面
#[test]
fn rtdetr_input_tensor_is_only_scaled_to_unit_range() {
    let color = [255u8, 128, 51];
    let tensor = crate::ai::detector_rtdetr::build_input_tensor(&RgbImage::from_pixel(9, 4, Rgb(color)), 16);
    assert_eq!(tensor.dim(), (1, 3, 16, 16));
    for c in 0..3 {
        let want = color[c] as f32 / 255.0;
        for y in 0..16 {
            for x in 0..16 {
                assert!((tensor[[0, c, y, x]] - want).abs() < 1e-5, "通道 {c} 在 ({x}, {y}) 的值应为 {want}");
            }
        }
    }
    // 原尺寸送入时缩放函数直通原像素：左右两半颜色不同，R 通道左亮右暗、G 通道左暗右亮
    let (left, right) = ([200u8, 30, 30], [30u8, 200, 30]);
    let mut img = RgbImage::new(16, 16);
    for (x, _, px) in img.enumerate_pixels_mut() {
        *px = Rgb(if x < 8 { left } else { right });
    }
    let tensor = crate::ai::detector_rtdetr::build_input_tensor(&img, 16);
    assert!((tensor[[0, 0, 5, 0]] - 200.0 / 255.0).abs() < 1e-6 && (tensor[[0, 1, 5, 0]] - 30.0 / 255.0).abs() < 1e-6, "最左列是左侧颜色");
    assert!((tensor[[0, 0, 5, 15]] - 30.0 / 255.0).abs() < 1e-6 && (tensor[[0, 1, 5, 15]] - 200.0 / 255.0).abs() < 1e-6, "最右列是右侧颜色");
}
