// 默认打包交付口径（AGENTS.md §6）：只产出 CUDA 免安装便携版文件夹，不生成安装包与压缩包。
// 默认输出到 release-dist/wheat-translator_x64_cuda_portable/（不带版本号，覆盖同一个使用中的便携目录）；
// 只有「全量打包」时才加 --versioned，按版本号输出到 release-dist/v<version>/wheat-translator_<version>_x64_cuda_portable/。
// 步骤：设置 NM_CUDA_BUNDLE=1 后执行 `tauri build --features cuda --no-bundle`，构建期由 stage_win_crt.mjs
// 把运行库暂存到 src-tauri/gen/win-crt/；再把 exe、运行库 DLL、LICENSE、便携标记与使用说明组装到目标目录。
// 用法：node tools/build_portable.mjs [--dry-run] [--skip-build] [--versioned]
//   --dry-run    只打印将要做的事与已具备的文件，不构建、不写任何文件
//   --skip-build 跳过构建只组装（要求 target/release/wheat-translator.exe 已经是 --features cuda 构建出来的）
//   --versioned  按版本号输出到 v<version>/ 子目录（「全量打包」口径），默认不带版本号
import fs from "node:fs";
import path from "node:path";
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";

const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const TAURI_DIR = path.join(REPO_ROOT, "src-tauri");
const RELEASE_DIR = path.join(TAURI_DIR, "target", "release");
const DIST_ROOT = path.join(TAURI_DIR, "target", "release-dist");
const STAGED_DIR = path.join(TAURI_DIR, "gen", "win-crt");
const EXE_NAME = "wheat-translator.exe";
const README_NAME = "使用说明-免安装便携版.txt";
// CUDA 便携版缺了任何一个都不算完整：MSVC CRT 四件套、ORT CUDA Provider 两个、CUDA 运行时与 cuDNN 主库
const REQUIRED_DLLS = [
  "msvcp140.dll", "msvcp140_1.dll", "vcruntime140.dll", "vcruntime140_1.dll",
  "onnxruntime_providers_cuda.dll", "onnxruntime_providers_shared.dll", "cudnn64_9.dll",
];
const REQUIRED_DLL_PATTERNS = [/^cudart64_\d+\.dll$/i, /^cublas64_\d+\.dll$/i, /^cublasLt64_\d+\.dll$/i];
// 便携目录里使用中才会出现的个人数据；组装时原样保留，只覆盖程序文件
const DATA_DIRS = ["data", "models", "fonts"];
// Windows 上 .cmd / .bat 只能经 shell 执行
const RUNNER = process.platform === "win32" ? "npx.cmd" : "npx";
const BUILD_ARGS = ["tauri", "build", "--features", "cuda", "--no-bundle"];

const args = new Set(process.argv.slice(2));
const dryRun = args.has("--dry-run");
const skipBuild = args.has("--skip-build");
// 「全量打包」口径才按版本号分子目录；默认输出到固定的 wheat-translator_x64_cuda_portable/，升级时就地覆盖程序文件
const versioned = args.has("--versioned");
const say = (msg) => console.log(`[build_portable] ${msg}`);

function fileSize(file) {
  try {
    return fs.statSync(file).size;
  } catch {
    return null;
  }
}

function describe(file) {
  const size = fileSize(file);
  return size === null ? `${file}（不存在）` : `${file}（${(size / 1048576).toFixed(2)} MiB）`;
}

function fail(msg) {
  console.error(`[build_portable] ${msg}`);
  process.exit(1);
}

// 默认目标：release-dist/wheat-translator_x64_cuda_portable/（不带版本号，同一目录多次覆盖，便于长期使用）
// --versioned 目标：release-dist/v<version>/wheat-translator_<version>_x64_cuda_portable/（保留每个版本各一份）
function readInfo() {
  const conf = JSON.parse(fs.readFileSync(path.join(TAURI_DIR, "tauri.conf.json"), "utf8"));
  const version = String(conf.version);
  const slug = String(conf.productName).trim().replace(/\s+/g, "-");
  const folder = versioned ? `${slug}_${version}_x64_cuda_portable` : `${slug}_x64_cuda_portable`;
  const parent = versioned ? path.join(DIST_ROOT, `v${version}`) : DIST_ROOT;
  return { version, distDir: path.join(parent, folder) };
}

