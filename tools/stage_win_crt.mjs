import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const DEST_DIR = path.join(REPO_ROOT, "src-tauri", "gen", "win-crt");
const RELEASE_DIR = path.join(REPO_ROOT, "src-tauri", "target", "release");
const REQUIRED_DLLS = ["msvcp140.dll", "msvcp140_1.dll", "vcruntime140.dll", "vcruntime140_1.dll"];
const OPTIONAL_DLLS = [
  "msvcp140_2.dll", "msvcp140_atomic_wait.dll", "msvcp140_codecvt_ids.dll",
  "vcruntime140_threads.dll", "concrt140.dll",
];
const CUDA_DLL_MINS = [
  ["onnxruntime_providers_shared.dll", 1024],
  ["onnxruntime_providers_cuda.dll", 10_000_000],
];
const CUDA_REQ_PATTERNS = [/^cudart64_\d+\.dll$/i, /^cublas64_\d+\.dll$/i, /^cublasLt64_\d+\.dll$/i, /^curand64_\d+\.dll$/i];
const CUDA_OPT_PATTERNS = [/^nvrtc64_\d+_\d+\.dll$/i, /^nvrtc-builtins64_\d+\.dll$/i, /^nvJitLink_\d+_\d+\.dll$/i];
const CUDNN_REQUIRED = ["cudnn64_9.dll", "cudnn_ops64_9.dll", "cudnn_cnn64_9.dll", "cudnn_graph64_9.dll"];
const STALE_DLL_PATTERN = /^(onnxruntime_providers_.*|DirectML|cudart64_\d+|cublas64_\d+|cublasLt64_\d+|curand64_\d+|nvrtc.*|nvJitLink_.*|cudnn.*)\.dll$/i;

function safeEntries(dir) {
  try {
    return fs.readdirSync(dir, { withFileTypes: true });
  } catch { return []; }
}

