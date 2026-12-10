# New Manga v2 — 开发期模型对拍套件 (`tools/model-bench/`)

> 本目录仅供开发期量化对拍与精度调优使用，**绝不打包进正式发行版**。

## 1. 黄金测试集组织（建议 15–20 页）
样本原图放在 `tools/model-bench/golden_raw/`（文件名前缀 `kr_` 表示韩漫），按 4 类典型场景准备：
1. **黑白日漫密集网点**：高对比网点纸与边缘锯齿敏感场景；
2. **竖排小字振假名**：ruby 注音与紧邻气泡框边界；
3. **韩漫彩字条漫（`h/w > 4`）**：验证 1152px 自动切片 + 128px 重叠 NMS 与彩字/描边色采样；
4. **跨人物无气泡拟声词**：验证 `in_bubble = false` 与 `is_sfx = true` 分流及默认动态 LaMa 不误遮背景。

每页的参考结果由 `gen_pytorch_ref.py` 生成在 `tools/model-bench/golden/<页名>/`（`ref_regions.json`、`ref_clean.png`、`timing.json`；整页作为一张输入的页另有预处理张量：主力检测器是 `preprocess_detector.npy`，备选 RT-DETR 是 `preprocess_rtdetr.npy`），Rust 侧输出由 `model_bench_export` 生成在 `tools/model-bench/rust_out/<页名>/`（`regions.json`、`mask.png`、`clean.png`、`timing.json`，预处理张量同名）。这几类目录都不入库。

## 2. 强制验收阈值（对比 PyTorch 原版参考输出）
- **检测（`ort`）**：单页框数一致率 ≥ 98%，匹配框平均 IoU ≥ 0.95；
- **日/韩 OCR（`ort`）**：全测试集字符加权 CER 差值 `dataset_cer_diff`（`total_edits / total_ref_chars`）≤ 0.5%（单页同步记录字符加权 `cer_diff` 与框均值 `cer_box_mean`），并报告逐字一致率 `exact_match_ratio`（整框文本与参考一字不差的框数占比：`total_ocr_exact / total_ocr_boxes`，单页为 `ocr_exact / ocr_boxes`，分母是全部有参考文本的框，含没匹配上预测框的）；
- **检测预处理逐像素比对**：`model_bench_export.rs` 与 `gen_pytorch_ref.py` 各自把整页送进检测模型的输入张量写成用例目录下的 `.npy`，Rust 侧用的是推理时同一个张量构建函数（`detector_rfdetr::build_input_tensor`、`detector_rtdetr::build_input_tensor`）。主力 `rfdetr_seg` 是 `preprocess_detector.npy`（形状 `(1, 3, 1152, 1152)`，已缩放并按 ImageNet 归一化），备选 `rtdetr_v2` 是 `preprocess_rtdetr.npy`（`(1, 3, 640, 640)`，只缩放不归一化）。`bench.py` 逐元素比较 `preprocess_max_abs_diff`，并计入每页的通过判定（`preprocess_ok`）：门槛见报告里的 `preprocess_max_abs_diff_limits`——备选检测器 `1e-4`（2026-12-09 在 13 张黄金页上实测最大 `4.8e-5`），主力 `1e-2`（还没有实测值，只拦得住归一化参数、抗锯齿开关这类实质性偏差，实测后再收紧）。长图（`h/w > 4`）会被切片，两侧切片边界不保证逐像素对应，不导出，也不受此项约束；只有一侧导出时无从比对，该页不通过并在 `preprocess_notes` 里写明。升级后需重新生成两侧结果才会有该字段；
- **动态 LaMa 擦除（`candle`）**：在掩膜外扩 8px 区域内计算 `psnr_mask >= 35 dB`、`ssim_mask >= 0.97`，且严格要求掩膜外未修改像素 `outside_changed_px == 0`（整图 `psnr`/`ssim` 仅作辅助展示，避免被未修改背景稀释），并输出并排对比图 `edge_compare_*.png`：按该页全部掩膜的外接框（四周留 16px）裁剪，整数倍放大（最大 4x；裁剪区域任一边超过 2048px 时等比缩小到上限），多气泡页的每一处擦除都落在图内。
- **门禁 Fail-Closed（不得静默跳过）**：
  - 检测参考必须由独立的 PyTorch 实现生成，参考数据的 `timing.json` 须标记 `detector_reference_backend = "pytorch"`。用 ONNX Runtime 跑同一份 ONNX 的交叉自比对（`onnx_cpu_cross_check`）缺省判为不通过，仅本地调试可加 `--allow-cross-check-ref` 放行（报告记录该开关，不能作为验收依据）；生成参考数据时以 `gen_pytorch_ref.py --rfdetr-pt-loader module:fn` 提供独立检测实现。
  - 擦除门禁要求 Rust 侧输出有效的 `mask.png`：掩膜缺失、为空，或掩膜 / `clean.png` 与参考尺寸不一致的用例直接判失败并在 `inpaint_note` 写明原因，不再缩放后比较，也不以整图指标代替掩膜区指标。