function collectDlls() {
  if (!fs.existsSync(STAGED_DIR)) fail(`运行库暂存目录不存在：${STAGED_DIR}（正常构建会自动生成；--skip-build 时请先运行 npm run stage:win-cuda）`);
  const dlls = fs.readdirSync(STAGED_DIR).filter((name) => /\.dll$/i.test(name)).map((name) => path.join(STAGED_DIR, name)).sort((a, b) => a.localeCompare(b, "en"));
  const names = dlls.map((p) => path.basename(p));
  for (const name of REQUIRED_DLLS) {
    if (!names.includes(name)) fail(`暂存目录缺少 ${name}，不是完整的 CUDA 运行库；请确认构建时设置了 NM_CUDA_BUNDLE=1`);
  }
  for (const pattern of REQUIRED_DLL_PATTERNS) {
    if (!names.some((n) => pattern.test(n))) fail(`暂存目录缺少匹配 ${pattern} 的运行库；请确认 CUDA Toolkit 已安装`);
  }
  return dlls;
}

function findMsvcBinDir() {
  for (const year of ["2022", "18"]) {
    const msvcRoot = `C:\\Program Files (x86)\\Microsoft Visual Studio\\${year}\\BuildTools\\VC\\Tools\\MSVC`;
    if (!fs.existsSync(msvcRoot)) continue;
    const vers = fs.readdirSync(msvcRoot).sort().reverse();
    for (const v of vers) {
      const binDir = path.join(msvcRoot, v, "bin", "Hostx64", "x64");
      if (fs.existsSync(path.join(binDir, "cl.exe"))) return binDir;
    }
  }
  return null;
}

function resolveBuildEnv(baseEnv) {
  if (process.platform !== "win32") return baseEnv;
  const env = { ...baseEnv };
  const candidates = [
    ["Visual Studio 18 2026", "C:\\Program Files (x86)\\Microsoft Visual Studio\\18\\BuildTools\\Common7\\IDE\\CommonExtensions\\Microsoft\\CMake\\CMake\\bin\\cmake.exe"],
    ["Visual Studio 17 2022", "C:\\Program Files (x86)\\Microsoft Visual Studio\\2022\\BuildTools\\Common7\\IDE\\CommonExtensions\\Microsoft\\CMake\\CMake\\bin\\cmake.exe"],
  ];
  for (const [gen, cmakePath] of candidates) {
    if (fs.existsSync(cmakePath)) {
      if (!env.CMAKE) env.CMAKE = cmakePath;
      if (!env.CMAKE_GENERATOR) env.CMAKE_GENERATOR = gen;
      break;
    }
  }
  const msvcBin = findMsvcBinDir();
  if (msvcBin) {
    const pathKey = Object.keys(env).find((k) => k.toLowerCase() === "path") ?? "PATH";
    if (!String(env[pathKey] ?? "").toLowerCase().includes(msvcBin.toLowerCase())) {
      env[pathKey] = `${msvcBin};${env[pathKey] ?? ""}`;
    }
    if (!env.NVCC_CCBIN) env.NVCC_CCBIN = path.join(msvcBin, "cl.exe");
  }
  return env;
}

function build() {
  // `shell: true` 时把整条命令作为一个字符串交给 shell：同时再传参数数组的话，Node 只做拼接、不转义（DEP0190）。
  // 命令与参数都是上面写死的常量，不接受外部输入
  say(`执行 ${RUNNER} ${BUILD_ARGS.join(" ")}（NM_CUDA_BUNDLE=1）`);
  const env = resolveBuildEnv({ ...process.env, NM_CUDA_BUNDLE: "1" });
  const result = spawnSync(`${RUNNER} ${BUILD_ARGS.join(" ")}`, { cwd: REPO_ROOT, stdio: "inherit", shell: true, env });
  if (result.error) fail(`无法启动构建命令：${result.error.message}`);
  if (result.status !== 0) fail(`构建失败（退出码 ${result.status}）`);
}

