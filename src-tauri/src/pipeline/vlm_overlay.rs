use image::RgbImage;

use crate::ai::traits::ImageBuffer;

pub struct VlmBoxLabel {
    pub index: usize,
    pub bbox: [f32; 4],
}

/// 在 VLM 预览图上绘制带索引号的高对比气泡框，便于多模态模型精准对应编号纠错
pub fn render_numbered_boxes(src: &ImageBuffer, boxes: &[VlmBoxLabel]) -> Option<RgbImage> {
    let mut img = RgbImage::from_raw(src.width, src.height, src.rgb.clone())?;
    let w = img.width() as i32;
    let h = img.height() as i32;
    if w == 0 || h == 0 {
        return Some(img);
    }

    for b in boxes {
        let x0 = (b.bbox[0] * w as f32).floor().clamp(0.0, (w - 1) as f32) as i32;
        let y0 = (b.bbox[1] * h as f32).floor().clamp(0.0, (h - 1) as f32) as i32;
        let x1 = ((b.bbox[0] + b.bbox[2]) * w as f32).ceil().clamp(1.0, w as f32) as i32;
        let y1 = ((b.bbox[1] + b.bbox[3]) * h as f32).ceil().clamp(1.0, h as f32) as i32;
        draw_rect(&mut img, x0, y0, x1 - 1, y1 - 1, [220, 38, 38], 3);

        let label = format!("{}", b.index);
        let badge_w = (label.len() as i32 * 8 + 8).max(18);
        let badge_h = 14;
        let bx0 = x0.clamp(0, (w - badge_w).max(0));
        let by0 = if y0 < badge_h && y1 + badge_h <= h { y1 } else { (y0 - badge_h).max(0).min((h - badge_h).max(0)) };
        fill_rect(&mut img, bx0, by0, bx0 + badge_w, by0 + badge_h, [220, 38, 38]);
        draw_digits(&mut img, bx0 + 4, by0 + 3, &label, [255, 255, 255]);
    }
    Some(img)
}

fn draw_rect(img: &mut RgbImage, x0: i32, y0: i32, x1: i32, y1: i32, color: [u8; 3], thick: i32) {
    let (w, h) = (img.width() as i32, img.height() as i32);
    for t in 0..thick {
        for x in (x0 + t).max(0)..=(x1 - t).min(w - 1) {
            if y0 + t >= 0 && y0 + t < h {
                img.put_pixel(x as u32, (y0 + t) as u32, image::Rgb(color));
            }
            if y1 - t >= 0 && y1 - t < h {
                img.put_pixel(x as u32, (y1 - t) as u32, image::Rgb(color));
            }
        }
        for y in (y0 + t).max(0)..=(y1 - t).min(h - 1) {
            if x0 + t >= 0 && x0 + t < w {
                img.put_pixel((x0 + t) as u32, y as u32, image::Rgb(color));
            }
            if x1 - t >= 0 && x1 - t < w {
                img.put_pixel((x1 - t) as u32, y as u32, image::Rgb(color));
            }
        }
    }
}

fn fill_rect(img: &mut RgbImage, x0: i32, y0: i32, x1: i32, y1: i32, color: [u8; 3]) {
    let (w, h) = (img.width() as i32, img.height() as i32);
    for y in y0.max(0)..y1.min(h) {
        for x in x0.max(0)..x1.min(w) {
            img.put_pixel(x as u32, y as u32, image::Rgb(color));
        }
    }
}

// 5x7 极简数字位图，零外部字体依赖绘制框号
const DIGITS_5X7: [[u8; 7]; 10] = [
    [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E], // 0
    [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E], // 1
    [0x0E, 0x11, 0x01, 0x06, 0x08, 0x10, 0x1F], // 2
    [0x1F, 0x02, 0x04, 0x06, 0x01, 0x11, 0x0E], // 3
    [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02], // 4
    [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E], // 5
    [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E], // 6
    [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08], // 7
    [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E], // 8
    [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C], // 9
];

fn draw_digits(img: &mut RgbImage, x0: i32, y0: i32, text: &str, color: [u8; 3]) {
    let (w, h) = (img.width() as i32, img.height() as i32);
    for (ci, ch) in text.chars().enumerate() {
        let Some(d) = ch.to_digit(10).map(|v| v as usize) else { continue };
        let glyph = DIGITS_5X7[d];
        let gx = x0 + ci as i32 * 7;
        for (row, bits) in glyph.iter().enumerate() {
            for col in 0..5 {
                if (bits >> (4 - col)) & 1 == 1 {
                    let px = gx + col;
                    let py = y0 + row as i32;
                    if px >= 0 && px < w && py >= 0 && py < h {
                        img.put_pixel(px as u32, py as u32, image::Rgb(color));
                    }
                }
            }
        }
    }
}
