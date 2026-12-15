"""Win32 isolation and the WinApp CLI's non-input UI Automation commands."""

import ctypes as C
from ctypes import wintypes as W
import json
import os
from pathlib import Path
import subprocess
import time
import uuid


USER = C.WinDLL("user32", use_last_error=True)
KERNEL = C.WinDLL("kernel32", use_last_error=True)
CREATE_NO_WINDOW = 0x08000000
CREATE_SUSPENDED = 4
WAIT_TIMEOUT = 258


class StartupInfo(C.Structure):
    _fields_ = [
        ("cb", W.DWORD), ("reserved", W.LPWSTR), ("desktop", W.LPWSTR),
        ("title", W.LPWSTR), ("x", W.DWORD), ("y", W.DWORD),
        ("width", W.DWORD), ("height", W.DWORD), ("x_chars", W.DWORD),
        ("y_chars", W.DWORD), ("fill", W.DWORD), ("flags", W.DWORD),
        ("show", W.WORD), ("reserved_size", W.WORD), ("reserved_data", C.c_void_p),
        ("stdin", W.HANDLE), ("stdout", W.HANDLE), ("stderr", W.HANDLE),
    ]


class ProcessInfo(C.Structure):
    _fields_ = [
        ("process", W.HANDLE), ("thread", W.HANDLE), ("pid", W.DWORD), ("tid", W.DWORD),
    ]


class BasicJobLimits(C.Structure):
    _fields_ = [
        ("process_time", C.c_int64), ("job_time", C.c_int64), ("flags", W.DWORD),
        ("min_working_set", C.c_size_t), ("max_working_set", C.c_size_t),
        ("active_processes", W.DWORD), ("affinity", C.c_size_t),
        ("priority_class", W.DWORD), ("scheduling_class", W.DWORD),
    ]


class JobLimits(C.Structure):
    _fields_ = [
        ("basic", BasicJobLimits), ("io_counters", C.c_uint64 * 6),
        ("process_memory", C.c_size_t), ("job_memory", C.c_size_t),
        ("peak_process_memory", C.c_size_t), ("peak_job_memory", C.c_size_t),
    ]


def bind(dll, name, params, result):
    function = getattr(dll, name)
    function.argtypes = params
    function.restype = result
    return function


create_desktop = bind(USER, "CreateDesktopW",
                      [W.LPCWSTR, W.LPCWSTR, C.c_void_p, W.DWORD, W.DWORD, C.c_void_p], W.HANDLE)
close_desktop = bind(USER, "CloseDesktop", [W.HANDLE], W.BOOL)
thread_desktop = bind(USER, "GetThreadDesktop", [W.DWORD], W.HANDLE)
object_info = bind(USER, "GetUserObjectInformationW",
                   [W.HANDLE, C.c_int, C.c_void_p, W.DWORD, C.POINTER(W.DWORD)], W.BOOL)
create_process = bind(KERNEL, "CreateProcessW", [
    W.LPCWSTR, W.LPWSTR, C.c_void_p, C.c_void_p, W.BOOL, W.DWORD, C.c_void_p, W.LPCWSTR,
    C.POINTER(StartupInfo), C.POINTER(ProcessInfo),
], W.BOOL)
create_job = bind(KERNEL, "CreateJobObjectW", [C.c_void_p, W.LPCWSTR], W.HANDLE)
set_job_info = bind(KERNEL, "SetInformationJobObject",
                    [W.HANDLE, C.c_int, C.c_void_p, W.DWORD], W.BOOL)
assign_job = bind(KERNEL, "AssignProcessToJobObject", [W.HANDLE, W.HANDLE], W.BOOL)
resume = bind(KERNEL, "ResumeThread", [W.HANDLE], W.DWORD)
wait = bind(KERNEL, "WaitForSingleObject", [W.HANDLE, W.DWORD], W.DWORD)
exit_code = bind(KERNEL, "GetExitCodeProcess", [W.HANDLE, C.POINTER(W.DWORD)], W.BOOL)
terminate = bind(KERNEL, "TerminateProcess", [W.HANDLE, W.UINT], W.BOOL)
close_handle = bind(KERNEL, "CloseHandle", [W.HANDLE], W.BOOL)


def check(result):
    if not result:
        raise C.WinError(C.get_last_error())
    return result


def current_desktop():
    buffer = C.create_unicode_buffer(256)
    desktop = thread_desktop(KERNEL.GetCurrentThreadId())
    check(object_info(desktop, 2, buffer, C.sizeof(buffer), None))  # UOI_NAME
    return buffer.value


def run_isolated(command, cwd, *, timeout=420):
    """Start the worker on a private desktop, without ever making it the input desktop."""
    name = "WheatQa" + uuid.uuid4().hex[:12]
    # Access needed to initialize windows and inspect the desktop. Omit DESKTOP_SWITCHDESKTOP.
    desktop = check(create_desktop(name, None, None, 0, 0x00FF, None))
    process = ProcessInfo()
    job = None
    assigned = False
    try:
        job = check(create_job(None, None))
        limits = JobLimits()
        limits.basic.flags = 0x2000  # JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
        check(set_job_info(job, 9, C.byref(limits), C.sizeof(limits)))  # ExtendedLimitInformation
        startup = StartupInfo()
        startup.cb = C.sizeof(startup)
        startup.desktop = f"WinSta0\\{name}"
        argv = [str(part) for part in (*command, name)]
        arguments = C.create_unicode_buffer(subprocess.list2cmdline(argv))
        check(create_process(argv[0], arguments, None, None, False, CREATE_NO_WINDOW | CREATE_SUSPENDED,
                             None, str(cwd), C.byref(startup), C.byref(process)))
        check(assign_job(job, process.process))
        assigned = True
        if resume(process.thread) == 0xFFFFFFFF:
            raise C.WinError(C.get_last_error())
        deadline = time.monotonic() + timeout
        while (status := wait(process.process, 250)) == WAIT_TIMEOUT:
            if time.monotonic() >= deadline:
                raise TimeoutError(f"后台验收超过 {timeout} 秒")
        if status != 0:
            raise C.WinError(C.get_last_error())
        result = W.DWORD()
        check(exit_code(process.process, C.byref(result)))
        return result.value
    finally:
        if process.process and not assigned:
            terminate(process.process, 1)
        if job:
            close_handle(job)
        if process.process:
            wait(process.process, 5000)
            close_handle(process.process)
            close_handle(process.thread)
        close_desktop(desktop)


