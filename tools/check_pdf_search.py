"""真实 PDF 检索回归。由 Rust 的 pdf_search_reader_gate 提供合成样本，文件名即用例名。

依赖开发环境安装 pymupdf 与 pypdfium2；不随应用分发。
"""
import sys
from pathlib import Path

import pymupdf
import pypdfium2

CASES = {
    "mixed-horizontal": "中A𠮷",
    "vertical": "日本語縦書き",
    "rotated": "旋转译文ABC",
    "long": (
        "这是一段较长的中文译文，用来确认逐字定位之后仍然可以整段检索。"
        "第二行含扩展汉字𠮷与表情😀"
    ),
    # 前 5 个字排满页宽，其余完全在页外，不进入文本层
    "overflow": "页内一二三",
}


def compact(text):
    """阅读器会按自身规则在行、列之间插入空白，比较前统一去掉。"""
    return "".join(text.split())


def check(path):
    expected = CASES[Path(path).stem]
    with pymupdf.open(path) as doc:
        page = doc[0]
        text = compact(page.get_text())
        if text != expected:
            raise RuntimeError(f"[{Path(path).stem}] MuPDF 提取文本不符: {text!r}")
        if min(page.get_pixmap().samples) < 250:
            raise RuntimeError(f"[{Path(path).stem}] 透明检索层改变了白底可见像素")
        warnings = pymupdf.TOOLS.mupdf_warnings()
        pymupdf.TOOLS.reset_mupdf_warnings()
        if warnings:
            raise RuntimeError(f"[{Path(path).stem}] MuPDF 警告: {warnings}")
    with pypdfium2.PdfDocument(path) as doc:
        textpage = doc[0].get_textpage()
        text = compact(textpage.get_text_range())
        if text != expected:
            raise RuntimeError(f"[{Path(path).stem}] PDFium 提取文本不符: {text!r}")
        if not textpage.search(expected[:3]).get_next():
            raise RuntimeError(f"[{Path(path).stem}] PDFium 无法命中前三个字符")
    print(Path(path).stem, "OK")


if __name__ == "__main__":
    if len(sys.argv) < 2:
        raise SystemExit("用法: check_pdf_search.py <样本.pdf>...")
    for sample in sys.argv[1:]:
        check(sample)
    print("MuPDF", pymupdf.VersionBind, "PDFium", pypdfium2.PDFIUM_INFO, "OK")