function safeDirs(dir) {
  return safeEntries(dir).filter((d) => d.isDirectory()).map((d) => d.name);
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

function copyRealDll(srcPath, minSize, copied) {
  const info = resolveRealDll(srcPath);
  if (!info || info.size < minSize) {
    console.error(`[stage_win_crt] 暂存校验失败（空文件或无效链接）：${srcPath}`);
    process.exit(1);
  }
  const name = path.basename(srcPath);
  const dst = path.join(DEST_DIR, name);
  fs.copyFileSync(info.real, dst);
  if (!fs.lstatSync(dst).isFile() || fs.statSync(dst).size < minSize) {
    console.error(`[stage_win_crt] 复制校验失败：${name}`);
    process.exit(1);
  }
  copied.push(`${name}(${(info.size / 1048576).toFixed(2)}MiB)`);
}

function cleanStaleReleaseDlls() {
  const removed = [];
  for (const ent of safeEntries(RELEASE_DIR)) {
    if (STALE_DLL_PATTERN.test(ent.name)) {
      try {
        fs.rmSync(path.join(RELEASE_DIR, ent.name), { force: true });
        removed.push(ent.name);
      } catch (e) {
        console.warn(`[stage_win_crt] 清理残留 DLL 失败 ${ent.name}: ${e.message}`);
      }
    }
  }
  if (removed.length > 0) {
    console.log(`[stage_win_crt] 已清理非 CUDA 构建目录残留 DLL：${removed.join(", ")}`);
  }
}

function stageOrtProviders(copied) {
  const ortCache = path.join(process.env.LOCALAPPDATA || "", "ort.pyke.io", "dfbin", "x86_64-pc-windows-msvc");
  const candidates = [
    process.env.ORT_CUDA_DLL_DIR?.trim(),
    RELEASE_DIR,
    ...safeDirs(ortCache).map((d) => path.join(ortCache, d)),
  ].filter(Boolean);
  for (const dir of candidates) {
    const resolved = CUDA_DLL_MINS.map(([name, min]) => {
      const info = resolveRealDll(path.join(dir, name));
      return info && info.size >= min ? { name, min } : null;
    });
    if (resolved.every(Boolean)) {
      for (const item of resolved) copyRealDll(path.join(dir, item.name), item.min, copied);
      console.log(`[stage_win_crt] ORT CUDA Provider 来源：${dir}`);
      return;
    }
  }
  console.error("[stage_win_crt] 未找到非空的 onnxruntime_providers_shared.dll / onnxruntime_providers_cuda.dll，请先运行 `cargo check --features cuda` 或设置 ORT_CUDA_DLL_DIR。");
  process.exit(1);
}

function stageCudaToolkitRuntime(copied) {
  const cudaRoot = "C:\\Program Files\\NVIDIA GPU Computing Toolkit\\CUDA";
  const v13Dirs = safeDirs(cudaRoot).filter((d) => /^v13(\.|$)/i.test(d)).sort(cmpVer).map((d) => path.join(cudaRoot, d, "bin", "x64"));
  const vAllDirs = safeDirs(cudaRoot).sort(cmpVer).flatMap((d) => [path.join(cudaRoot, d, "bin", "x64"), path.join(cudaRoot, d, "bin")]);
  const envCuda = process.env.CUDA_PATH?.trim();
  const candidates = [
    process.env.CUDA_BIN_DIR?.trim(),
    envCuda && path.join(envCuda, "bin", "x64"),
    envCuda && path.join(envCuda, "bin"),
    ...v13Dirs,
    ...vAllDirs,
  ].filter(Boolean);
  for (const dir of candidates) {
    const files = safeEntries(dir).filter((e) => !e.isDirectory()).map((e) => e.name);
    if (CUDA_REQ_PATTERNS.every((re) => files.some((f) => re.test(f)))) {
      const toCopy = files.filter((f) => CUDA_REQ_PATTERNS.some((r) => r.test(f)) || CUDA_OPT_PATTERNS.some((r) => r.test(f)));
      for (const name of toCopy) copyRealDll(path.join(dir, name), 1024, copied);
      console.log(`[stage_win_crt] CUDA 运行时来源：${dir}`);
      return;
    }
  }
  console.error("[stage_win_crt] 未找到完整的 CUDA Toolkit 运行时 DLL（需包含 cudart64/cublas64/cublasLt64/curand64），请安装 CUDA Toolkit 13.x 或设置 CUDA_BIN_DIR。");
  process.exit(1);
}

function stageCudnnRuntime(copied) {
  const cudnnBase = path.join(process.env.LOCALAPPDATA || "", "NVIDIA", "CUDNN");
  const localCudnn = safeDirs(cudnnBase).filter((d) => /^v9(\.|$)/i.test(d)).sort(cmpVer).map((d) => path.join(cudnnBase, d, "bin", "x64"));
  const envCudnn = process.env.CUDNN_PATH?.trim();
  const candidates = [
    process.env.CUDNN_BIN_DIR?.trim(),
    envCudnn && path.join(envCudnn, "bin", "x64"),
    envCudnn && path.join(envCudnn, "bin"),
    ...localCudnn,
  ].filter(Boolean);
  for (const dir of candidates) {
    const files = safeEntries(dir).filter((e) => !e.isDirectory()).map((e) => e.name);
    const lowerSet = new Set(files.map((f) => f.toLowerCase()));
    if (CUDNN_REQUIRED.every((req) => lowerSet.has(req))) {
      for (const name of files.filter((f) => /^cudnn.*\.dll$/i.test(f))) copyRealDll(path.join(dir, name), 1024, copied);
      console.log(`[stage_win_crt] cuDNN 9 运行时来源：${dir}`);
      return;
    }
  }
  console.error("[stage_win_crt] 未找到完整的 cuDNN 9 运行时 DLL（需包含 cudnn64_9/cudnn_ops64_9/cudnn_cnn64_9/cudnn_graph64_9），请安装 cuDNN 9 或设置 CUDNN_BIN_DIR。");
  process.exit(1);
}

function main() {
  if (process.platform !== "win32") {
    fs.mkdirSync(DEST_DIR, { recursive: true });
    console.log(`[stage_win_crt] 非 Windows 平台，已确保目录存在：${DEST_DIR}`);
    return;
  }
  const cudaBundle = process.env.NM_CUDA_BUNDLE === "1" || process.argv.includes("--cuda");
  if (!cudaBundle) cleanStaleReleaseDlls();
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
    if (fs.existsSync(src)) { fs.copyFileSync(src, path.join(DEST_DIR, dll)); copied.push(dll); }
  }
  for (const dll of REQUIRED_DLLS) {
    if (!fs.existsSync(path.join(DEST_DIR, dll))) {
      console.error(`[stage_win_crt] 暂存校验失败，缺少核心运行库：${dll}`);
      process.exit(1);
    }
  }
  console.log(`[stage_win_crt] CRT 来源：${sourceDir}`);
  if (cudaBundle) {
    stageOrtProviders(copied);
    stageCudaToolkitRuntime(copied);
    stageCudnnRuntime(copied);
  }
  console.log(`[stage_win_crt] 已暂存 ${copied.length} 个 DLL 至 ${DEST_DIR}：${copied.join(", ")}`);
}

main();