function readme(version, dllCount) {
  return `wheat-translator (v${version}) - Windows x64 CUDA 免安装便携版使用说明
==============================================================

1. 快速启动
   - 左下「使用帮助」打开内置离线手册；按 F1 查看当前功能教程，Esc 返回。
   - 请把整个文件夹放在有写权限的磁盘目录（不要放在压缩包预览里直接运行，也不要放在只读位置）。
   - 直接双击 wheat-translator.exe 即可使用。
   - 本目录自带 portable.flag 标记文件，所有个人数据保存在程序同级的 data\\ 目录（不写入系统 AppData）：
     - data\\library.sqlite      主数据库（导入只建立只读引用，不会修改或删除磁盘上的原漫画文件）
     - data\\backups\\            整库备份
     - data\\cache\\clean\\        页面擦除底图缓存
     - data\\cache\\thumb\\        页面缩略图缓存
     - data\\export-staging\\     导出暂存（成品提交后才出现在目标位置）
     - data\\models\\             外置 AI 模型目录
     - data\\fonts\\              自定义 .ttf / .otf 漫画字体
     - data\\logs\\               运行日志
   - 想改用系统目录（%APPDATA%\\wheat-translator，升级兼容旧版 %APPDATA%\\NewMangaV2）时，先退出程序，再把本目录的 portable.flag 移走。

2. 运行环境要求
   - Windows 10 / 11 x64，以及 Microsoft Edge WebView2 Runtime（Windows 11 自带）。
   - NVIDIA 显卡驱动需支持 CUDA 13。
   - 本包自带 ${dllCount} 个运行库 DLL（MSVC CRT、ONNX Runtime CUDA Provider、CUDA 13、cuDNN 9），目标电脑无需安装 CUDA Toolkit 或 cuDNN。

3. 外置模型（放入 data\\models\\，目录结构与 model.json 见仓库里的 MODEL_PLUGIN_SPEC.md）
   - data\\models\\detector\\rfdetr-seg-2xl\\   主力检测模型
   - data\\models\\ocr\\hayai-v2.7-onnx\\       主力 OCR 模型
   - data\\models\\inpaint\\lama-manga\\        主力擦除模型
   - 备选检测器 RT-DETR-v2 目前是实验性的，对拍尚未达标，不建议日常使用。

4. 翻译方式与隐私
   - 在工作台选择纯文字翻译、纯文字翻译＋校对、图文翻译或图文翻译＋校对。每个供应商独立记忆。
   - 旧版看图配置升级后首先使用文字方式。请到设置测试看图能力、确认图片授权，再选择图文方式。
   - 纯文字不发图。图文校对两轮都会发送预览图，长条分段和重试可能增加费用。
   - 校对未完成时保留初稿。可用工作台的翻译辅助预览校对、核对原文或补译。详见帮助第 7 章。

5. 升级与卸载
   - 升级：用新版本的 exe、DLL、LICENSE 与本说明覆盖本目录里的同名文件即可，data\\ 不受影响；跨大版本建议换一个新目录，再把 data\\ 整体移过去。
   - 卸载：退出程序后删除整个文件夹（data\\ 里是个人数据，删除前请自行备份）。

6. 开源协议
   - GNU General Public License v3.0 (GPL-3.0)，详见同目录 LICENSE。
   - 项目主页：https://github.com/peakwheat-pixel/wheat-manga
`;
}

