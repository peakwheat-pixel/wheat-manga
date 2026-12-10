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
- **检测预处理逐像素比对**：`model_bench_export.rs` 与 `gen_pytorch_ref.py` 各自把整页送进检测模型的输入张量写成用例目录下的 `.npy`，Rust 侧用的是推理时同一个张量构建函数（`detector_rfdetr::build_input_tensor`、`detector_rtdetr::build_input_tensor`）。主力 `rfdetr_seg` 是 `preprocess_detector.npy`（形状 `(1, 3, 1152, 1152)`，已缩放并按 ImageNet 归一化），备选 `rtdetr_v2` 是 `preprocess_rtdetr.npy`（`(1, 3, 640, 640)`，只缩放不归一化）。`bench.py` 逐元素比较 `preprocess_max_abs_diff`，并计入每页的通过判定（`preprocess_ok`）：门槛见报告里的 `preprocess_max_abs_diff_limits`——备选检测器 `1e-4`（2026-12-09 实测 13 页最大 `4.8e-5`），主力 `2e-3`（2026-12-10 用独立 PyTorch 参考实测 13 页最大 `3.38e-4`，留约 6 倍余量；此前是 1e-2，比实测宽 30 倍）。长图（`h/w > 4`）会被切片，两侧切片边界不保证逐像素对应，不导出，也不受此项约束；只有一侧导出时无从比对，该页不通过并在 `preprocess_notes` 里写明。升级后需重新生成两侧结果才会有该字段；
   **2026-12-10（V56）主力检测器的实测**：装上独立 PyTorch 参考（`rfdetr==1.7.0` + 仓库 `model.safetensors`，`NM_RFDETR_PT_WEIGHTS` 指向本地权重）跑完 16 页后，`preprocess_max_abs_diff` 实测最大 `3.38e-4`（13 页分布在 3.0e-4–3.4e-4），门槛据此从 `1e-2` 收紧到 `2e-3`。**注意主力检测器的 `mean_iou` 只有 0.38–0.61，但这不是检测质量问题**：16/16 页的框数与逐框置信度都与参考侧完全一致，差异来自 `detector_bbox::expand_region_bbox` —— 生产代码会把文本框按 10%/8% 向外扩（给译文留排版空间），参考侧没有这一步，所以框普遍大 19% 左右。要比对位置必须让参考侧复现同样的扩框逻辑，而那等于把同一套算法在两侧各写一遍，失去交叉验证的意义；因此主力对拍的通过判定目前只用来锁「预处理对齐」与「框数/置信度一致」，不追 IoU。

- **动态 LaMa 擦除（`candle`）**：在掩膜外扩 8px 区域内计算 `psnr_mask >= 35 dB`、`ssim_mask >= 0.97`，且严格要求掩膜外未修改像素 `outside_changed_px == 0`（整图 `psnr`/`ssim` 仅作辅助展示，避免被未修改背景稀释），并输出并排对比图 `edge_compare_*.png`：按该页全部掩膜的外接框（四周留 16px）裁剪，整数倍放大（最大 4x；裁剪区域任一边超过 2048px 时等比缩小到上限），多气泡页的每一处擦除都落在图内。
- **门禁 Fail-Closed（不得静默跳过）**：
  - 检测参考必须由独立的 PyTorch 实现生成，参考数据的 `timing.json` 须标记 `detector_reference_backend = "pytorch"`。用 ONNX Runtime 跑同一份 ONNX 的交叉自比对（`onnx_cpu_cross_check`）缺省判为不通过，仅本地调试可加 `--allow-cross-check-ref` 放行（报告记录该开关，不能作为验收依据）；生成参考数据时以 `gen_pytorch_ref.py --rfdetr-pt-loader module:fn` 提供独立检测实现。
  - 擦除门禁要求 Rust 侧输出有效的 `mask.png`：掩膜缺失、为空，或掩膜 / `clean.png` 与参考尺寸不一致的用例直接判失败并在 `inpaint_note` 写明原因，不再缩放后比较，也不以整图指标代替掩膜区指标。

## 3. 运行方式
1. 使用开发期 Rust 对拍工具导出推理结果（`regions.json`、`clean.png`、`timing.json`）：
```powershell
cargo run --manifest-path src-tauri/Cargo.toml --features cuda --example model_bench_export -- tools/model-bench/golden_raw tools/model-bench/rust_out ja
```
2. 用同一批输入生成独立 PyTorch 参考结果。仓内已提供标准加载器入口 `rfdetr_pt_loader:load`（通过 `NM_RFDETR_PT_WEIGHTS` 指定本地 PyTorch RF-DETR `.safetensors` 权重，或改用 `--detector rtdetr-v2`）。备选检测器 RT-DETR-v2 目前是**实验性**的。

   **2026-12-10 更新（V60）：已用 `export_rtdetr_onnx.py` 从 `model.safetensors` 重新导出，对拍从 9/16 提升到 15/16。** 旧发布件与 PyTorch 权重的输出本身不一致（平均 0.3–1px 位置差、最高 0.37 置信度差），换用重新导出的 ONNX 后：`dataset_cer_diff` 从 3.6% 降到 **0.34%**（门槛 0.5%），匹配框的 IoU 全部为 **1.0000**，16 页里 15 页通过、擦除与预处理全部达标。唯一未通过的 `kr_strip_02` 已查清不是实现差异：该页顶部有两处文字被模型同时判成 `text_free`（0.593）与 `text_bubble`（0.569）两个类别，参考侧 NMS 按类别隔离所以保留了两对完全重合（IoU=1.0）的框，Rust 侧在同一坐标上统一去重后只留一个——**Rust 的行为更合理**（同一条文字不该输出两次）。旧发布件下该页之所以「通过」，是因为当时这两对的类别恰好都能映射成一真一假、未被去重。

   重新导出的用法：

   ```powershell
   python tools/model-bench/export_rtdetr_onnx.py --out tools/model-bench/output_rtdetr_export/rtdetr-v2-reexport.onnx
   ```

   脚本会从本地 HF 缓存读 `model.safetensors`，导出成**单文件**（`external_data=False`，不产生 `.onnx.data` 旁文件）、输出顺序与上游发布件一致（`labels, boxes, scores`），并用方形输入复核 ONNX 与 PyTorch 的 labels/scores/boxes 是否逐项一致。换上后需同步 `model.json` 里的 SHA-256。

   注意两个容易踩的坑：(a) `orig_target_sizes` 的约定是 `(width, height)`，照抄官方 HF 后处理的 `(h, w)` 会把宽高对调、非方形页整体错位；(b) 复核必须用**方形**输入——模型官方预处理会缩放并 pad 成 `size×size`，Rust 侧也是直接拉伸成方形，喂非方形图会让两侧都给出训练时不会出现的结果。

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