## 3. 运行方式
1. 使用开发期 Rust 对拍工具导出推理结果（`regions.json`、`clean.png`、`timing.json`）：
```powershell
cargo run --manifest-path src-tauri/Cargo.toml --features cuda --example model_bench_export -- tools/model-bench/golden_raw tools/model-bench/rust_out ja
```
2. 用同一批输入生成独立 PyTorch 参考结果。仓内已提供标准加载器入口 `rfdetr_pt_loader:load`（通过 `NM_RFDETR_PT_WEIGHTS` 指定本地 PyTorch RF-DETR `.safetensors` 权重，或改用 `--detector rtdetr-v2`）。备选检测器 RT-DETR-v2 目前是**实验性**的：最近一次对拍（2026-12-09，报告 `tools/model-bench/output_rtdetr/bench_report.json`）为 `all_passed: false`，16 页中 5 页未通过（框数差 1 的 3 页、匹配框平均 IoU 低于 0.95 的 2 页），全测试集 `dataset_cer_diff` 为 3.6%；擦除 16 页、预处理 13 页全部达标。差距不在 Rust 实现：把同一份输入分别交给 HF 仓库的 `detector.onnx`（onnxruntime）与 `model.safetensors`（PyTorch），Rust 侧结果与前者一致（置信度差不超过 `4e-5`），而导出件与 PyTorch 权重的输出本身就有平均 0.3–1px 的位置差和最高 0.37 的置信度差，阈值 0.35 附近的框因此只在其中一侧出现（如 `kr_strip_01` 的 0.367 框、`manga_bw_01` 的 0.380 框只有 PyTorch 一侧检出，`manga_bw_04` 的 0.393 框只有导出件一侧检出）；OCR 的差异是检测框差异的下游（改用 Rust 的框裁剪后交给 PyTorch OCR，与 Rust 文本的字符错误率为 0.15%）。要让这项对拍达标，需要一份与 PyTorch 权重输出一致的 ONNX 导出件（由模型作者重新导出，或自行导出后替换 `models/detector/rtdetr-v2/detector.onnx` 并更新 `model.json` 里的 SHA-256）；达标之前不建议作为默认检测器。对拍它时两侧都指定 `--detector rtdetr-v2`，评估的输出目录用 `output_rtdetr`：

```powershell
$env:NM_RFDETR_PT_WEIGHTS = "C:\path\to\rfdetr-seg-2xl.safetensors"
python tools/model-bench/gen_pytorch_ref.py --detector rfdetr-seg-2xl --rfdetr-pt-loader rfdetr_pt_loader:load
```

3. 执行量化对拍评估并生成擦除边缘对比图：
```powershell
python tools/model-bench/bench.py --rust-dir tools/model-bench/rust_out --ref-dir tools/model-bench/golden --out-dir tools/model-bench/output
```

升级后请重新生成两侧结果。正式验收会核对原图和掩膜 SHA-256、完整运行标记和各阶段耗时，拒绝仅检测后留下的旧底图。日文与韩文（文件名前缀 `kr_`）都需要非空参考字符。检测框按 IoU 从高到低一对一匹配，没匹配上的参考框按重合度 0 计入单页平均 `mean_iou`（框数不一致的页因此也会表现为重合度下降）。正式验收失败时退出码为 1。放宽参考、擦除或最低页数的调试运行仅报告 `checks_passed`，不会设置 `all_passed=true`。

```powershell
python -m unittest discover -s tools/model-bench -p "test_*.py"
```
