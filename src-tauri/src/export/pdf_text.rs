//! 双层 PDF 的不可见文本层：把前端排版引擎产出的同源快照编译为逐字定位的文本操作。
//! 字号与步进一律按源位图尺寸换算——超分只提高嵌入图像的分辨率，不改变排版坐标系

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::db::models_pipeline::RegionItem;

/// 源位图像素 → PDF 点（96dpi 基准）
pub(crate) const PX_TO_PT: f32 = 0.75;

/// 全卷可区分字符数上限（CID 0 保留给 .notdef）
const MAX_CIDS: usize = 65_000;

/// 文本层字号下限（pt）：沿用既有导出行为，避免极小字号直接落到 0
const MIN_FONT_PT: f32 = 4.0;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PdfTextRun {
    pub text: String,
    /// 行 / 列首个字符的锚点，归一化到源位图尺寸
    pub x: f32,
    pub y: f32,
    /// 源位图像素
    pub font_size: f32,
    pub rotation: f32,
    pub vertical: bool,
    pub step_y: f32,
    /// 与 `text` 各字符一一对应的步进（源位图像素，含字间距）。
    /// 缺失或长度不符时回退为「每字符前进一个字号」的等宽估算
    #[serde(default)]
    pub advances: Vec<f32>,
}

/// 全卷共享的字符 → CID 字符集（按首次出现顺序编号，供 ToUnicode 与 CIDToGIDMap 使用）
pub(crate) struct TextCatalog {
    overflow: bool,
    cid_map: BTreeMap<char, u16>,
    entries: Vec<(u16, char)>,
}

impl TextCatalog {
    pub(crate) fn new() -> Self {
        Self {
            overflow: false, cid_map: BTreeMap::new(),
            entries: Vec::new(),
        }
    }

    pub(crate) fn intern(&mut self, ch: char) -> Option<u16> {
        if let Some(&cid) = self.cid_map.get(&ch) {
            return Some(cid);
        }
        if self.entries.len() >= MAX_CIDS {
            self.overflow = true;
            return None;
        }
        let next = (self.entries.len() + 1) as u16;
        self.cid_map.insert(ch, next);
        self.entries.push((next, ch));
        Some(next)
    }

    fn to_cids(&mut self, s: &str) -> Vec<u16> {
        s.chars().filter_map(|ch| self.intern(ch)).collect()
    }

    pub(crate) fn overflowed(&self) -> bool { self.overflow }

    pub(crate) fn max_cid(&self) -> u16 {
        self.entries.last().map(|&(cid, _)| cid).unwrap_or(0)
    }

    pub(crate) fn entries(&self) -> &[(u16, char)] {
        &self.entries
    }
}

pub(crate) struct CompiledTextRun {
    x: f32,
    y: f32,
    font_size: f32,
    rotation: f32,
    vertical: bool,
    step_y: f32,
    cids: Vec<u16>,
    /// 与 `cids` 对齐的源像素步进；`None` 表示快照缺失，回退等宽估算
    advances: Vec<Option<f32>>,
}

pub(crate) struct FallbackRegion {
    bbox_x: f32,
    bbox_y: f32,
    bbox_w: f32,
    bbox_h: f32,
    font_size: Option<f32>,
    rotation: f32,
    vertical: bool,
    lines: Vec<Vec<u16>>,
}

pub(crate) enum PageText {
    /// 前端排版引擎的同源快照：逐字位置精确
    Runs(Vec<CompiledTextRun>),
    /// 无快照时按气泡框自行估算排版（位置为近似值）
    FallbackRegions(Vec<FallbackRegion>),
}

fn compile_run(run: &PdfTextRun, catalog: &mut TextCatalog) -> CompiledTextRun {
    let mut cids = Vec::with_capacity(run.text.chars().count());
    let mut advances = Vec::with_capacity(cids.capacity());
    for (i, ch) in run.text.chars().enumerate() {
        let Some(cid) = catalog.intern(ch) else { continue };
        cids.push(cid);
        advances.push(run.advances.get(i).copied().filter(|a| a.is_finite() && *a >= 0.0));
    }
    CompiledTextRun {
        x: run.x,
        y: run.y,
        font_size: run.font_size,
        rotation: run.rotation,
        vertical: run.vertical,
        step_y: run.step_y,
        cids,
        advances,
    }
}

