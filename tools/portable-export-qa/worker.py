"""Exercise the packaged app from inside the private Win32 desktop."""

from collections import deque
from contextlib import redirect_stderr, redirect_stdout
from dataclasses import dataclass
import json
import os
from pathlib import Path
import subprocess
import sys
import traceback
from urllib.error import URLError
from urllib.request import build_opener, ProxyHandler

import websocket

from desktop import CREATE_NO_WINDOW, WinApp, current_desktop, until
from fixtures import BOOK, change_target, digest, require, seed, validate_output, validate_run, write_json


@dataclass(frozen=True)
class Export:
    name: str
    button: str
    title: str
    mutation: str
    raw_button: str | None = None


EXPORTS = (
    Export("book.zip", "选择路径并导出", f"导出 {BOOK}", "create", "使用原图继续"),
    Export("book.pdf", "选择路径并导出", f"导出 {BOOK}", "rewrite", "使用原图继续"),
    Export("page.png", "导出PNG", "导出第 1 页 PNG", "create", "使用原图导出"),
    Export("proof.json", "导出 wheat-translator JSON", "导出整书校对 JSON", "replace"),
    Export("proof.txt", "导出 LabelPlus TXT", "导出整书 LabelPlus TXT", "create"),
)
ACTIONS = ("cancel", "changed", "saved")


class WebView:
    """DevTools reads test state, selects the HTML format and pauses the original text IPC."""

    def __init__(self, profile, app):
        opener = build_opener(ProxyHandler({}))
        port_file = profile / "EBWebView" / "DevToolsActivePort"

        def app_port():
            require(app.poll() is None, f"测试副本提前退出: {app.returncode}")
            try:
                lines = port_file.read_text(encoding="ascii").splitlines()
            except FileNotFoundError:
                return None
            return int(lines[0]) if len(lines) >= 2 else None

        self.port = until(app_port, "测试 WebView2 未创建调试端口", seconds=25)
        local = f"127.0.0.1:{self.port}"

        def debugger_url():
            require(app.poll() is None, f"测试副本提前退出: {app.returncode}")
            try:
                with opener.open(f"http://{local}/json/list", timeout=1) as response:
                    targets = json.load(response)
            except (URLError, TimeoutError, ConnectionError):
                return None
            matches = [target for target in targets
                       if target["url"] == "http://tauri.localhost/" and target["title"] == "wheat-translator"]
            require(len(matches) <= 1, "发现多个应用调试目标")
            if matches:
                url = matches[0]["webSocketDebuggerUrl"]
                require(url.startswith(f"ws://{local}/devtools/page/"), "调试目标地址异常")
                return url
            return None

        endpoint = until(debugger_url, "找不到测试副本的 WebView2", seconds=25)
        self.ws = websocket.create_connection(endpoint, suppress_origin=True, timeout=12)
        self.sequence = 0
        self.pauses = deque()

    def call(self, method, **params):
        self.sequence += 1
        self.ws.send(json.dumps({"id": self.sequence, "method": method, "params": params}))
        while True:
            reply = json.loads(self.ws.recv())
            if reply.get("id") == self.sequence:
                if "error" in reply:
                    raise RuntimeError(f"{method}: {reply['error']}")
                return reply["result"]
            if reply.get("method") == "Debugger.paused":
                self.pauses.append(reply["params"])

    def evaluate(self, expression, by_value=True):
        reply = self.call("Runtime.evaluate", expression=expression, returnByValue=by_value)
        if "exceptionDetails" in reply:
            raise RuntimeError(reply["exceptionDetails"])
        result = reply["result"]
        return result.get("value") if by_value else result

    def expect_text(self, text):
        def matching_line():
            body = self.evaluate("document.body?.innerText || ''")
            return next((line for line in body.splitlines() if text in line), None)

        return until(matching_line, f"界面未显示 {text}")

    def select_format(self, value):
        # Chromium's native <select> popup needs foreground focus on some WebView2 versions.
        actual = self.evaluate(f"""(() => {{
          const select = [...document.querySelectorAll('dialog[open] select')]
            .find(e => [...e.options].some(option => option.value === 'pdf'));
          if (!select) throw Error('export format select missing');
          select.value = {json.dumps(value)};
          select.dispatchEvent(new Event('change', {{bubbles: true}}));
          return select.value;
        }})()""")
        require(actual == value, f"导出格式选择失败: {actual}")

    def break_text_write(self):
        self.call("Debugger.enable")
        obj = self.evaluate("window.__TAURI_INTERNALS__.invoke", by_value=False)
        return self.call(
            "Debugger.setBreakpointOnFunctionCall", objectId=obj["objectId"],
            condition="arguments[0] === 'write_exported_text_file'",
        )["breakpointId"]

    def wait_for_break(self, breakpoint):
        while True:
            if self.pauses:
                event = self.pauses.popleft()
            else:
                message = json.loads(self.ws.recv())
                if message.get("method") != "Debugger.paused":
                    continue
                event = message["params"]
            require(breakpoint in event.get("hitBreakpoints", []), "WebView2 在意外的断点处暂停")
            return

    def continue_text_write(self, breakpoint):
        self.call("Debugger.removeBreakpoint", breakpointId=breakpoint)
        self.call("Debugger.resume")
        self.call("Debugger.disable")


