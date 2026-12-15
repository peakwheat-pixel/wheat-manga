# 安装检测、识别、擦除和超分插件

## 第一次装哪几个

到「设置 → 模型与流水线 → 打开目录」。打开的是 models 本身。每种任务建一个子文件夹，里面再建一层模型目录。不要再套一个 models。程序负责扫描，本节下载要自己在浏览器完成。

|任务和用途|打开 Files 列表取文件|缺少时|
|---|---|---|
|detector 找字框|[RF-DETR 2XL](https://huggingface.co/ShiniShiho/koharu-layout-rfdetr-seg-2xl-1152-onnx/tree/main) 的 onnx，约 148 MB|手动画框|
|ocr 把字变成文本|[Hayai 2.5](https://huggingface.co/bixii/hayai-ocr-v2.5-nova-onnx/tree/main) 的 vision、decoder、tokenizer，合计约 600 MB|展开原文手输|
|inpaint 补回字下面的背景|[LaMa Manga](https://huggingface.co/mayocream/lama-manga/tree/main) 的 safetensors，约 204 MB|无法使用强制 LaMa，已有底图仍可校对|
|upscale 放大图片，可选|按插件作者提供的兼容包安装到 upscale 下|按原尺寸导出|

## 照抄这三份清单

1. 在每个链接点文件旁的下载按钮。不要把网页另存为模型。打开资源管理器「查看 → 显示 → 文件扩展名」。下载结束后移到下面各自目录，去掉重复下载产生的 (1)。
2. 每个目录用记事本新建一个 `model.json`，粘贴该目录下的整段 JSON。另存为时选择「所有文件」、编码 UTF-8，确认没有 .txt 后缀。也可直接使用手册随附的 [检测清单](assets/detector.json)、[识别清单](assets/ocr.json)、[擦除清单](assets/inpaint.json)，分别重命名。
3. 文件名和 path 一字不差。清单里的 SHA-256 是本次核验版本的指纹。如果上游发布了新文件，先比对仓库文件详情和来源。不要删掉校验值来消除提示。

### 1．models/detector/rfdetr-seg-2xl/model.json

```json
{
  "id": "rfdetr-seg-2xl",
  "name": "Koharu RF-DETR 1152",
  "task": "detector",
  "backend": "ort",
  "arch": "rfdetr_seg",
  "files": [
    {
      "role": "weights",
      "path": "rfdetr-seg-2xlarge.onnx",
      "sha256": "7cc10d4316371946b8441da3512261a8e148b129abcdb0ea6235ed1d1d06d351"
    }
  ]
}
```

### 2．models/ocr/hayai-v2.5-onnx/model.json

```json
{
  "id": "hayai-v2.5-onnx",
  "name": "Hayai v2.5",
  "task": "ocr",
  "backend": "ort",
  "arch": "hayai_v2_5",
  "files": [
    {
      "role": "vision",
      "path": "hayai-ocr-vision.onnx",
      "sha256": "379ec20e7d5b134e6bd0e7c5cf0a4e705318129bfb710e25e69c6ca027b84021"
    },
    {
      "role": "decoder",
      "path": "hayai-ocr-decoder.onnx",
      "sha256": "23342ad16efee65486347b7ac15c98d5f78412eb4c4bee3236d03d8478cb0e20"
    },
    {
      "role": "tokenizer",
      "path": "hayai-ocr-tokenizer.json",
      "sha256": "f8a0a909c628a684fe463094614e236a8b1d3609e7770f77e7beafaf1056bf13"
    }
  ]
}
```

### 3．models/inpaint/lama-manga/model.json

```json
{
  "id": "lama-manga",
  "name": "LaMa Manga",
  "task": "inpaint",
  "backend": "candle",
  "arch": "lama_fourier",
  "files": [
    {
      "role": "weights",
      "path": "lama-manga.safetensors",
      "sha256": "a790515e9da839b8d89af7d565ceb110d908b7d6fbdb991f2acb2ec7d9b08bdb"
    }
  ]
}
```

## 每个字段有什么用

|字段|填写规则|
|---|---|
|id / name|同一任务下唯一标识和可读名称。标识用 1 至 64 位英文字母、数字、点、横杠或下划线|
|task / backend / arch|任务与上级目录一致。ort 负责这里的 ONNX，candle 负责 LaMa。架构决定实际加载器，改名不能转换模型|
|files|一个真实文件一项。role 表示权重、视觉编码、文字解码或词表，path 用目录内相对文件名，sha256 对应文件内容|
|languages / input / defaults|可选的语言、输入说明和模型参数。初次安装沿用清单，切勿把别的架构参数照搬进来|

## 扫描和验收

![03 安装成功后逐行核对权重就绪和 SHA-256 已校验](assets/ready.png)

1. 回设置点「重新扫描」，等结果刷新。三个任务都要看到「权重就绪」和「SHA-256 已校验」。用对应任务的下拉框选择模型，也可以保留自动选择。展开「模型详情与插件授权」核对文件状态。
2. 打开测试页，左侧 P1 右键选「仅检测本页气泡」。出现编号框后到「气泡」点「单框识别 (OCR)」，核对原文。右键 P1 选「仅重新消字 (LaMa)」，等擦显示 done，关译文看背景。三步都通过才算跑通。
3. 更新时结束任务、点「释显存」并退出。把旧目录完整移到 models 外留存，再放新版、扫描、设默认、复测。同任务两个相同 id 会冲突。要移除时先切换默认再移出，不动书籍和 clean。

## 进阶选择

- [Hayai 2.7 Supernova](https://huggingface.co/JustANormalTinkerer/hayai-ocr-v2.7-supernova) 优先匹配 hayai_v2_7。需要匹配的 ONNX 导出包与清单，直接下载训练权重无法替代。缺少成套导出文件就用上面的 2.5。
- [RT-DETR v2](https://huggingface.co/ogkalu/comic-text-and-bubble-detector) 属实验备选，需显式选用匹配插件，检测阈值看其清单。日常先用 RF-DETR。
- 超分使用与程序兼容的 ONNX 权重及清单，task 为 upscale，backend 为 ort，权重 role 为 weights。倍率应匹配模型。当前无法推荐已实测的第三方成套超分包，不要把任意放大模型改扩展名后使用。
- HTTP 插件可用于擦除或超分。核实插件协议、端点、作者与授权，再在模型行填写可选 Bearer Token 并保存。清除会删除本机凭据。普通 LaMa 流程不依赖该服务。
- 翻译模型由[服务](05-service.md)提供。把 GGUF 放进这四个目录无法让它出现在翻译模型列表。

<!-- nav -->

[目录](README.md) · [上一节](03-quick.md) · [下一节](05-service.md)
