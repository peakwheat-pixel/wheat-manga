pub mod ai;
pub mod commands;
pub mod db;
pub mod error;
pub mod media;
pub mod security;
pub mod state;
#[cfg(test)]
mod tests;

use std::sync::{Arc, RwLock};

use ai::registry::scan_models_dir;
use db::paths::AppPaths;
use db::DbManager;
use state::AppState;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let paths = AppPaths::resolve_default().expect("无法初始化 NewMangaV2 数据目录");
    let initial_models = scan_models_dir(&paths.models_dir).unwrap_or_default();
    let db = Arc::new(DbManager::open(paths).expect("无法初始化 SQLite WAL 连接池"));
    let app_state = AppState {
        db,
        model_registry: Arc::new(RwLock::new(initial_models)),
    };

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(app_state)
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
        ])
        .run(tauri::generate_context!())
        .expect("启动 New Manga v2 失败");
}
