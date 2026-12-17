//! 审核修复（`docs/audit/fix-all-20261208.md`）新增回归测试的汇聚入口。
//! `lib.rs` 已接近 300 行上限，各组的新测试文件统一在这里注册，避免每新增一个文件都要改 `lib.rs`。

use std::path::PathBuf;

mod local_translation_fix;
mod dnt_postcheck;
mod chapter_batch;
mod g1_brush;
mod g2_detector;
mod g2_detector_input;
mod g3_db;
mod g4_pipeline;
mod translation_modes;
mod provider_start;
mod glossary_flow;
mod translation_assist;
mod translation_recovery;
mod g5_upscale_vram;
mod g6_fonts;
mod g6_import;
mod g6_media;
mod g7_export;
mod g8_workbench_sync;
mod g11_commands;
mod g11_typeset_count;
mod g12_translate;
mod g16_lock_pipeline;
mod g16_lock_translation;
mod g16_registry;
mod g16_test_isolation;
mod g17_section6;
#[cfg(windows)]
mod g18_archive_order;
mod g19_bookshelf_state;
mod pipeline_support;
mod webtoon_split;
mod circuit_breaker_and_ram_guard;
mod truncation_recovery;
mod export_and_relocate;

/// 把进程级全局日志目录切到临时目录，结束时恢复；调用方须持有 `crate::tests::LOG_TEST_LOCK`
struct LogDirGuard {
    dir: PathBuf,
    prev: Option<PathBuf>,
}

impl LogDirGuard {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("nmv2_fix_log_{tag}_{}", uuid::Uuid::new_v4()));
        let prev = crate::logging::set_logs_dir_for_test(Some(dir.clone()));
        Self { dir, prev }
    }
}

impl Drop for LogDirGuard {
    fn drop(&mut self) {
        let _ = crate::logging::set_logs_dir_for_test(self.prev.take());
        // 日志文件刚写完关闭时句柄可能还没在系统里释放：与 TempDirGuard 一样重试，删不掉会报出路径
        crate::tests::remove_dir_with_retry(&self.dir);
    }
}
