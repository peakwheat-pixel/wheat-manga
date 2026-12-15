pub mod instance;
pub mod startup;

use crate::{ai, db::repo_settings, state::AppState};
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, RunEvent, WindowEvent};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons};

#[derive(Default)]
struct Desktop {
    available: bool,
    quitting: AtomicBool,
    responding: AtomicBool,
    confirmed: AtomicBool,
    cleaned: AtomicBool,
}

fn option(app: &AppHandle, key: &str, default: bool) -> bool {
    repo_settings::get_all_settings(&app.state::<AppState>().db)
        .ok()
        .and_then(|s| s.get(key).and_then(|v| v.as_bool()))
        .unwrap_or(default)
}

pub fn restore(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

fn tray_icon(app: &AppHandle) -> Option<tauri::image::Image<'_>> {
    tauri::image::Image::from_bytes(include_bytes!("../../icons/tray.png"))
        .ok()
        .or_else(|| app.default_window_icon().cloned())
}

fn window_icon(app: &AppHandle) -> Option<tauri::image::Image<'_>> {
    tauri::image::Image::from_bytes(include_bytes!("../../icons/128x128.png"))
        .ok()
        .or_else(|| app.default_window_icon().cloned())
}

fn install(app: &AppHandle) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, "open", "打开主窗口", true, None::<&str>)?;
    let progress = MenuItem::with_id(app, "progress", "显示翻译进度", true, None::<&str>)?;
    let release = MenuItem::with_id(app, "release", "释放显存和内存", true, None::<&str>)?;
    let separator = PredefinedMenuItem::separator(app)?;
    let quit = MenuItem::with_id(app, "quit", "退出软件", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &progress, &release, &separator, &quit])?;
    let mut tray = TrayIconBuilder::with_id("desktop")
        .tooltip("wheat-translator")
        .menu(&menu)
        .show_menu_on_left_click(false);
    if let Some(icon) = tray_icon(app) {
        tray = tray.icon(icon);
    }
    tray.on_tray_icon_event(|tray, event| {
        if matches!(
            event,
            TrayIconEvent::DoubleClick {
                button: MouseButton::Left,
                ..
            }
        ) {
            restore(tray.app_handle());
        }
    })
    .on_menu_event(|app, event| match event.id.as_ref() {
        "open" => restore(app),
        "progress" => {
            restore(app);
            let _ = app.emit_to("main", "desktop:progress", ());
        }
        "release" => {
            let app = app.clone();
            tauri::async_runtime::spawn(async move {
                let result = crate::commands::pipeline::release_vram(app.state::<AppState>(), None).await;
                app.dialog()
                    .message(result.unwrap_or_else(|e| e.to_string()))
                    .title("释放显存和内存")
                    .show(|_| {});
            });
        }
        "quit" => request_quit(app),
        _ => {}
    })
    .build(app)?;
    Ok(())
}

pub fn setup(app: &tauri::App, signal: instance::Signal) {
    let handle = app.handle();
    if let (Some(window), Some(icon)) = (handle.get_webview_window("main"), window_icon(handle)) {
        let _ = window.set_icon(icon);
    }
    let available = match install(handle) {
        Ok(()) => true,
        Err(e) => {
            handle
                .dialog()
                .message(format!("无法创建托盘图标，已恢复普通窗口模式。{e}"))
                .show(|_| {});
            false
        }
    };
    app.manage(Desktop {
        available,
        ..Default::default()
    });
    instance::listen(handle.clone(), signal);
    if !available || !option(handle, "desktop.start_hidden", false) {
        restore(handle);
    }
}

fn request_quit(app: &AppHandle) {
    let desktop = app.state::<Desktop>();
    if desktop.quitting.swap(true, Ordering::SeqCst) {
        restore(app);
        return;
    }
    desktop.responding.store(false, Ordering::SeqCst);
    let busy = app
        .state::<AppState>()
        .pipeline_lock_holder
        .read()
        .ok()
        .and_then(|g| *g);
    if busy.is_some() {
        restore(app);
    }
    let _ = app.emit_to("main", "desktop:quit", busy);
    // 前端未加载或无响应时不直接丢弃数据，提供原生退出确认。
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(12)).await;
        let desktop = app.state::<Desktop>();
        if desktop.quitting.load(Ordering::SeqCst)
            && !desktop.responding.load(Ordering::SeqCst)
            && !desktop.confirmed.load(Ordering::SeqCst)
        {
            restore(&app);
            let handle = app.clone();
            app.dialog()
                .message("窗口未响应退出请求。未保存的编辑可能丢失，仍要退出吗？")
                .buttons(MessageDialogButtons::OkCancel)
                .show(move |yes| {
                    if yes {
                        shutdown(&handle);
                    } else {
                        handle.state::<Desktop>().quitting.store(false, Ordering::SeqCst);
                    }
                });
        }
    });
}

