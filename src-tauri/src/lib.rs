pub mod ai;
pub mod commands;
pub mod db;
pub mod error;
pub mod export;
pub mod logging;
pub mod media;
pub mod pipeline;
pub mod security;
pub mod state;
mod desktop;
#[cfg(test)]
mod tests;
#[cfg(test)] mod tests_audit_round3;
#[cfg(test)] mod tests_audit_round4;
#[cfg(test)] mod tests_phase1_2_audit;
#[cfg(test)] mod tests_phase2;
#[cfg(test)] mod tests_phase2_fixes;
#[cfg(test)] mod tests_phase3_audit;
#[cfg(test)] mod tests_phase3_workbench;
#[cfg(test)]
mod tests_final_audit;
#[cfg(test)]
mod tests_final_audit_extra;
#[cfg(test)]
mod tests_final_audit_r5;
#[cfg(test)]
mod tests_final_audit_r5_pipe;
#[cfg(test)]
mod tests_final_audit_r6;
#[cfg(test)]
mod tests_final_audit_r6_pdf;
#[cfg(test)]
mod tests_final_audit_r6_text;
#[cfg(test)]
mod tests_final_audit_r6_font;
#[cfg(test)]
mod tests_final_audit_r6_vlm;
#[cfg(test)]
mod tests_final_audit_r7;
#[cfg(test)]
mod tests_final_audit_r7_lock;
#[cfg(test)]
mod tests_final_audit_r7_wb;
#[cfg(test)]
mod tests_final_audit_r7_conc;
#[cfg(test)]
mod tests_final_audit_r7_misc;
#[cfg(test)]
mod tests_phase4_export;
#[cfg(test)]
mod tests_phase4_fixes;
#[cfg(test)]
mod tests_p0_workflow;
#[cfg(test)]
mod tests_p1_bookshelf;
#[cfg(test)]
mod tests_p1_b_features;
#[cfg(test)]
mod tests_p1_b_media;
#[cfg(test)]
mod tests_inpaint_quality;
#[cfg(test)]
mod tests_basalt_idle;
#[cfg(test)]
mod tests_staggered;
#[cfg(test)]
mod tests_efficiency;
#[cfg(test)]
mod tests_logging_and_fixes;
#[cfg(test)]
mod tests_vram_reclaim;
#[cfg(test)]
mod tests_p0_typeset_auto;
#[cfg(test)]
mod tests_workbench_enhancements;
#[cfg(test)]
mod tests_audit_fixes;

use std::sync::atomic::AtomicBool;
use std::sync::{Arc, RwLock};

use tokio::sync::Mutex;

use ai::engine_hub::EngineHub;
use ai::registry::scan_models_dir;
use db::paths::AppPaths;
use db::repo_page_status::recover_interrupted_pages;
use db::DbManager;
use state::AppState;

fn show_fatal_error(title: &str, message: &str) {
    eprintln!("[fatal] {title}: {message}");
    logging::log_error("app", "fatal", message, serde_json::json!({ "title": title }));
    #[cfg(target_os = "windows")]
    {
        #[link(name = "user32")]
        extern "system" {
            fn MessageBoxW(hwnd: isize, text: *const u16, caption: *const u16, u_type: u32) -> i32;
        }
        let mut t: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
        let mut m: Vec<u16> = message.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            MessageBoxW(0, m.as_mut_ptr(), t.as_mut_ptr(), 0x10);
        }
    }
}

