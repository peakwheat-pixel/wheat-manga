use std::fs::{self, File, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

use uuid::Uuid;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use crate::db::DbManager;
use crate::error::{AppError, AppResult};
use crate::export::chapter_layout::{build_chapter_groups, chapter_page_name};
use crate::export::comic_info::build_comic_info_xml;
use crate::export::export_fs::file_identity;
use crate::export::types::{ExportTarget, FinalizeJob};

pub(super) fn prefixed_folder_name(prefix: &str, title: &str) -> String {
    let safe_title: String = title.trim().chars().take(80).map(|ch| {
        if ch.is_control() || "<>:\"/\\|?*".contains(ch) { '_' } else { ch }
    }).collect();
    let safe_title = safe_title.trim_end_matches(['.', ' ']);
    let safe_prefix = if prefix.trim().is_empty() { "图片" } else { prefix.trim() };
    if safe_title.is_empty() { safe_prefix.into() } else { format!("{safe_prefix} - {safe_title}") }
}

pub(super) struct StagedImageDirectory {
    path: PathBuf,
    identity: (u64, u64),
    total_bytes: u64,
    cleanup: bool,
}

impl StagedImageDirectory {
    fn create(path: PathBuf) -> AppResult<Self> {
        fs::create_dir(&path)?;
        let Some(identity) = file_identity(&path) else {
            let _ = fs::remove_dir(&path);
            return Err(AppError::Validation("无法确认图片暂存目录的物理身份".into()));
        };
        Ok(Self { path, identity, total_bytes: 0, cleanup: true })
    }

    pub(super) fn stage(job: &FinalizeJob, split_by_chapter: bool, check_cancel: bool) -> AppResult<Self> {
        job.target.validate_parent()?;
        let path = job.target.path().with_file_name(format!(".nmv2-images-{}", Uuid::new_v4()));
        let mut staged = Self::create(path)?;
        let groups = build_chapter_groups(&job.pages, &job.chapter_map, split_by_chapter, false);
        for group in groups {
            let dest_dir = match &group.folder_name {
                Some(sub) => {
                    let dir = staged.path.join(sub);
                    fs::create_dir(&dir)?;
                    dir
                }
                None => staged.path.clone(),
            };
            for (index, page) in group.pages.iter().enumerate() {
                if check_cancel && job.cancelled.load(Ordering::Relaxed) {
                    return Err(AppError::NotFound("导出已取消".to_string()));
                }
                staged.ensure_owned()?;
                let name = chapter_page_name(index, &page.file_path);
                staged.total_bytes += copy_new_file(&page.file_path, &dest_dir.join(name))?;
            }
        }
        Ok(staged)
    }

    pub(super) fn stage_chapter_archives(job: &FinalizeJob, check_cancel: bool, as_cbz: bool) -> AppResult<Self> {
        job.target.validate_parent()?;
        let kind = if as_cbz { "cbzs" } else { "zips" };
        let ext = if as_cbz { "cbz" } else { "zip" };
        let path = job.target.path().with_file_name(format!(".nmv2-{kind}-{}", Uuid::new_v4()));
        let mut staged = Self::create(path)?;
        let groups = build_chapter_groups(&job.pages, &job.chapter_map, true, true);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        let xml_opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        for group in groups {
            if check_cancel && job.cancelled.load(Ordering::Relaxed) {
                return Err(AppError::NotFound("导出已取消".to_string()));
            }
            staged.ensure_owned()?;
            let archive_path = staged.path.join(format!("{}.{ext}", group.zip_stem));
            let file = OpenOptions::new().write(true).create_new(true).open(&archive_path)?;
            let mut zip = ZipWriter::new(BufWriter::with_capacity(1024 * 1024, file));
            if as_cbz {
                let xml = build_comic_info_xml(
                    &job.book_meta,
                    &group.chapter_title,
                    group.chapter_number,
                    group.pages.len(),
                    job.include_text,
                );
                zip.start_file("ComicInfo.xml", xml_opts)?;
                zip.write_all(xml.as_bytes())?;
            }
            for (index, page) in group.pages.iter().enumerate() {
                if check_cancel && job.cancelled.load(Ordering::Relaxed) {
                    return Err(AppError::NotFound("导出已取消".to_string()));
                }
                zip.start_file(chapter_page_name(index, &page.file_path), opts)?;
                let mut src = File::open(&page.file_path)?;
                std::io::copy(&mut src, &mut zip)?;
            }
            zip.finish()?;
            staged.total_bytes += fs::metadata(&archive_path)?.len();
        }
        Ok(staged)
    }

    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    fn is_owned(&self) -> bool {
        self.path.canonicalize().as_deref().ok() == Some(self.path())
            && file_identity(&self.path) == Some(self.identity)
    }

    fn ensure_owned(&self) -> AppResult<()> {
        if !self.is_owned() {
            return Err(AppError::Validation("图片暂存目录发生变化，已停止导出".into()));
        }
        Ok(())
    }

    pub(super) fn commit(&self, db: &DbManager, target: &ExportTarget) -> AppResult<u64> {
        let _guard = db.lock_source_commit();
        self.ensure_owned()?;
        target.validate(db)?;
        self.publish(target.path())?;
        Ok(self.total_bytes)
    }

    #[cfg(windows)]
    fn publish(&self, dest: &Path) -> AppResult<()> {
        use std::os::windows::ffi::OsStrExt;
        #[link(name = "kernel32")]
        extern "system" {
            fn MoveFileW(existing: *const u16, new: *const u16) -> i32;
        }
        let from: Vec<_> = self.path.as_os_str().encode_wide().chain([0]).collect();
        let to: Vec<_> = dest.as_os_str().encode_wide().chain([0]).collect();
        // MoveFileW 不覆盖已有目标，两条路径以 NUL 结尾且缓冲区在调用期间有效。
        if unsafe { MoveFileW(from.as_ptr(), to.as_ptr()) } == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        Ok(())
    }

    #[cfg(not(windows))]
    fn publish(&self, dest: &Path) -> AppResult<()> {
        // create_dir 原子保留一个全新目录，避免 rename 替换并发创建的空目录。
        let mut target = Self::create(dest.to_path_buf())?;
        for entry in fs::read_dir(&self.path)? {
            let entry = entry?;
            target.ensure_owned()?;
            copy_new_file(&entry.path(), &target.path.join(entry.file_name()))?;
        }
        target.cleanup = false;
        Ok(())
    }
}

impl Drop for StagedImageDirectory {
    fn drop(&mut self) {
        if self.cleanup && self.is_owned() {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

fn copy_new_file(source: &Path, destination: &Path) -> AppResult<u64> {
    let mut source = File::open(source)?;
    let mut destination = OpenOptions::new().write(true).create_new(true).open(destination)?;
    Ok(std::io::copy(&mut source, &mut destination)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export::archive::stage_export_output;
    use crate::export::types::StoredExportPage;
    use crate::tests_final_audit::tmp_fa;

    #[test]
    fn image_directory_saves_ordered_pages_and_keeps_an_existing_target() {
        let (root, _, db) = tmp_fa("image-directory-export");
        let pages = ["first.png", "second.png"].into_iter().enumerate().map(|(i, name)| {
            let file_path = root.join(name);
            fs::write(&file_path, name.as_bytes()).unwrap();
            StoredExportPage {
                page_index: i, page_id: format!("p{i}"), source_width: 1, source_height: 1,
                file_path, regions: Vec::new(), text_runs: None,
            }
        }).collect();
        let target = ExportTarget::capture_image_directory(root.join("."), "合成测试").unwrap();
        let job = FinalizeJob {
            export_format: "images".into(), include_text: false, target, pages,
            chapter_map: Default::default(),
            book_meta: Default::default(),
            cancelled: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        };
        let output = job.target.path();
        let canceled = stage_export_output(&job).unwrap();
        let temporary = canceled.tmp_path().to_path_buf();
        drop(canceled);
        assert!(!temporary.exists() && !output.exists());

        let staged = stage_export_output(&job).unwrap();
        fs::create_dir(output).unwrap();
        fs::write(output.join("sentinel.txt"), b"keep").unwrap();
        assert!(staged.commit(&db).is_err());
        assert_eq!(fs::read(output.join("sentinel.txt")).unwrap(), b"keep");
        assert!(!output.join("0001.png").exists());
        fs::remove_file(output.join("sentinel.txt")).unwrap();
        fs::remove_dir(output).unwrap();

        let result = stage_export_output(&job).unwrap().commit(&db).unwrap();
        assert_eq!(result.page_count, 2);
        assert_eq!(result.total_bytes, 19);
        assert_eq!(fs::read(output.join("0001.png")).unwrap(), b"first.png");
        assert_eq!(fs::read(output.join("0002.png")).unwrap(), b"second.png");
    }
}
