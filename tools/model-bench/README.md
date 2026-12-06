# New Manga v2 — 开发期模型对拍套件 (`tools/model-bench/`)

> 本目录仅供开发期量化对拍与精度调优使用，**绝不打包进正式发行版**。

## 1. 黄金测试集组织（建议 15–20 页）
在 `tools/model-bench/golden/` 下按 4 类典型场景准备样本页（每页附 `raw.png`、`ref_regions.json`、`ref_clean.png`）：
1. **黑白日漫密集网点**：高对比网点纸与边缘锯齿敏感场景；
2. **竖排小字振假名**：ruby 注音与紧邻气泡框边界；
3. **韩漫彩字条漫（`h/w > 4`）**：验证 1152px 自动切片 + 128px 重叠 NMS 与彩字/描边色采样；
4. **跨人物无气泡拟声词**：验证 `in_bubble = false` 与 `is_sfx = true` 分流及默认动态 LaMa 不误遮背景。

## 2. 强制验收阈值（对比 PyTorch 原版参考输出）
- **检测（`ort`）**：单页框数一致率 ≥ 98%，匹配框平均 IoU ≥ 0.95；
- **日/韩 OCR（`ort`）**：全测试集字符加权 CER 差值 `dataset_cer_diff`（`total_edits / total_ref_chars`）≤ 0.5%（单页同步记录字符加权 `cer_diff` 与框均值 `cer_box_mean`）；
- **动态 LaMa 擦除（`candle`）**：在掩膜外扩 8px 区域内计算 `psnr_mask >= 35 dB`、`ssim_mask >= 0.97`，且严格要求掩膜外未修改像素 `outside_changed_px == 0`（整图 `psnr`/`ssim` 仅作辅助展示，避免被未修改背景稀释），并输出掩膜边缘 4x 放大并排对比图 `edge_compare_*.png`。
- **门禁 Fail-Closed（不得静默跳过）**：
  - 检测参考必须由独立的 PyTorch 实现生成，参考数据的 `timing.json` 须标记 `detector_reference_backend = "pytorch"`。用 ONNX Runtime 跑同一份 ONNX 的交叉自比对（`onnx_cpu_cross_check`）缺省判为不通过，仅本地调试可加 `--allow-cross-check-ref` 放行（报告记录该开关，不能作为验收依据）；生成参考数据时以 `gen_pytorch_ref.py --rfdetr-pt-loader module:fn` 提供独立检测实现。
  - 擦除门禁要求 Rust 侧输出有效的 `mask.png`：掩膜缺失、为空，或掩膜 / `clean.png` 与参考尺寸不一致的用例直接判失败并在 `inpaint_note` 写明原因，不再缩放后比较，也不以整图指标代替掩膜区指标。

## 3. 运行方式
1. 使用开发期 Rust 对拍工具导出推理结果（`regions.json`、`clean.png`、`timing.json`）：
```powershell
cargo run --manifest-path src-tauri/Cargo.toml --features cuda --example model_bench_export -- tools/model-bench/golden_raw tools/model-bench/rust_out ja
```
2. 用同一批输入生成独立 PyTorch 参考结果。仓内已提供标准加载器入口 `rfdetr_pt_loader:load`（通过 `NM_RFDETR_PT_WEIGHTS` 指定本地 PyTorch RF-DETR `.safetensors` 权重，或改用 `--detector rtdetr-v2`）：

```powershell
$env:NM_RFDETR_PT_WEIGHTS = "C:\path\to\rfdetr-seg-2xl.safetensors"
python tools/model-bench/gen_pytorch_ref.py --detector rfdetr-seg-2xl --rfdetr-pt-loader rfdetr_pt_loader:load
```

3. 执行量化对拍评估与 4x 边缘放大对比图生成：
```powershell
python tools/model-bench/bench.py --rust-dir tools/model-bench/rust_out --ref-dir tools/model-bench/golden --out-dir tools/model-bench/output
```

升级后请重新生成两侧结果。正式验收会核对原图和掩膜 SHA-256、完整运行标记和各阶段耗时，拒绝仅检测后留下的旧底图。日文与韩文（文件名前缀 `kr_`）都需要非空参考字符。检测框按 IoU 从高到低一对一匹配。正式验收失败时退出码为 1。放宽参考、擦除或最低页数的调试运行仅报告 `checks_passed`，不会设置 `all_passed=true`。

```powershell
python -m unittest discover -s tools/model-bench -p "test_*.py"
```
