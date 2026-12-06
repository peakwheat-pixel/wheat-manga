import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const DEST_DIR = path.join(REPO_ROOT, "src-tauri", "gen", "win-crt");
const REQUIRED_DLLS = ["msvcp140.dll", "msvcp140_1.dll", "vcruntime140.dll", "vcruntime140_1.dll"];
const OPTIONAL_DLLS = [
  "msvcp140_2.dll", "msvcp140_atomic_wait.dll", "msvcp140_codecvt_ids.dll",
  "vcruntime140_threads.dll", "concrt140.dll",
];
const CUDA_DLL_MINS = [
  ["onnxruntime_providers_shared.dll", 1024],
  ["onnxruntime_providers_cuda.dll", 10_000_000],
];

function safeDirs(dir) {
  try {
    return fs.readdirSync(dir, { withFileTypes: true }).filter((d) => d.isDirectory()).map((d) => d.name);
  } catch { return []; }
}

function cmpVer(a, b) {
  const pa = a.split(".").map((n) => Number.parseInt(n, 10) || 0);
  const pb = b.split(".").map((n) => Number.parseInt(n, 10) || 0);
  for (let i = 0; i < Math.max(pa.length, pb.length); i++) {
    const d = (pb[i] ?? 0) - (pa[i] ?? 0);
    if (d !== 0) return d;
  }
  return 0;
}

function findCrtDirs() {
  const roots = ["C:\\Program Files\\Microsoft Visual Studio", "C:\\Program Files (x86)\\Microsoft Visual Studio"];
  const found = [];
  for (const vsRoot of roots) {
    for (const yr of safeDirs(vsRoot)) {
      for (const ed of safeDirs(path.join(vsRoot, yr))) {
        const msvcRoot = path.join(vsRoot, yr, ed, "VC", "Redist", "MSVC");
        for (const ver of safeDirs(msvcRoot)) {
          const x64Dir = path.join(msvcRoot, ver, "x64");
          for (const crt of safeDirs(x64Dir)) {
            if (/^Microsoft\.VC14\d+\.CRT$/i.test(crt)) found.push({ ver, dir: path.join(x64Dir, crt) });
          }
        }
      }
    }
  }
  return found.sort((a, b) => cmpVer(a.ver, b.ver));
}

function resolveRealDll(filePath) {
  try {
    const real = fs.realpathSync(filePath);
    const st = fs.statSync(real);
    return st.isFile() ? { real, size: st.size } : null;
  } catch { return null; }
}

function stageCudaProviders(copied) {
  const ortCache = path.join(process.env.LOCALAPPDATA || "", "ort.pyke.io", "dfbin", "x86_64-pc-windows-msvc");
  const candidates = [
    process.env.ORT_CUDA_DLL_DIR?.trim(),
    path.join(REPO_ROOT, "src-tauri", "target", "release"),
    ...safeDirs(ortCache).map((d) => path.join(ortCache, d)),
  ].filter(Boolean);
  for (const dir of candidates) {
    const resolved = CUDA_DLL_MINS.map(([name, min]) => {
      const info = resolveRealDll(path.join(dir, name));
      return info && info.size >= min ? { name, min, ...info } : null;
    });
    if (resolved.every(Boolean)) {
      for (const item of resolved) {
        const dst = path.join(DEST_DIR, item.name);
        fs.copyFileSync(item.real, dst);
        if (!fs.lstatSync(dst).isFile() || fs.statSync(dst).size < item.min) {
          console.error(`[stage_win_crt] CUDA Provider 暂存校验失败：${item.name}`);
          process.exit(1);
        }
        copied.push(`${item.name}(${(item.size / 1048576).toFixed(2)}MiB)`);
      }
      console.log(`[stage_win_crt] CUDA Provider 来源：${dir}`);
      return;
    }
  }
  console.error("[stage_win_crt] 未找到非空的 onnxruntime_providers_shared.dll / onnxruntime_providers_cuda.dll，请先运行 `cargo check --features cuda` 或设置 ORT_CUDA_DLL_DIR。");
  process.exit(1);
}

function main() {
  if (process.platform !== "win32") {
    fs.mkdirSync(DEST_DIR, { recursive: true });
    console.log(`[stage_win_crt] 非 Windows 平台，已确保目录存在：${DEST_DIR}`);
    return;
  }
  const envDir = process.env.VC_REDIST_CRT_DIR?.trim();
  const candidates = envDir ? [{ ver: "env", dir: envDir }] : findCrtDirs();
  const sourceDir = candidates.find((c) => REQUIRED_DLLS.every((dll) => fs.existsSync(path.join(c.dir, dll))))?.dir;
  if (!sourceDir) {
    console.error("[stage_win_crt] 未找到包含完整 x64 MSVC CRT 运行库的目录（需包含 msvcp140.dll/msvcp140_1.dll/vcruntime140.dll/vcruntime140_1.dll）。请安装 Visual Studio Build Tools 的 MSVC 可再发行组件或设置 VC_REDIST_CRT_DIR。");
    process.exit(1);
  }
  fs.rmSync(DEST_DIR, { recursive: true, force: true });
  fs.mkdirSync(DEST_DIR, { recursive: true });
  const copied = [];
  for (const dll of [...REQUIRED_DLLS, ...OPTIONAL_DLLS]) {
    const src = path.join(sourceDir, dll);
    if (fs.existsSync(src)) {
      fs.copyFileSync(src, path.join(DEST_DIR, dll));
      copied.push(dll);
    }
  }
  for (const dll of REQUIRED_DLLS) {
    if (!fs.existsSync(path.join(DEST_DIR, dll))) {
      console.error(`[stage_win_crt] 暂存校验失败，缺少核心运行库：${dll}`);
      process.exit(1);
    }
  }
  console.log(`[stage_win_crt] 来源：${sourceDir}`);
  if (process.env.NM_CUDA_BUNDLE === "1" || process.argv.includes("--cuda")) {
    stageCudaProviders(copied);
  }
  console.log(`[stage_win_crt] 已暂存 ${copied.length} 个 DLL 至 ${DEST_DIR}：${copied.join(", ")}`);
}

main();
