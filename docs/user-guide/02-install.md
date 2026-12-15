# 安装、首次运行与升级

## 先看电脑

按 Win+R，输入 `winver` 查看系统版本。在「设置 → 系统 → 系统信息」确认 x64。在任务管理器的「性能」页逐个看 GPU，记下 NVIDIA 型号和**专用 GPU 内存**总量。共享内存来自系统内存，不能直接按显存计算。

面向 Windows 10/11 x64，界面依赖 [WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/)。项目没有给出可保证全部模型运行的最低 CPU、内存或显存。建议用有足够空闲空间的 SSD，先对最大的一页试跑。具体取舍见[性能](13-speed.md)。

|拿到的文件|怎么选|怎么装|
|---|---|---|
|CUDA portable 文件夹|NVIDIA 显卡，驱动支持 CUDA 13，想连数据一起移动|完整放到可写位置，如 D:\MangaApp，保留 portable.flag 和全部 DLL|
|CUDA setup.exe 或 MSI|想用系统安装和卸载|选一种执行，核对来源，按向导完成，开始菜单打开|
|CPU 包|阅读、人工校对、导出，或没有兼容显卡|按对应安装向导操作，先验证所需模型能运行|

从[项目发布页](https://github.com/peakwheat-pixel/wheat-manga/releases)选择相应版本的实际附件。便携目录可能由发布者单独提供。Source code 是源码。若附 SHA256SUMS.txt，在下载目录空白处右键打开终端，输入 `Get-FileHash '.\实际文件名.exe'`，将整串 Hash 与同名文件核对，不符就停止安装。项目 CUDA 包随附运行库，通常只需兼容的 [NVIDIA 驱动](https://www.nvidia.com/Download/index.aspx)。普通读者无需装 Rust、Node、VS 或 CUDA 开发工具。

## 第一次打开

1. 若收到压缩文件先完整解压。双击 `wheat-translator.exe`，等书架出现。不要只把 exe 拖到桌面，可右键创建快捷方式。
2. 看左栏版本和便携标识。到「设置 → 备份与日志」核对当前根目录。普通模式为 `%APPDATA%\wheat-translator`（旧库兼容 `%APPDATA%\NewMangaV2`），便携模式为程序旁的 `data`。
3. 到「模型与流水线」检查 CUDA 提示和模型列表。空列表属于正常初始状态。按[模型安装](04-models.md)准备视觉插件，再按[翻译服务](05-service.md)配置译文来源。
4. 白屏、闪退或提示缺库时看[启动排查](15a-start.md)。不要从 DLL 聚合站零散下载文件。

## 更新、卸载和换机

先[备份并复制到程序目录外](14-data.md)，停止任务，关闭应用。便携版将新程序和配套库放在新目录，核对 portable.flag，完整复制已关闭的旧 data 到新目录，原目录留作回退。安装版采用同一发行渠道，更新后核对根目录。切换模式不会自动搬家。

打开旧书检查一页原图、一页擦除图、一条译文和字体，确认新库可用再归档旧版。安装版在 Windows「已安装的应用」中卸载。便携目录可能包含唯一的 data，移除前请单独保全。若停用账号，在软件内清除 Key，必要时到供应商撤销。

<!-- nav -->

[目录](README.md) · [上一节](01-start.md) · [下一节](03-quick.md)
