use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use windows_sys::Win32::System::JobObjects::*;
pub(super) fn attach(child: &std::process::Child) -> Option<std::os::windows::io::OwnedHandle> {
    // 不设置 KILL_ON_JOB_CLOSE，用户关闭“退出时结束服务”时允许进程继续运行。
    let raw = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
    if raw.is_null() {
        return None;
    }
    let job = unsafe { OwnedHandle::from_raw_handle(raw) };
    (unsafe { AssignProcessToJobObject(raw, child.as_raw_handle()) } != 0).then_some(job)
}

/// 新建进程以 CREATE_SUSPENDED 启动，确保创建子进程前已加入作业。
/// 标准库的 Child 不公开主线程句柄，按进程 ID 查找尚未运行的初始线程。
pub(super) fn resume(pid: u32) -> std::io::Result<()> {
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::System::{Diagnostics::ToolHelp::*, Threading::*};
    unsafe {
        let raw = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
        if raw == INVALID_HANDLE_VALUE {
            return Err(std::io::Error::last_os_error());
        }
        let snapshot = OwnedHandle::from_raw_handle(raw);
        let mut entry: THREADENTRY32 = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<THREADENTRY32>() as u32;
        let mut found = Thread32First(snapshot.as_raw_handle(), &mut entry);
        while found != 0 {
            if entry.th32OwnerProcessID == pid {
                let raw = OpenThread(
                    THREAD_SUSPEND_RESUME | THREAD_QUERY_LIMITED_INFORMATION,
                    0,
                    entry.th32ThreadID,
                );
                if raw.is_null() {
                    return Err(std::io::Error::last_os_error());
                }
                let thread = OwnedHandle::from_raw_handle(raw);
                if GetProcessIdOfThread(thread.as_raw_handle()) != pid {
                    return Err(std::io::Error::other("启动线程已退出"));
                }
                if ResumeThread(thread.as_raw_handle()) == u32::MAX {
                    return Err(std::io::Error::last_os_error());
                }
                return Ok(());
            }
            found = Thread32Next(snapshot.as_raw_handle(), &mut entry);
        }
    }
    Err(std::io::Error::other("未找到启动线程"))
}

pub(super) fn has_active_process(job: &OwnedHandle) -> bool {
    unsafe {
        let mut info: JOBOBJECT_BASIC_ACCOUNTING_INFORMATION = std::mem::zeroed();
        let ok = QueryInformationJobObject(
            job.as_raw_handle(),
            JobObjectBasicAccountingInformation,
            (&mut info as *mut JOBOBJECT_BASIC_ACCOUNTING_INFORMATION).cast(),
            std::mem::size_of_val(&info) as u32,
            std::ptr::null_mut(),
        );
        // 查询失败时仍保留作业句柄，由端口探测决定是否就绪。
        ok == 0 || info.ActiveProcesses > 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::process::CommandExt;
    use std::process::Command;
    use windows_sys::Win32::System::Threading::{CREATE_NO_WINDOW, CREATE_SUSPENDED};

    #[test]
    fn suspended_launcher_is_tracked_before_it_can_exit() {
        let mut child = Command::new("cmd.exe")
            .args(["/d", "/c", "exit", "0"])
            .creation_flags(CREATE_SUSPENDED | CREATE_NO_WINDOW)
            .spawn()
            .unwrap();
        let job = attach(&child);
        let active = job.as_ref().is_some_and(has_active_process);
        if let Err(e) = resume(child.id()) {
            let _ = child.kill();
            panic!("{e}");
        }
        assert!(child.wait().unwrap().success());
        assert!(active);
        // 进程句柄先变为有信号，作业统计会稍后更新。
        let job = job.unwrap();
        for _ in 0..100 {
            if !has_active_process(&job) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("启动进程退出后，作业仍然活跃");
    }
}
