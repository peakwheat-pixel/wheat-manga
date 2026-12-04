pub mod ai;
pub mod commands;
pub mod db;
pub mod error;
pub mod media;
pub mod pipeline;
pub mod security;
pub mod state;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_phase1_2_audit;
#[cfg(test)]
mod tests_phase2;
#[cfg(test)]
mod tests_phase2_fixes;

use std::sync::atomic::AtomicBool;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use tokio::sync::Mutex;

use ai::engine_hub::EngineHub;
use ai::registry::scan_models_dir;
use db::paths::AppPaths;
use db::DbManager;
use state::AppState;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let paths = AppPaths::resolve_default().expect("无法初始化 NewMangaV2 数据目录");
    let initial_models = scan_models_dir(&paths.models_dir).unwrap_or_default();
    let db = Arc::new(DbManager::open(paths).expect("无法初始化 SQLite WAL 连接池"));
    let engine_hub = Arc::new(EngineHub::new());
    let pipeline_lock = Arc::new(Mutex::new(()));
    let app_state = AppState {
        db,
        model_registry: Arc::new(RwLock::new(initial_models)),
        engine_hub: engine_hub.clone(),
        pipeline_cancel: Arc::new(AtomicBool::new(false)),
        pipeline_lock: pipeline_lock.clone(),
    };

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(app_state)
        .setup(move |_app| {
            // 空闲超过 60 秒后自动释放视觉模型显存，给 Ollama/其它应用腾出空间
            tauri::async_runtime::spawn(async move {
                let mut ticker = tokio::time::interval(Duration::from_secs(15));
                loop {
                    ticker.tick().await;
                    if let Ok(_guard) = pipeline_lock.try_lock() {
                        engine_hub.maybe_release_if_idle(Duration::from_secs(60));
                    }
                }
            });
            Ok(())
        })
        .register_uri_scheme_protocol("nm", media::protocol::handle_nm_protocol)
        .invoke_handler(tauri::generate_handler![
            commands::books::list_books,
            commands::books::import_book_folder,
            commands::books::import_book_archive,
            commands::books::import_book_pdf,
            commands::books::import_book_images,
            commands::books::list_book_pages,
            commands::books::update_book_options,
            commands::books::delete_book,
            commands::books::get_reading_state,
            commands::books::save_reading_state,
            commands::books::reveal_book_source,
            commands::settings::get_app_info,
            commands::settings::scan_models,
            commands::settings::list_fonts,
            commands::settings::get_settings_map,
            commands::settings::set_setting_value,
            commands::settings::list_prompt_templates,
            commands::settings::list_providers,
            commands::settings::save_provider,
            commands::settings::delete_provider_secret,
            commands::settings::create_backup,
            commands::settings::list_backups,
            commands::settings::restore_backup,
            commands::settings::open_app_subdir,
            commands::pipeline::list_page_regions,
            commands::pipeline::run_book_pipeline,
            commands::pipeline::run_page_pipeline,
            commands::pipeline::retry_failed_pages,
            commands::pipeline::cancel_pipeline,
            commands::pipeline::re_inpaint_region,
            commands::pipeline::retranslate_region,
            commands::pipeline::release_vram,
            commands::pipeline::list_glossary_terms,
            commands::pipeline::upsert_glossary_term,
            commands::pipeline::delete_glossary_term,
            commands::pipeline::extract_book_glossary,
            commands::pipeline::upsert_prompt_template,
            commands::pipeline::delete_prompt_template,
        ])
        .run(tauri::generate_context!())
        .expect("启动 New Manga v2 失败");
}
