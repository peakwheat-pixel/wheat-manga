use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::db::pool::DbManager;
use crate::error::AppResult;
use crate::media::image_limits::decode_bounded;
use crate::media::webtoon_seam::{find_preferred_seam, CutTier, WebtoonSplitOptions};
use crate::media::webtoon_split_io::{
    collect_and_validate_groups, is_jpeg_ext, is_png_ext, to_rgb8_white_bg, write_slice,
};

pub use crate::media::webtoon_split_io::validate_output_dir;

pub enum WebtoonSplitSource {
    Folder(PathBuf),
    Images(Vec<PathBuf>),
}

#[derive(Debug, Clone, Serialize)]
pub struct WebtoonSplitReport {
    pub output_dir: String,
    pub input_image_count: usize,
    pub output_image_count: usize,
    pub passthrough_count: usize,
    pub solid_seam_cuts: usize,
    pub low_grad_cuts: usize,
    pub fallback_cuts: usize,
    pub chapter_dirs: usize,
}

fn record_cut(report: &mut WebtoonSplitReport, tier: Option<CutTier>) {
    match tier {
        Some(CutTier::SolidBand) => report.solid_seam_cuts += 1,
        Some(CutTier::LowGradient) => report.low_grad_cuts += 1,
        Some(CutTier::MinEnergy) | None => report.fallback_cuts += 1,
    }
}

fn flush_tail(
    strip_rgb: &mut Vec<u8>,
    cur_h: &mut u32,
    width: u32,
    target_dir: &Path,
    seq: &mut usize,
    use_jpeg: bool,
    opts: &WebtoonSplitOptions,
    report: &mut WebtoonSplitReport,
) -> AppResult<()> {
    let ext = if use_jpeg { "jpg" } else { "png" };
    while *cur_h > opts.max_height {
        let cut = find_preferred_seam(strip_rgb, width, *cur_h, opts, true);
        let (cut_y, tier) = match cut {
            Some(c) if c.y > 0 && c.y < *cur_h => (c.y, Some(c.tier)),
            _ => (opts.target_height.min(*cur_h - 1).max(1), None),
        };
        let bytes = cut_y as usize * width as usize * 3;
        let out_path = target_dir.join(format!("{:04}.{ext}", *seq));
        write_slice(&strip_rgb[..bytes], width, cut_y, &out_path, use_jpeg)?;
        *seq += 1;
        report.output_image_count += 1;
        record_cut(report, tier);
        strip_rgb.drain(..bytes);
        *cur_h -= cut_y;
    }
    if *cur_h > 0 {
        let out_path = target_dir.join(format!("{:04}.{ext}", *seq));
        write_slice(strip_rgb, width, *cur_h, &out_path, use_jpeg)?;
        *seq += 1;
        report.output_image_count += 1;
        strip_rgb.clear();
        *cur_h = 0;
    }
    Ok(())
}

/// 按同宽运行段流式解码、留白检测与切图写出到目标空目录（绝不改动原文件）
pub fn split_webtoon_to_dir(
    db: &DbManager,
    source: &WebtoonSplitSource,
    output_dir: &Path,
    opts: &WebtoonSplitOptions,
) -> AppResult<(WebtoonSplitReport, bool)> {
    let opts = opts.normalized();
    let groups = collect_and_validate_groups(db, source)?;
    let created_new = validate_output_dir(db, source, output_dir)?;
    let mut report = WebtoonSplitReport {
        output_dir: output_dir.to_string_lossy().to_string(),
        input_image_count: groups.values().map(Vec::len).sum(),
        output_image_count: 0,
        passthrough_count: 0,
        solid_seam_cuts: 0,
        low_grad_cuts: 0,
        fallback_cuts: 0,
        chapter_dirs: groups.len(),
    };

    for (rel_dir, files) in groups {
        let target_dir = output_dir.join(&rel_dir);
        fs::create_dir_all(&target_dir)?;
        let dims: Vec<(u32, u32)> = files
            .iter()
            .map(|p| imagesize::size(p).map(|s| (s.width as u32, s.height as u32)).unwrap_or((0, 0)))
            .collect();

        let mut runs: Vec<Vec<(usize, u32, u32)>> = Vec::new();
        for (i, &(w, h)) in dims.iter().enumerate() {
            if opts.merge_first && w > 0 {
                if let Some(last) = runs.last_mut() {
                    if last[0].1 == w {
                        last.push((i, w, h));
                        continue;
                    }
                }
            }
            runs.push(vec![(i, w, h)]);
        }

        let mut seq = 1_usize;
        for run in runs {
            if run.len() == 1 {
                let (idx, w, h) = run[0];
                let src = &files[idx];
                let fmt_ok = opts.output_format == "auto" || is_png_ext(src);
                if w > 0 && w <= 20_000 && h > 0 && h <= opts.max_height && fmt_ok {
                    let ext = src.extension().and_then(|s| s.to_str()).unwrap_or("png").to_ascii_lowercase();
                    fs::copy(src, target_dir.join(format!("{seq:04}.{ext}")))?;
                    seq += 1;
                    report.output_image_count += 1;
                    report.passthrough_count += 1;
                    continue;
                }
            }

            let use_jpeg = opts.output_format != "png" && run.iter().all(|(i, _, _)| is_jpeg_ext(&files[*i]));
            let ext = if use_jpeg { "jpg" } else { "png" };
            let mut strip_rgb: Vec<u8> = Vec::new();
            let mut cur_w = 0_u32;
            let mut cur_h = 0_u32;

            for (idx, _, _) in run {
                let bytes = fs::read(&files[idx])?;
                let rgb = to_rgb8_white_bg(decode_bounded(&bytes)?);
                let (iw, ih) = rgb.dimensions();
                if cur_w != 0 && iw != cur_w {
                    flush_tail(&mut strip_rgb, &mut cur_h, cur_w, &target_dir, &mut seq, use_jpeg, &opts, &mut report)?;
                }
                cur_w = iw;
                strip_rgb.extend_from_slice(&rgb.into_raw());
                cur_h += ih;

                while cur_h > opts.max_height {
                    let force = cur_h >= opts.hard_max_height;
                    let Some(cut) = find_preferred_seam(&strip_rgb, cur_w, cur_h, &opts, force) else {
                        break;
                    };
                    let cut_bytes = cut.y as usize * cur_w as usize * 3;
                    write_slice(&strip_rgb[..cut_bytes], cur_w, cut.y, &target_dir.join(format!("{seq:04}.{ext}")), use_jpeg)?;
                    seq += 1;
                    report.output_image_count += 1;
                    record_cut(&mut report, Some(cut.tier));
                    strip_rgb.drain(..cut_bytes);
                    cur_h -= cut.y;
                }
            }
            if cur_h > 0 && cur_w > 0 {
                flush_tail(&mut strip_rgb, &mut cur_h, cur_w, &target_dir, &mut seq, use_jpeg, &opts, &mut report)?;
            }
        }
    }
    Ok((report, created_new))
}