fn fatal_exit(title: &str, message: String) -> ! {
    show_fatal_error(title, &message);
    std::process::exit(1);
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let paths = match AppPaths::resolve_default() {
        Ok(p) => p,
        Err(e) => fatal_exit("wheat-translator 启动失败", format!("无法初始化数据目录: {e}")),
    };
    // 同一数据根仅允许一个写入实例，锁随进程退出释放。
    let _instance = std::fs::OpenOptions::new().create(true).truncate(false).read(true).write(true)
        .open(paths.root.join(".instance.lock"))
        .unwrap_or_else(|e| fatal_exit("启动失败", format!("无法打开数据目录锁：{e}")));
    if let Err(e) = _instance.try_lock() {
        if desktop::instance::activate(&paths.root) { return; }
        fatal_exit("启动失败", format!("数据目录正在使用或无法加锁：{e}"));
    }
    let signal = desktop::instance::create(&paths.root);
    let models_dir = paths.models_dir.clone();
    let db = match DbManager::open(paths) {
        Ok(d) => Arc::new(d),
        Err(e) => fatal_exit("wheat-translator 启动失败", format!("无法打开 SQLite 数据库: {e}")),
    };
    logging::init(db.paths().logs_dir.clone());
    logging::log_info("app", "startup", &format!("wheat-translator {} 启动", env!("CARGO_PKG_VERSION")));
    let db_bg = db.clone();
    let engine_hub = Arc::new(EngineHub::new());
    let cancel_flag = Arc::new(AtomicBool::new(false));
    if let Err(e) = recover_interrupted_pages(&db) {
        eprintln!("[startup] 恢复上次中断残留页面状态失败: {e}");
        logging::log_error("app", "startup_recover", &e.to_string(), serde_json::json!({}));
    }
    export::cleanup_stale_export_dirs(&db.paths().root);

    let model_registry = Arc::new(RwLock::new(Vec::new()));
    let reg_bg = model_registry.clone();
    let pipeline_lock = Arc::new(Mutex::new(()));
    let app_state = AppState {
        db,
        model_registry,
        engine_hub: engine_hub.clone(),
        pipeline_cancel: cancel_flag,
        pipeline_lock: pipeline_lock.clone(),
        pipeline_lock_holder: Arc::new(RwLock::new(None)),
        export_manager: Arc::new(export::ExportManager::new()),
    };
    let export_manager_bg = app_state.export_manager.clone();

    let app = match tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(app_state)
        .setup(move |_app| {
            desktop::setup(_app, signal);
            // 启动阶段后台扫描外置模型目录（含 SHA-256 校验），不阻塞主窗口显示
            tauri::async_runtime::spawn(async move {
                if let Ok(Ok(scanned)) = tauri::async_runtime::spawn_blocking(move || scan_models_dir(&models_dir)).await {
                    if let Ok(mut guard) = reg_bg.write() {
                        *guard = scanned;
                    }
                }
            });
            // 每 30 秒巡检一次：回收被遗弃的导出会话；按视觉推理闲置时长自动释放显存并通知本机回环服务卸载
            ai::idle_reaper::spawn_idle_reaper(db_bg, engine_hub, pipeline_lock, export_manager_bg);
            Ok(())
        })
        .register_uri_scheme_protocol("nm", media::protocol::handle_nm_protocol)
        .invoke_handler(tauri::generate_handler![
            desktop::finish_quit,
            commands::books::list_books,
            commands::book_titles::suggest_book_title,
            commands::book_titles::save_book_titles,
            commands::title_catalog::open_gemini_web,
            commands::books::import_book_folder,
            commands::chapters::split_folder_chapters,
            commands::books::import_book_archive,
            commands::books::import_book_pdf,
            commands::books::import_book_images,
            commands::webtoon_split::smart_split_import_webtoon,
            commands::books::list_book_pages,
            commands::books::update_book_options,
            commands::books::delete_book,
            commands::books::get_reading_state,
            commands::books::save_reading_state,
            commands::books::reveal_book_source,
            commands::relocate::inspect_book_sources,
            commands::relocate::preview_relocate_source,
            commands::relocate::apply_relocate_source,
            commands::relocate::preview_migrate_source_prefix,
            commands::relocate::apply_migrate_source_prefix,
            commands::chapters::create_book,
            commands::chapters::update_book_meta,
            commands::chapters::batch_delete_books,
            commands::chapters::list_book_chapters,
            commands::chapters::import_chapter_to_book,
            commands::chapters::scan_chapters_for_book,
            commands::chapters::batch_import_chapters_to_book,
            commands::chapters::preview_organize_book_chapters,
            commands::chapters::apply_organize_book_chapters,
            commands::chapters::rename_chapter,
            commands::chapters::reorder_chapters,
            commands::archive_order::preview_archive_order,
            commands::archive_order::apply_archive_order,
            commands::chapters::delete_chapter,
            commands::chapters::list_tags,
            commands::chapters::upsert_tag,
            commands::chapters::delete_tag,
            commands::chapters::get_or_create_quick_workspace,
            commands::chapters::reset_quick_workspace,
            commands::chapters::promote_quick_workspace,
            commands::chapters::import_dropped_paths,
            commands::settings::get_app_info,
            commands::settings::scan_models,
            commands::settings::list_fonts,
            commands::settings::get_settings_map,
            commands::settings::set_setting_value,
            commands::settings::list_prompt_templates,
            commands::vision::translation_preference,
            commands::vision::test_vision,
            commands::vision::cancel_vision_test,
            commands::vision::revoke_images,
            commands::assistance::translation_assist,
            commands::assistance::apply_suggestions,
            commands::settings::list_providers,
            commands::settings::save_provider,
            commands::settings::delete_provider,
            commands::settings::delete_provider_secret,
            commands::settings::test_provider_connection,
            commands::settings::fetch_provider_models,
            commands::settings::create_backup,
            commands::settings::list_backups,
            commands::settings::restore_backup,
            commands::settings::delete_backup,
            commands::settings::open_app_subdir,
            commands::logs::get_recent_error_logs,
            commands::logs::clear_error_logs,
            commands::pipeline::list_page_regions,
            commands::pipeline::run_book_pipeline,
            commands::pipeline::run_page_pipeline,
            commands::pipeline::retry_failed_pages,
            commands::pipeline::cancel_pipeline,
            commands::pipeline::re_inpaint_region,
            commands::pipeline::ocr_single_region,
            commands::pipeline::retranslate_region,
            commands::pipeline::get_vram_status,
            commands::pipeline::apply_typeset_settings,
            commands::pipeline::count_typeset_targets,
            commands::pipeline::release_vram,
            commands::pipeline::restore_clean_brush,
            commands::pipeline::inpaint_clean_brush,
            commands::pipeline::list_glossary_terms,
            commands::pipeline::upsert_glossary_term,
            commands::pipeline::delete_glossary_term,
            commands::pipeline::extract_book_glossary,
            commands::pipeline::cancel_glossary,
            commands::pipeline::confirm_book_glossary,
            commands::pipeline::discard_book_glossary,
            commands::pipeline::upsert_prompt_template,
            commands::pipeline::delete_prompt_template,
            commands::workbench::create_region,
            commands::workbench::update_region,
            commands::workbench::delete_regions,
            commands::workbench::merge_regions,
            commands::workbench::sync_page_regions_snapshot,
            commands::workbench::set_page_locked,
            commands::workbench::list_issue_markers,
            commands::workbench::create_issue_marker,
            commands::workbench::update_issue_marker,
            commands::workbench::delete_issue_marker,
            commands::upscale_route::preview_upscaler,
            commands::export::begin_export_session,
            commands::export::list_pages_regions_batch,
            commands::export::set_export_page_text,
            commands::export::append_export_page,
            commands::export::finalize_export_session,
            commands::export::cancel_export_session,
            commands::export::save_http_plugin_secret,
            commands::export::delete_http_plugin_secret,
            commands::export::pick_export_target,
            commands::export::write_exported_file_bytes,
            commands::export::write_exported_text_file,
            commands::export::pick_import_text_file,
        ])
        .build(tauri::generate_context!())
    {
        Ok(app) => app,
        Err(e) => fatal_exit("wheat-translator 运行异常", format!("Tauri 主程序启动失败: {e}")),
    };

    app.run(desktop::on_event);
}