def until(probe, description, seconds=15):
    deadline = time.monotonic() + seconds
    while True:
        result = probe()
        if result:
            return result
        if time.monotonic() >= deadline:
            raise TimeoutError(description)
        time.sleep(0.15)


class WinApp:
    def __init__(self, tool, pid):
        self.tool = Path(tool)
        self.pid = pid
        self.env = {**os.environ, "WINAPP_CLI_TELEMETRY_OPTOUT": "1"}
        self.main = until(
            lambda: self.window(lambda item: item["className"] == "Tauri Window"
                                and item.get("title") == "wheat-translator"),
            "找不到测试副本的主窗口",
            seconds=25,
        )["hwnd"]

    def command(self, verb, *options, allow_missing=False):
        result = subprocess.run(
            [str(self.tool), "ui", verb, *map(str, options), "--json"], env=self.env,
            capture_output=True, encoding="utf-8", errors="replace", timeout=25,
            creationflags=CREATE_NO_WINDOW,
        )
        if result.returncode and not (allow_missing and result.returncode == 1 and result.stdout):
            raise RuntimeError(f"winapp ui {verb} {options}: {result.stdout} {result.stderr}")
        return json.loads(result.stdout)

    def windows(self):
        entries = self.command("list-windows", "-a", self.pid, allow_missing=True)
        if not isinstance(entries, list):
            raise RuntimeError(f"无法枚举测试窗口: {entries}")
        if any(row["processId"] != self.pid or row["isForeground"] for row in entries):
            raise RuntimeError("窗口不属于后台测试副本")
        return entries

    def window(self, condition):
        matches = [row for row in self.windows() if condition(row)]
        if len(matches) > 1:
            raise RuntimeError(f"符合条件的窗口不唯一: {matches}")
        return matches[0] if matches else None

    def search(self, name, hwnd, kind, root=None):
        filters = ("--root", root) if root else ()
        result = self.command("search", name, "-w", hwnd, "--type", kind, *filters, allow_missing=True)
        return result["matches"]

    def control(self, name, hwnd, kind, root=None):
        matches = [item for item in self.search(name, hwnd, kind, root)
                   if item["name"] == name or item.get("automationId") == name]
        if len(matches) > 1:
            raise RuntimeError(f"控件名称不唯一: {name}")
        return matches[0] if matches and matches[0]["isEnabled"] else None

    def invoke(self, name, hwnd=None):
        hwnd = hwnd or self.main
        button = until(lambda: self.control(name, hwnd, "Button"), f"找不到按钮 {name}")
        self.invoke_selector(button["selector"], hwnd, "Button")

    def invoke_selector(self, selector, hwnd, kind):
        result = self.command("invoke", selector, "-w", hwnd, "--type", kind, "--action", "invoke")
        if result.get("pattern") != "InvokePattern":
            raise RuntimeError(f"控件未通过 InvokePattern 触发: {result}")

    def save_dialog(self, button, title, destination, *, cancel=False, overwrite=False):
        self.invoke(button)
        dialog = until(
            lambda: self.window(lambda item: item["className"] == "#32770"
                                and item["ownerHwnd"] == self.main and item.get("title") == title),
            f"找不到原生保存框 {title}",
        )
        hwnd = dialog["hwnd"]
        edit = until(lambda: self.control("文件名:", hwnd, "Edit", "FileNameControlHost"),
                     "找不到原生文件名输入框")
        selector = edit["selector"]
        self.command("set-value", selector, destination, "-w", hwnd, "--type", "Edit")
        value = self.command("get-value", selector, "-w", hwnd)
        if value["text"] != str(destination):
            raise RuntimeError(f"原生文件名读回不一致: {value}")
        self.invoke("取消" if cancel else "保存(S)", hwnd)
        if overwrite:
            prompt = until(
                lambda: self.window(lambda row: row["className"] == "#32770" and row["ownerHwnd"] == hwnd
                                    and "确认" in row.get("title", "")),
                "找不到原生覆盖确认框",
            )
            yes = [row for row in self.search("是", prompt["hwnd"], "Button")
                   if row["name"].startswith("是") and row["isEnabled"]]
            if len(yes) != 1:
                raise RuntimeError(f"找不到唯一的原生确认按钮: {yes}")
            self.invoke_selector(yes[0]["selector"], prompt["hwnd"], "Button")
        until(lambda: not self.window(lambda row: row["hwnd"] == hwnd), f"保存框 {title} 未关闭")
        return {"title": title, "hwnd": hwnd, "is_foreground": dialog["isForeground"],
                "path_readback": str(destination), "overwrite_confirmed": overwrite}
