"""One-command N19/N21 verification of a packaged Windows CUDA build."""

import argparse
import hashlib
from importlib.metadata import PackageNotFoundError, version
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
from urllib.request import urlopen
import venv
from zipfile import ZipFile


HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
TARGET = ROOT / "src-tauri" / "target"
WORK = TARGET / "portable-export-qa"
DEFAULT_PACKAGE = TARGET / "release-dist" / "wheat-translator_x64_cuda_portable"
WINAPP_VERSION = "0.8.0"
WINAPP_URL = f"https://github.com/microsoft/winappCli/releases/download/v{WINAPP_VERSION}/winappcli-x64.zip"
WINAPP_ZIP_SHA256 = "67a8e1d39421a5ef5309c7017327c6a70ea6215a0e56e47ec22a7e9ec3b914e6"
WINAPP_EXE_SHA256 = "2f39de49b8ae37017d1c7b168883834f7a7eb607facc8c1de62ab114454892e7"
REQUIREMENTS = {"Pillow": "13.0.0", "PyMuPDF": "1.28.2", "websocket-client": "1.9.0"}


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def get_winapp(override):
    if override:
        exe = override.resolve(strict=True)
        version_output = subprocess.check_output(
            [str(exe), "--version"], text=True, encoding="utf-8", timeout=10,
            env={**os.environ, "WINAPP_CLI_TELEMETRY_OPTOUT": "1"}, creationflags=subprocess.CREATE_NO_WINDOW,
        )
        if WINAPP_VERSION not in version_output.splitlines():
            raise RuntimeError(f"需要 WinApp CLI {WINAPP_VERSION}，请检查 --winapp 路径")
        return exe

    cache = WORK / f"winapp-{WINAPP_VERSION}"
    exe = cache / "winapp.exe"
    if not cache.exists():
        print(f"下载并校验 WinApp CLI {WINAPP_VERSION}", flush=True)
        with tempfile.TemporaryDirectory(dir=WORK, prefix="winapp-download-") as temporary:
            staging = Path(temporary)
            archive = staging / "winapp.zip"
            with urlopen(WINAPP_URL, timeout=45) as source, archive.open("wb") as target:
                shutil.copyfileobj(source, target, length=1024 * 1024)
            if digest(archive) != WINAPP_ZIP_SHA256:
                raise RuntimeError("WinApp CLI 下载包的 SHA-256 不一致")
            with ZipFile(archive) as release:
                release.extractall(staging / "files")
            try:
                (staging / "files").rename(cache)
            except FileExistsError:
                pass  # Another run finished provisioning the same pinned release.
    if not exe.is_file() or digest(exe) != WINAPP_EXE_SHA256:
        raise RuntimeError(f"WinApp CLI 缓存校验失败，请检查 {cache}")
    return exe


def worker_python(temporary):
    try:
        installed = {name: version(name) for name in REQUIREMENTS}
    except PackageNotFoundError:
        installed = {}
    if installed == REQUIREMENTS:
        return Path(sys.executable)
    print("在临时 Python 环境安装验收依赖", flush=True)
    venv_dir = temporary / "venv"
    venv.EnvBuilder(with_pip=True).create(venv_dir)
    exe = venv_dir / "Scripts" / "python.exe"
    packages = [f"{name}=={pin}" for name, pin in REQUIREMENTS.items()]
    result = subprocess.run(
        [str(exe), "-m", "pip", "--isolated", "--disable-pip-version-check", "install", "--no-input",
         "--index-url", "https://pypi.org/simple", "--only-binary=:all:", *packages],
        capture_output=True, encoding="utf-8", errors="replace", timeout=180,
        creationflags=subprocess.CREATE_NO_WINDOW,
    )
    if result.returncode:
        raise RuntimeError(f"安装验收依赖失败\n{result.stdout}{result.stderr}")
    return exe


def package_files(package):
    exe = package / "wheat-translator.exe"
    marker = package / "portable.flag"
    dlls = sorted(path for path in package.glob("*.dll") if path.is_file())
    names = {path.name.lower() for path in dlls}
    cuda = {"onnxruntime_providers_cuda.dll", "onnxruntime_providers_shared.dll", "cudnn64_9.dll"}
    if not exe.is_file() or not marker.is_file() or not cuda <= names or not any(
        name.startswith("cudart64_") for name in names
    ):
        raise RuntimeError(f"目录缺少 CUDA 便携版的 exe、标记或 CUDA 运行库: {package}")
    return exe, marker, *dlls


def execute(package, override):
    from desktop import run_isolated

    release_files = package_files(package)
    WORK.mkdir(parents=True, exist_ok=True)
    winapp = get_winapp(override)
    run = Path(tempfile.mkdtemp(dir=WORK, prefix="run-"))
    app_dir = run / "app"
    app_dir.mkdir()
    print(f"验收目录 {run}", flush=True)
    try:
        expected_hash = digest(release_files[0])
        for path in release_files:
            shutil.copyfile(path, app_dir / path.name)
        if digest(app_dir / release_files[0].name) != expected_hash:
            raise RuntimeError("测试副本 exe 与发布包不一致")
        metadata = {"package": str(package), "exe_sha256": expected_hash,
                    "dll_count": len(release_files) - 2, "winapp_version": WINAPP_VERSION}
        (run / "package.json").write_text(json.dumps(metadata, ensure_ascii=False, indent=2), encoding="utf-8")

        schema = ROOT / "src-tauri" / "src" / "db" / "schema.rs"
        with tempfile.TemporaryDirectory(dir=run, prefix="python-") as temporary:
            python = worker_python(Path(temporary))
            try:
                code = run_isolated([python, "-B", HERE / "worker.py", run, winapp, schema], run)
            finally:
                log = run / "worker.log"
                if log.is_file():
                    print(log.read_text(encoding="utf-8", errors="replace"), end="")
        if code or not (run / "acceptance.json").is_file():
            raise RuntimeError(f"后台验收失败（退出码 {code}），详见 {run / 'worker.log'}")
        if digest(release_files[0]) != expected_hash:
            raise RuntimeError("验收期间发布包 exe 已变化，请对新包重新验收")
        print(f"15 项通过。验收报告 {run / 'acceptance.json'}", flush=True)
    finally:
        # Delete only this run's copies of the exact top-level program files. Preserve fixtures and evidence.
        for path in release_files:
            (app_dir / path.name).unlink(missing_ok=True)


def main():
    for stream in (sys.stdout, sys.stderr):
        stream.reconfigure(encoding="utf-8", errors="replace")
    parser = argparse.ArgumentParser(description="后台验收 CUDA 便携版的 N19、N21 导出流程")
    parser.add_argument("--package", type=Path, default=DEFAULT_PACKAGE, help="CUDA 便携版目录")
    parser.add_argument("--winapp", type=Path, help=f"可选的本地 WinApp CLI {WINAPP_VERSION} 程序")
    options = parser.parse_args()
    if sys.platform != "win32" or sys.version_info < (3, 11):
        parser.error("需要 Windows x64 和 Python 3.11 或更新版本")
    try:
        execute(options.package.resolve(), options.winapp)
    except (OSError, RuntimeError, subprocess.SubprocessError, TimeoutError) as error:
        print(f"验收失败 {error}", file=sys.stderr)
        return 1
    except KeyboardInterrupt:
        print("后台验收已中止", file=sys.stderr)
        return 130
    return 0


if __name__ == "__main__":
    sys.exit(main())
