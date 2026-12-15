//! 文件锁决定写入权，命名事件只负责通知同一会话、同一数据根的已有窗口。
use std::path::Path;

#[cfg(windows)]
mod windows {
    use super::*;
    use sha2::{Digest, Sha256};
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
    use windows_sys::Win32::System::Threading::*;

    pub type Signal = Option<OwnedHandle>;

    fn name(root: &Path) -> Vec<u16> {
        let path = root.canonicalize().unwrap_or_else(|_| root.to_owned());
        let hash = Sha256::digest(path.to_string_lossy().to_lowercase().as_bytes());
        format!(r"Local\wheat-translator-{:x}", hash)
            .encode_utf16()
            .chain([0])
            .collect()
    }

    pub fn create(root: &Path) -> Signal {
        // 自动重置，启动尚未完成时收到的唤醒保留到监听线程就绪。
        let handle = unsafe { CreateEventW(std::ptr::null(), 0, 0, name(root).as_ptr()) };
        if handle.is_null() {
            None
        } else {
            Some(unsafe { OwnedHandle::from_raw_handle(handle) })
        }
    }

    pub fn activate(root: &Path) -> bool {
        let name = name(root);
        for _ in 0..30 {
            let handle = unsafe { OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr()) };
            if !handle.is_null() {
                let ok = unsafe { SetEvent(handle) } != 0;
                unsafe {
                    CloseHandle(handle);
                }
                return ok;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        false
    }

    pub fn listen(app: tauri::AppHandle, signal: Signal) {
        if let Some(handle) = signal {
            std::thread::spawn(move || {
                while unsafe { WaitForSingleObject(handle.as_raw_handle(), INFINITE) } == WAIT_OBJECT_0 {
                    super::super::restore(&app);
                }
            });
        }
    }
}
#[cfg(windows)]
pub use windows::*;
#[cfg(not(windows))]
pub type Signal = ();
#[cfg(not(windows))]
pub fn create(_: &Path) {}
#[cfg(not(windows))]
pub fn activate(_: &Path) -> bool {
    false
}
#[cfg(not(windows))]
pub fn listen(_: tauri::AppHandle, _: Signal) {}