function refreshWinShellIcon(exePath) {
  if (process.platform !== "win32") return;
  const escaped = exePath.replace(/'/g, "''");
  const dirEscaped = path.dirname(exePath).replace(/'/g, "''");
  const ps = `
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class WinShellNotify {
  [DllImport("shell32.dll", CharSet = CharSet.Unicode)]
  public static extern void SHChangeNotify(int wEventId, uint uFlags, string dwItem1, IntPtr dwItem2);
  [DllImport("shell32.dll")]
  public static extern void SHChangeNotify(int wEventId, uint uFlags, IntPtr dwItem1, IntPtr dwItem2);
}
'@
[WinShellNotify]::SHChangeNotify(0x00002000, 0x0005, '${escaped}', [IntPtr]::Zero)
[WinShellNotify]::SHChangeNotify(0x00001000, 0x0005, '${dirEscaped}', [IntPtr]::Zero)
[WinShellNotify]::SHChangeNotify(0x08000000, 0x0000, [IntPtr]::Zero, [IntPtr]::Zero)
`;
  spawnSync("powershell", ["-NoProfile", "-Command", ps], { stdio: "ignore", windowsHide: true });
  spawnSync("ie4uinit.exe", ["-show"], { stdio: "ignore", windowsHide: true });
}

function assemble({ version, distDir }, exe, dlls) {
  fs.mkdirSync(distDir, { recursive: true });
  // 不清空目标目录：它可能是正在使用中的便携目录，data\\、models\\、fonts\\ 里是用户数据
  const kept = DATA_DIRS.filter((name) => fs.existsSync(path.join(distDir, name)));
  if (kept.length > 0) say(`目标目录里已有 ${kept.join("、")}，组装只覆盖程序文件，这些目录原样保留`);
  const stale = fs.readdirSync(distDir).filter((name) => /\.dll$/i.test(name) && !dlls.some((p) => path.basename(p) === name));
  for (const [src, name] of [[exe, EXE_NAME], ...dlls.map((p) => [p, path.basename(p)]), [path.join(REPO_ROOT, "LICENSE"), "LICENSE"]]) {
    fs.copyFileSync(src, path.join(distDir, name));
  }
  fs.writeFileSync(path.join(distDir, "portable.flag"), "portable\n");
  fs.writeFileSync(path.join(distDir, README_NAME), readme(version, dlls.length), "utf8");
  refreshWinShellIcon(path.join(distDir, EXE_NAME));
  if (stale.length > 0) say(`目标目录里有 ${stale.length} 个本次构建不再携带的旧 DLL（${stale.join(", ")}），没有删除，确认不需要后可手动清理`);
}

function main() {
  const info = readInfo();
  const exe = path.join(RELEASE_DIR, EXE_NAME);
  const license = path.join(REPO_ROOT, "LICENSE");
  if (dryRun) say("dry-run：不构建、不写任何文件");
  say(`版本 ${info.version}${versioned ? "（全量口径：按版本号分目录）" : "（默认口径：固定目录，不带版本号）"}`);
  say(`目标目录 ${info.distDir}`);
  const exeNow = fileSize(exe);
  if (skipBuild || dryRun) {
    say(skipBuild ? "跳过构建（--skip-build）" : "实际运行时将执行构建");
    say(`exe：${describe(exe)}${exeNow === null ? "" : "，请确认它是 --features cuda 构建出来的"}`);
  }
  if (!skipBuild && !dryRun) build();
  if (dryRun && exeNow === null) {
    say("exe 尚未构建，无法预演组装；先运行一次不带 --dry-run 的打包");
    return;
  }
  const dlls = collectDlls();
  say(`运行库：${dlls.length} 个 DLL`);
  say(`LICENSE：${describe(license)}`);
  const exists = fs.existsSync(info.distDir);
  say(`目标目录${exists ? "已存在" : "尚不存在"}；已有数据目录：${DATA_DIRS.filter((name) => fs.existsSync(path.join(info.distDir, name))).join("、") || "无"}`);
  if (!fs.existsSync(exe)) fail(`找不到 ${exe}`);
  if (!fs.existsSync(license)) fail(`找不到 ${license}`);
  if (dryRun) {
    say("dry-run 结束：以上文件齐全，可以组装");
    return;
  }
  assemble(info, exe, dlls);
  say(`已生成便携版：${info.distDir}`);
  say(`内含 ${EXE_NAME}、portable.flag、${dlls.length} 个运行库 DLL、LICENSE、${README_NAME}`);
}

main();
