use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::BufWriter;
use std::path::{Component, Path, PathBuf};

use image::codecs::jpeg::JpegEncoder;
use image::{DynamicImage, ExtendedColorType, RgbImage};

use crate::db::pool::DbManager;
use crate::error::{AppError, AppResult};
use crate::media::import_collect::{collect_folder_images, normalize_image_list};
use crate::media::webtoon_split::WebtoonSplitSource;

pub(crate) fn comparable_path(path: &Path) -> AppResult<PathBuf> {
    let mut base = path;
    let mut suffix = Vec::new();
    while !base.try_exists()? {
        let Some(name) = base.file_name() else { break };
        suffix.push(name);
        base = base.parent().unwrap_or(Path::new(""));
    }
    let mut resolved = fs::canonicalize(if base.as_os_str().is_empty() { Path::new(".") } else { base })?;
    for name in suffix.into_iter().rev() {
        resolved.push(name);
    }
    if cfg!(windows) {
        Ok(PathBuf::from(resolved.to_string_lossy().to_lowercase()))
    } else {
        Ok(resolved)
    }
}

/// 先扫描来源并逐文件校验防越界与受保护目录，确保源有效非空后再准备输出目录
pub(crate) fn collect_and_validate_groups(
    db: &DbManager,
    source: &WebtoonSplitSource,
) -> AppResult<BTreeMap<PathBuf, Vec<PathBuf>>> {
    let mut groups: BTreeMap<PathBuf, Vec<PathBuf>> = BTreeMap::new();
    match source {
        WebtoonSplitSource::Folder(root) => {
            if !root.is_dir() {
                return Err(AppError::Validation("所选源路径不是有效文件夹".into()));
            }
            db.paths().check_import_source(root)?;
            let canon_root = fs::canonicalize(root)?;
            let files = collect_folder_images(root)?;
            if files.is_empty() {
                return Err(AppError::Validation("文件夹内未找到支持的图片文件".into()));
            }
            for file in files {
                db.paths().check_import_source(&file)?;
                if !fs::canonicalize(&file)?.starts_with(&canon_root) {
                    return Err(AppError::Validation("图片链接越出导入目录".into()));
                }
                let rel_parent = file
                    .strip_prefix(root)
                    .ok()
                    .and_then(|p| p.parent())
                    .map(|p| p.components().filter(|c| matches!(c, Component::Normal(_))).collect::<PathBuf>())
                    .unwrap_or_default();
                groups.entry(rel_parent).or_default().push(file);
            }
        }
        WebtoonSplitSource::Images(paths) => {
            let valid = normalize_image_list(paths)?;
            for p in &valid {
                db.paths().check_import_source(Path::new(p))?;
            }
            groups.insert(PathBuf::new(), valid.into_iter().map(PathBuf::from).collect());
        }
    }
    Ok(groups)
}

/// 校验输出目录安全性（禁止应用缓存、禁止覆盖原文件夹或已有非空目录）并返回是否由本次新建
pub fn validate_output_dir(
    db: &DbManager,
    source: &WebtoonSplitSource,
    output_dir: &Path,
) -> AppResult<bool> {
    if output_dir.as_os_str().is_empty() || output_dir.to_string_lossy().trim().is_empty() {
        return Err(AppError::Validation("请先指定切图输出目录".into()));
    }
    db.paths().check_import_source(output_dir)?;
    let cmp_out = comparable_path(output_dir)?;
    match source {
        WebtoonSplitSource::Folder(root) => {
            if !root.is_dir() {
                return Err(AppError::Validation("所选源路径不是有效文件夹".into()));
            }
            db.paths().check_import_source(root)?;
            let cmp_root = comparable_path(root)?;
            if cmp_out == cmp_root || cmp_out.starts_with(&cmp_root) || cmp_root.starts_with(&cmp_out) {
                return Err(AppError::Validation(
                    "输出目录不能与源文件夹相同或相互包含，请选择独立的新目录".into(),
                ));
            }
        }
        WebtoonSplitSource::Images(paths) => {
            for p in paths {
                db.paths().check_import_source(p)?;
                if comparable_path(p)?.starts_with(&cmp_out) {
                    return Err(AppError::Validation(
                        "输出目录不能包含已选原图，请选择独立的新目录".into(),
                    ));
                }
            }
        }
    }
    if output_dir.exists() {
        if !output_dir.is_dir() {
            return Err(AppError::Validation("输出路径已存在且不是文件夹".into()));
        }
        if fs::read_dir(output_dir)?.next().is_some() {
            return Err(AppError::Validation(
                "输出目录已存在且非空，请指定新的空目录，避免覆盖已有文件".into(),
            ));
        }
        return Ok(false);
    }
    fs::create_dir_all(output_dir)?;
    Ok(true)
}

pub(crate) fn to_rgb8_white_bg(img: DynamicImage) -> RgbImage {
    if !img.color().has_alpha() {
        return img.to_rgb8();
    }
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    let mut rgb = Vec::with_capacity(w as usize * h as usize * 3);
    for px in rgba.pixels() {
        let a = px[3] as u32;
        let inv = 255 - a;
        rgb.push(((px[0] as u32 * a + 255 * inv) / 255) as u8);
        rgb.push(((px[1] as u32 * a + 255 * inv) / 255) as u8);
        rgb.push(((px[2] as u32 * a + 255 * inv) / 255) as u8);
    }
    RgbImage::from_raw(w, h, rgb).unwrap_or_default()
}

pub(crate) fn is_jpeg_ext(path: &Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "jpg" | "jpeg"))
}

pub(crate) fn is_png_ext(path: &Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("png"))
}

pub(crate) fn write_slice(rgb: &[u8], width: u32, height: u32, path: &Path, use_jpeg: bool) -> AppResult<()> {
    if use_jpeg {
        let mut out = BufWriter::new(File::create(path)?);
        let mut enc = JpegEncoder::new_with_quality(&mut out, 95);
        enc.encode(rgb, width, height, ExtendedColorType::Rgb8)
            .map_err(|e| AppError::Validation(format!("编码切图 JPEG 失败: {e}")))?;
        return Ok(());
    }
    let img = RgbImage::from_raw(width, height, rgb.to_vec())
        .ok_or_else(|| AppError::Validation("切图缓冲区尺寸异常".into()))?;
    img.save_with_format(path, image::ImageFormat::Png)
        .map_err(|e| AppError::Validation(format!("保存切图 PNG 失败: {e}")))
}
