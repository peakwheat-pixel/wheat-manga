use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

use uuid::Uuid;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use crate::error::{AppError, AppResult};
use crate::export::chapter_layout::{build_chapter_groups, chapter_page_name};
use crate::export::comic_info::build_comic_info_xml;
use crate::export::pdf_builder::{build_searchable_pdf_to_file, PdfPageSource};
use crate::export::types::{FinalizeJob, StagedExport};

fn tmp_sibling(output_path: &Path, kind: &str) -> PathBuf {
    output_path.with_extension(format!("{kind}.tmp.{}", Uuid::new_v4()))
}

fn stage_pdf(job: &FinalizeJob) -> AppResult<StagedExport> {
    let pdf_pages: Vec<PdfPageSource> = job
        .pages
        .iter()
        .map(|p| PdfPageSource {
            page_id: p.page_id.clone(),
            source_width: p.source_width,
            source_height: p.source_height,
            image_path: Some(p.file_path.clone()),
            image_bytes: Vec::new(),
            regions: p.regions.clone(),
            text_runs: p.text_runs.clone(),
        })
        .collect();
    // 先建暂存句柄再写文件：写出失败时由 Drop 清理半成品
    let staged = StagedExport::new(tmp_sibling(job.target.path(), "pdf"), job.target.clone(), job.pages.len());
    build_searchable_pdf_to_file(&pdf_pages, staged.tmp_path(), job.include_text)?;
    Ok(staged)
}

fn stage_archive(job: &FinalizeJob, split_by_chapter: bool, as_cbz: bool, check_cancel: bool) -> AppResult<StagedExport> {
    let kind = if as_cbz { "cbz" } else { "zip" };
    let staged = StagedExport::new(tmp_sibling(job.target.path(), kind), job.target.clone(), job.pages.len());
    let file = BufWriter::with_capacity(1024 * 1024, File::create(staged.tmp_path())?);
    let mut zip = ZipWriter::new(file);
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let groups = build_chapter_groups(&job.pages, &job.chapter_map, split_by_chapter, false);
    if as_cbz {
        let xml = build_comic_info_xml(&job.book_meta, &job.book_meta.series, None, job.pages.len(), job.include_text);
        let xml_opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        zip.start_file("ComicInfo.xml", xml_opts)?;
        zip.write_all(xml.as_bytes())?;
    }
    for group in groups {
        for (idx, p) in group.pages.iter().enumerate() {
            if check_cancel && job.cancelled.load(Ordering::Relaxed) {
                return Err(AppError::NotFound("导出已取消".to_string()));
            }
            let page_file = chapter_page_name(idx, &p.file_path);
            let entry_name = match &group.folder_name {
                Some(dir) => format!("{dir}/{page_file}"),
                None => page_file,
            };
            zip.start_file(entry_name, opts)?;
            let mut src_file = File::open(&p.file_path)?;
            std::io::copy(&mut src_file, &mut zip)?;
        }
    }
    zip.finish()?;
    Ok(staged)
}

/// 暂存 PDF、ZIP、分话多 ZIP 或独立图片（供直调验证提交点拦截逻辑）
#[cfg(test)]
pub(crate) fn stage_export_output(job: &FinalizeJob) -> AppResult<StagedExport> {
    stage_export_output_inner(job, false)
}

/// 可中断封装入口：真实导出封装期间监听取消标记，用户中止时立即停写并自动清理暂存
pub(crate) fn stage_export_output_cancellable(job: &FinalizeJob) -> AppResult<StagedExport> {
    stage_export_output_inner(job, true)
}

fn stage_export_output_inner(job: &FinalizeJob, check_cancel: bool) -> AppResult<StagedExport> {
    if job.pages.is_empty() {
        return Err(AppError::Validation("导出会话内没有任何页面".to_string()));
    }
    match job.export_format.as_str() {
        "pdf" => stage_pdf(job),
        "images" | "images_flat" => {
            let dir = super::image_directory::StagedImageDirectory::stage(job, job.export_format == "images", check_cancel)?;
            Ok(StagedExport::new_images(dir, job.target.clone(), job.pages.len()))
        }
        "chapter_zips" => {
            let dir = super::image_directory::StagedImageDirectory::stage_chapter_archives(job, check_cancel, false)?;
            Ok(StagedExport::new_images(dir, job.target.clone(), job.pages.len()))
        }
        "chapter_cbzs" => {
            let dir = super::image_directory::StagedImageDirectory::stage_chapter_archives(job, check_cancel, true)?;
            Ok(StagedExport::new_images(dir, job.target.clone(), job.pages.len()))
        }
        "cbz_flat" => stage_archive(job, false, true, check_cancel),
        "cbz" => stage_archive(job, true, true, check_cancel),
        "zip_flat" => stage_archive(job, false, false, check_cancel),
        _ => stage_archive(job, true, false, check_cancel),
    }
}
