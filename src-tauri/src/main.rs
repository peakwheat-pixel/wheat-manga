#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_stack_size(8 * 1024 * 1024)
        .build()
        .expect("初始化后台任务运行时失败");
    tauri::async_runtime::set(runtime.handle().clone());
    wheat_translator_lib::run();
}