#[tauri::command]
pub fn finish_quit(app: AppHandle, proceed: Option<bool>) {
    let desktop = app.state::<Desktop>();
    if !desktop.quitting.load(Ordering::SeqCst) {
        return;
    }
    desktop.responding.store(true, Ordering::SeqCst);
    let Some(proceed) = proceed else { return };
    if !proceed {
        desktop.quitting.store(false, Ordering::SeqCst);
        restore(&app);
    } else {
        shutdown(&app);
    }
}

fn shutdown(app: &AppHandle) {
    if app.state::<Desktop>().confirmed.swap(true, Ordering::SeqCst) {
        return;
    }
    let state = app.state::<AppState>();
    state.pipeline_cancel.store(true, Ordering::SeqCst);
    let lock = state.pipeline_lock.clone();
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        match tokio::time::timeout(std::time::Duration::from_secs(60), lock.lock_owned()).await {
            Ok(guard) => {
                app.manage(ExitGuard(guard));
                app.exit(0);
            }
            Err(_) => {
                let desktop = app.state::<Desktop>();
                desktop.confirmed.store(false, Ordering::SeqCst);
                desktop.quitting.store(false, Ordering::SeqCst);
                restore(&app);
                app.dialog()
                    .message("后台任务仍在收尾，为保护数据已暂停退出，请稍后重试。")
                    .show(|_| {});
            }
        }
    });
}

struct ExitGuard(#[allow(dead_code)] tokio::sync::OwnedMutexGuard<()>);

pub fn on_event(app: &AppHandle, event: RunEvent) {
    let desktop = app.state::<Desktop>();
    match event {
        RunEvent::WindowEvent {
            label,
            event: WindowEvent::CloseRequested { api, .. },
            ..
        } if label == "main" => {
            api.prevent_close();
            if desktop.quitting.load(Ordering::SeqCst) {
                return;
            }
            if desktop.available && option(app, "desktop.close_to_tray", true) {
                if let Some(window) = app.get_webview_window("main") {
                    if window.hide().is_ok() && !option(app, "desktop.notified", false) {
                        app.dialog().message("软件已最小化到系统托盘，任务继续运行。双击图标恢复窗口，右键选择「退出软件」可完全退出。").show(|_|{});
                        let _ = repo_settings::set_setting(
                            &app.state::<AppState>().db,
                            "desktop.notified".into(),
                            true.into(),
                        );
                    }
                }
            } else {
                request_quit(app);
            }
        }
        RunEvent::ExitRequested { .. } | RunEvent::Exit if !desktop.cleaned.swap(true, Ordering::SeqCst) => {
            let state = app.state::<AppState>();
            state.pipeline_cancel.store(true, Ordering::SeqCst);
            if option(app, "desktop.stop_services", true) {
                ai::llm_process::kill_spawned_children();
            }
            state.engine_hub.release_all();
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use crate::{ai::idle_reaper::read_kill_llm_on_idle, commands::settings_validation::save_setting_validated};
    #[test]
    fn idle_service_policy_is_independent_of_tray_and_persists() {
        let (_root, paths, db) = crate::tests_final_audit::tmp_fa("tray");
        let set = |key: &str, val: bool| save_setting_validated(&db, key.into(), val.into()).unwrap();
        set("vram.kill_llm_on_idle", true);
        assert!(read_kill_llm_on_idle(&db));
        set("desktop.close_to_tray", false);
        assert!(read_kill_llm_on_idle(&db));
        set("desktop.close_to_tray", true);
        set("desktop.stop_services", false);
        set("desktop.start_hidden", true);
        assert!(save_setting_validated(&db, "desktop.close_to_tray".into(), 1.into()).is_err());
        drop(db);
        let db = crate::db::DbManager::open(paths).unwrap();
        assert!(read_kill_llm_on_idle(&db));
        let settings = crate::db::repo_settings::get_all_settings(&db).unwrap();
        assert_eq!(settings["desktop.start_hidden"], true);
        assert_eq!(settings["desktop.stop_services"], false);
    }

    #[test]
    fn embedded_tray_and_window_icons_decode_with_rich_rgba_pixels() {
        for (bytes, expected) in [
            (include_bytes!("../../icons/tray.png").as_slice(), 32u32),
            (include_bytes!("../../icons/128x128.png").as_slice(), 128u32),
        ] {
            let img = tauri::image::Image::from_bytes(bytes).expect("PNG 图标必须能被解码");
            assert_eq!(img.width(), expected);
            assert_eq!(img.height(), expected);
            let rgba = img.rgba();
            assert_eq!(rgba.len(), (expected * expected * 4) as usize);
            // 校验包含透明圆角边角、丰富色彩（非纯色占位块）
            assert!(rgba.chunks_exact(4).any(|px| px[3] == 0));
            assert!(rgba.chunks_exact(4).filter(|px| px[3] > 200).count() > (expected * expected / 2) as usize);
            let unique: std::collections::HashSet<[u8; 4]> = rgba.chunks_exact(4).map(|p| [p[0], p[1], p[2], p[3]]).collect();
            assert!(unique.len() > 20);
        }
    }
}