def run_case(ui, web, run, export, action):
    path = run / "exports" / f"{action}-{export.name}"
    initial = digest(path) if path.exists() else None
    overwrite = (action == "saved" and export.name == "book.zip"
                 or action == "changed" and export.mutation in {"rewrite", "replace"})
    require(bool(initial) == overwrite, f"测试目标初始存在状态错误: {path.name}")

    breakpoint = None
    if action == "changed" and not export.raw_button:
        breakpoint = web.break_text_write()
    dialog = ui.save_dialog(export.button, export.title, path, cancel=action == "cancel", overwrite=overwrite)
    evidence = {"format": export.name, "action": action, "dialog": dialog}
    if action == "cancel":
        require(not path.exists(), f"取消导出仍生成了 {path.name}")
    elif action == "changed":
        if breakpoint:
            web.wait_for_break(breakpoint)
        else:
            web.expect_text(export.raw_button)
        # This worker is external to the app. Its change occurs after the real Rust path grant.
        mutation = change_target(path, export.mutation)
        if breakpoint:
            web.continue_text_write(breakpoint)
        else:
            ui.invoke(export.raw_button)
        error = web.expect_text("导出目标在选择后发生变化，已拒绝覆盖")
        require(digest(path) == mutation["sha256"], f"外部变更后的内容被覆盖: {path.name}")
        evidence.update(mutation=mutation, sha256=mutation["sha256"], observed_error=error)
    else:
        if export.raw_button:
            web.expect_text(export.raw_button)
            ui.invoke(export.raw_button)
        sha = until(lambda: new_digest(path, initial), f"没有保存有效成品 {path.name}", seconds=25)
        evidence.update(sha256=sha, bytes=path.stat().st_size,
                        content=validate_output(path, run / "sources"))
    with (run / "cases.jsonl").open("a", encoding="utf-8") as log:
        log.write(json.dumps(evidence, ensure_ascii=False) + "\n")
    print(f"通过 {export.name} {action}", flush=True)
    return evidence


def new_digest(path, initial):
    if path.is_file() and path.stat().st_size:
        value = digest(path)
        if value != initial:
            return value
    return None


def run_exports(ui, web, run):
    web.expect_text(BOOK)
    covers = [item for item in ui.search(BOOK, ui.main, "Image") if item["name"] == BOOK]
    require(len(covers) == 1, "测试书封面缺失或不唯一")
    ancestor = covers[0]["invokableAncestor"]
    ui.invoke_selector(ancestor["selector"], ui.main, ancestor["type"])

    cases = []
    for export in EXPORTS:
        if export.name.startswith("book."):
            ui.invoke("整书导出")
            stem = Path(export.name).suffix[1:]
            web.select_format(stem)
            combo = until(lambda: ui.control("导出文件格式", ui.main, "ComboBox"), "找不到整卷导出格式")
            require(stem.upper() in combo["value"], f"应用未接受导出格式: {combo}")
        elif export.name == "page.png":
            ui.invoke("整书工作台")
        elif export.name == "proof.json":
            ui.invoke("文本")
        for action in ACTIONS:
            cases.append(run_case(ui, web, run, export, action))
    return cases


def run_worker(run, tool, schema, desktop):
    require(desktop.startswith("WheatQa") and current_desktop() == desktop, "测试未在独立桌面启动")
    app_dir = run / "app"
    db_path, source_hashes = seed(run, app_dir, schema)
    profile = run / "webview"
    env = {
        **os.environ,
        "WEBVIEW2_USER_DATA_FOLDER": str(profile),
        "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS": "--remote-debugging-port=0 --remote-debugging-address=127.0.0.1",
    }
    env.pop("WEBVIEW2_PIPE_FOR_SCRIPT_DEBUGGER", None)
    app = subprocess.Popen([str(app_dir / "wheat-translator.exe")], cwd=app_dir, env=env,
                           stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                           creationflags=CREATE_NO_WINDOW)
    print(f"独立桌面 {desktop}，测试进程 {app.pid}", flush=True)
    try:
        ui = WinApp(tool, app.pid)
        web = WebView(profile, app)
        try:
            cases = run_exports(ui, web, run)
        finally:
            web.ws.close()
    finally:
        if app.poll() is None:
            app.terminate()
        app.wait(timeout=10)
    validate_run(run, db_path, source_hashes, cases)
    report = json.loads((run / "package.json").read_text(encoding="utf-8"))
    write_json(run / "acceptance.json", {
        **report, "desktop": desktop, "app_pid": app.pid, "webview_debug_port": web.port,
        "winapp_cli": str(tool), "cases": cases,
        "source_sha256": {str(path): value for path, value in source_hashes.items()},
        "sqlite_integrity": "ok", "sqlite_foreign_keys": "ok",
    })


if __name__ == "__main__":
    run, tool, schema = map(Path, sys.argv[1:4])
    with (run / "worker.log").open("w", encoding="utf-8") as log, redirect_stdout(log), redirect_stderr(log):
        try:
            run_worker(run, tool, schema, sys.argv[4])
        except Exception:
            traceback.print_exc()
            sys.exit(1)