pub(crate) fn compile_page_text(snapshot: Option<&[PdfTextRun]>, regions: &[RegionItem], catalog: &mut TextCatalog) -> PageText {
    if let Some(runs) = snapshot {
        return PageText::Runs(runs.iter().map(|r| compile_run(r, catalog)).collect());
    }
    let mut items = Vec::new();
    for r in regions {
        let txt = r.translated_text.trim();
        if txt.is_empty() {
            continue;
        }
        let lines: Vec<Vec<u16>> = txt
            .replace("\r\n", "\n")
            .replace('\r', "\n")
            .split('\n')
            .map(|l| catalog.to_cids(l))
            .filter(|c| !c.is_empty())
            .collect();
        if !lines.is_empty() {
            items.push(FallbackRegion {
                bbox_x: r.bbox_x as f32,
                bbox_y: r.bbox_y as f32,
                bbox_w: r.bbox_w as f32,
                bbox_h: r.bbox_h as f32,
                font_size: r.font_size.map(|v| v as f32),
                rotation: r.rotation as f32,
                vertical: r.writing_mode == "vertical",
                lines,
            });
        }
    }
    PageText::FallbackRegions(items)
}

fn push_invisible_glyph(ops: &mut String, fs: f32, cos_a: f32, sin_a: f32, gx: f32, gy: f32, cid: u16) {
    ops.push_str(&format!(
        "BT\n3 Tr\n/F1 {fs:.2} Tf\n{cos_a:.4} {sin_a:.4} {:.4} {cos_a:.4} {gx:.2} {gy:.2} Tm\n<{cid:04X}> Tj\nET\n",
        -sin_a
    ));
}

/// Canvas 的顺时针角度（y 轴向下）对应 PDF 的逆时针负角（y 轴向上）
fn rotation_matrix(rotation_deg: f32) -> (f32, f32) {
    let rad = (-rotation_deg).to_radians();
    (rad.cos(), rad.sin())
}

/// 字身框是否与页面相交：`(gx, gy)` 是基线原点，`(u, v)` 是框中心沿基线与垂直基线的偏移，
/// `hw`/`hh` 为半宽半高，`(cos_a, sin_a)` 是 PDF 坐标下的基线方向。
/// 完全落在页面外的字不进入文本层——钳到页边会让检索命中画面里并不存在的文字
fn glyph_on_page(gx: f32, gy: f32, u: f32, v: f32, hw: f32, hh: f32, cos_a: f32, sin_a: f32, pw: f32, ph: f32) -> bool {
    let (cx, cy) = (gx + cos_a * u - sin_a * v, gy + sin_a * u + cos_a * v);
    let (ac, as_) = (cos_a.abs(), sin_a.abs());
    let (px, py) = (pw / 2.0, ph / 2.0);
    let (ox, oy) = (cx - px, cy - py);
    cx + hw * ac + hh * as_ > 0.0
        && cx - hw * ac - hh * as_ < pw
        && cy + hw * as_ + hh * ac > 0.0
        && cy - hw * as_ - hh * ac < ph
        && (ox * cos_a + oy * sin_a).abs() < hw + px * ac + py * as_
        && (oy * cos_a - ox * sin_a).abs() < hh + px * as_ + py * ac
}

/// 横排字身框：沿基线占一个步进，纵向从基线下方 0.2 字号到上方 0.85 字号
fn horizontal_glyph_on_page(gx: f32, gy: f32, advance_pt: f32, fs: f32, cos_a: f32, sin_a: f32, pw: f32, ph: f32) -> bool {
    glyph_on_page(gx, gy, advance_pt / 2.0, fs * 0.325, advance_pt / 2.0, fs * 0.525, cos_a, sin_a, pw, ph)
}

fn append_run_ops(ops: &mut String, run: &CompiledTextRun, pw: f32, ph: f32) {
    if run.cids.is_empty() {
        return;
    }
    let fs = (run.font_size * PX_TO_PT).max(MIN_FONT_PT);
    let base_x = run.x * pw;
    let base_y_top = run.y * ph;
    let (cos_a, sin_a) = rotation_matrix(run.rotation);

    if run.vertical {
        let step_pt = (run.step_y * PX_TO_PT).max(1.0);
        let top_rad = run.rotation.to_radians();
        let (t_cos, t_sin) = (top_rad.cos(), top_rad.sin());
        for (i, &cid) in run.cids.iter().enumerate() {
            let lx = -fs * 0.5;
            let ly = i as f32 * step_pt;
            let gx = base_x + lx * t_cos - ly * t_sin;
            let gy = ph - (base_y_top + lx * t_sin + ly * t_cos);
            if glyph_on_page(gx, gy, 0.0, fs * 0.5, fs * 0.5, fs * 0.5, cos_a, sin_a, pw, ph) {
                push_invisible_glyph(ops, fs, cos_a, sin_a, gx, gy, cid);
            }
        }
        return;
    }

    // 横排逐字绝对定位：步进取自排版引擎快照，等宽度量与真实字宽之差不再沿整行累积成选区错位
    let fallback_step_px = run.font_size.max(0.0);
    let mut cursor_px = 0.0_f32;
    for (&cid, advance) in run.cids.iter().zip(&run.advances) {
        let step_px = advance.unwrap_or(fallback_step_px);
        let gx = base_x + cos_a * cursor_px * PX_TO_PT;
        let gy = ph - base_y_top + sin_a * cursor_px * PX_TO_PT;
        if horizontal_glyph_on_page(gx, gy, step_px * PX_TO_PT, fs, cos_a, sin_a, pw, ph) {
            push_invisible_glyph(ops, fs, cos_a, sin_a, gx, gy, cid);
        }
        cursor_px += step_px;
    }
}

fn append_fallback_ops(ops: &mut String, rt: &FallbackRegion, pw: f32, ph: f32, space_cid: u16) {
    let fs = (rt.font_size.unwrap_or_else(|| (pw.min(ph) * 0.022).max(10.0)) * PX_TO_PT).max(MIN_FONT_PT);
    let bx = rt.bbox_x * pw;
    let by_top = rt.bbox_y * ph;
    let bw = (rt.bbox_w * pw).max(fs);
    let bh = (rt.bbox_h * ph).max(fs);
    let step = fs * 1.2;
    let (cos_a, sin_a) = rotation_matrix(rt.rotation);

    if rt.vertical {
        let max_chars = ((bh / step).floor() as usize).max(1);
        let wrapped_cols: Vec<&[u16]> = rt.lines.iter().flat_map(|l| l.chunks(max_chars)).collect();
        let col_gap = (bw / wrapped_cols.len().max(1) as f32).max(fs * 0.9);
        for (ci, col) in wrapped_cols.iter().enumerate() {
            let col_x = bx + bw - (ci as f32 + 0.5) * col_gap;
            let char_step = (bh / col.len().max(1) as f32).min(step).max(fs * 0.8);
            for (ri, &cid) in col.iter().enumerate() {
                let py = ph - (by_top + (ri as f32 + 0.85) * char_step);
                if glyph_on_page(col_x, py, 0.0, fs * 0.5, fs * 0.5, fs * 0.5, cos_a, sin_a, pw, ph) {
                    push_invisible_glyph(ops, fs, cos_a, sin_a, col_x, py, cid);
                }
            }
        }
        return;
    }

    let max_chars = ((bw / fs).floor() as usize).max(1);
    let wrapped_lines: Vec<&[u16]> = rt.lines.iter().flat_map(|l| l.chunks(max_chars)).collect();
    let line_count = wrapped_lines.len().max(1);
    let top_y = by_top + ((bh - line_count as f32 * step) * 0.5).max(0.0);
    for (li, line) in wrapped_lines.iter().enumerate() {
        let mut hex = String::with_capacity((line.len() + 1) * 4);
        for &cid in *line {
            hex.push_str(&format!("{cid:04X}"));
        }
        if li + 1 < line_count {
            hex.push_str(&format!("{space_cid:04X}"));
        }
        let ty = ph - (top_y + (li as f32 + 0.85) * step);
        // 无快照时一行只有一个锚点：整行按估算字宽判断，完全在页外的行不输出
        if horizontal_glyph_on_page(bx, ty, line.len() as f32 * fs, fs, cos_a, sin_a, pw, ph) {
            ops.push_str(&format!(
                "BT\n3 Tr\n/F1 {fs:.2} Tf\n{cos_a:.4} {sin_a:.4} {:.4} {cos_a:.4} {bx:.2} {ty:.2} Tm\n<{hex}> Tj\nET\n",
                -sin_a,
            ));
        }
    }
}

pub(crate) fn append_page_text_ops(ops: &mut String, text: &PageText, pw: f32, ph: f32, space_cid: u16) {
    match text {
        PageText::Runs(runs) => {
            for run in runs {
                append_run_ops(ops, run, pw, ph);
            }
        }
        PageText::FallbackRegions(regions) => {
            for region in regions {
                append_fallback_ops(ops, region, pw, ph, space_cid);
            }
        }
    }
}
