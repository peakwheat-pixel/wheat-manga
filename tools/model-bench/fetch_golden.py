"""拉取 16 页 4 类公开合法黄金测试集至 tools/model-bench/golden_raw/。"""

import io
import ipaddress
import json
import pathlib
import socket
import sys
import urllib.parse
import urllib.request
import zipfile

import fitz
from PIL import Image

RAW_DIR = pathlib.Path(__file__).resolve().parent / "golden_raw"
DENSHO_ZIP_URL = "https://densho810.com/free/dl/001bj.zip"
PEPPER_BASE = "https://www.peppercarrot.com/0_sources"
UA = {"User-Agent": "Mozilla/5.0 (Windows NT 10.0; Win64; x64)"}


def assert_public_http_url(url: str) -> None:
    """发请求前校验 URL：仅允许 http/https，并拒绝 localhost、环回、私有与保留地址。"""
    parts = urllib.parse.urlsplit(url)
    if parts.scheme not in ("http", "https"):
        raise ValueError(f"仅允许 http/https URL: {url}")
    host = parts.hostname
    if not host or host == "localhost" or host.endswith(".localhost"):
        raise ValueError(f"URL 主机非法: {url}")
    for _, _, _, _, sockaddr in socket.getaddrinfo(host, None):
        addr = ipaddress.ip_address(sockaddr[0].split("%", 1)[0])
        if addr.is_loopback or addr.is_private or addr.is_reserved or addr.is_link_local or addr.is_multicast:
            raise ValueError(f"URL 主机指向非公网地址，已拒绝: {url}")


def fetch_bytes(url: str, timeout: int = 180) -> bytes:
    assert_public_http_url(url)
    req = urllib.request.Request(url, headers=UA)
    with urllib.request.urlopen(req, timeout=timeout) as resp:
        return resp.read()


def save_manga_pages(manifest: list) -> None:
    print(f"Downloading {DENSHO_ZIP_URL} ...")
    zbytes = fetch_bytes(DENSHO_ZIP_URL, timeout=180)
    with zipfile.ZipFile(io.BytesIO(zbytes)) as zf:
        pdf_name = next(n for n in zf.namelist() if n.lower().endswith(".pdf"))
        pdf_bytes = zf.read(pdf_name)

    doc = fitz.open(stream=pdf_bytes, filetype="pdf")
    labels = [
        ("manga_bw_01", "bw_screentone", 15),
        ("manga_bw_02", "bw_screentone", 22),
        ("manga_bw_03", "bw_screentone", 31),
        ("manga_bw_04", "bw_screentone", 44),
        ("manga_bw_05", "bw_screentone", 55),
        ("manga_furigana_01", "vertical_furigana", 67),
        ("manga_furigana_02", "vertical_furigana", 79),
        ("manga_furigana_03", "vertical_furigana", 92),
        ("manga_sfx_01", "cross_sfx", 42),
        ("manga_sfx_02", "cross_sfx", 125),
    ]
    for case_id, category, page_idx in labels:
        page = doc.load_page(min(page_idx, len(doc) - 1))
        zoom = 1500.0 / max(1.0, page.rect.height)
        pix = page.get_pixmap(matrix=fitz.Matrix(zoom, zoom), colorspace=fitz.csRGB, alpha=False)
        out_path = RAW_DIR / f"{case_id}.png"
        pix.save(str(out_path))
        manifest.append({
            "id": case_id,
            "category": category,
            "file": out_path.name,
            "width": pix.width,
            "height": pix.height,
            "aspect_hw": round(pix.height / max(1, pix.width), 3),
            "source": f"Say Hello to Black Jack Vol.1 p.{page_idx + 1}, Free Commercial License (densho810.com)",
        })
        print(f"  saved {case_id}.png ({pix.width}x{pix.height})")


def load_pepper_page(ep_dir: str, ep_tag: str, page: int) -> Image.Image:
    url = f"{PEPPER_BASE}/{ep_dir}/low-res/kr_Pepper-and-Carrot_by-David-Revoy_{ep_tag}P{page:02d}.jpg"
    return Image.open(io.BytesIO(fetch_bytes(url, timeout=60))).convert("RGB")


def save_webtoon_pages(manifest: list) -> None:
    single_specs = [
        ("kr_color_01", "ep01_Potion-of-Flight", "E01", 1),
        ("kr_color_02", "ep01_Potion-of-Flight", "E01", 2),
        ("kr_color_03", "ep06_The-Potion-Contest", "E06", 1),
    ]
    for case_id, ep_dir, ep_tag, pg in single_specs:
        im = load_pepper_page(ep_dir, ep_tag, pg)
        out_path = RAW_DIR / f"{case_id}.png"
        im.save(out_path, format="PNG")
        w, h = im.size
        manifest.append({
            "id": case_id,
            "category": "korean_color",
            "file": out_path.name,
            "width": w,
            "height": h,
            "aspect_hw": round(h / max(1, w), 3),
            "source": f"Pepper&Carrot {ep_dir} KR P{pg:02d} (CC-BY 4.0)",
        })
        print(f"  saved {case_id}.png ({w}x{h})")

    # 将连续 3 页纵向拼接为 h/w > 4.2 的韩文彩字长条漫（真实触发长图动态切片）
    strip_specs = [
        ("kr_strip_01", "ep01_Potion-of-Flight", "E01", [1, 2, 3]),
        ("kr_strip_02", "ep03_The-secret-ingredients", "E03", [1, 2, 3]),
        ("kr_strip_03", "ep06_The-Potion-Contest", "E06", [2, 3, 4]),
    ]
    for case_id, ep_dir, ep_tag, pages in strip_specs:
        parts = [load_pepper_page(ep_dir, ep_tag, p) for p in pages]
        target_w = 800
        scaled = []
        for p in parts:
            nh = max(1, round(p.height * target_w / p.width))
            scaled.append(p.resize((target_w, nh), Image.Resampling.BILINEAR))
        total_h = sum(p.height for p in scaled)
        canvas = Image.new("RGB", (target_w, total_h), (255, 255, 255))
        y = 0
        for p in scaled:
            canvas.paste(p, (0, y))
            y += p.height
        out_path = RAW_DIR / f"{case_id}.png"
        canvas.save(out_path, format="PNG")
        manifest.append({
            "id": case_id,
            "category": "korean_long_strip",
            "file": out_path.name,
            "width": target_w,
            "height": total_h,
            "aspect_hw": round(total_h / target_w, 3),
            "source": f"Pepper&Carrot {ep_dir} KR stitched P{pages} (CC-BY 4.0)",
        })
        print(f"  saved {case_id}.png ({target_w}x{total_h}, h/w={total_h/target_w:.2f})")


def main() -> None:
    RAW_DIR.mkdir(parents=True, exist_ok=True)
    manifest = []
    save_manga_pages(manifest)
    save_webtoon_pages(manifest)
    (RAW_DIR / "manifest.json").write_text(json.dumps(manifest, ensure_ascii=False, indent=2), encoding="utf-8")
    print(f"FETCH_GOLDEN_DONE count={len(manifest)}")


if __name__ == "__main__":
    sys.exit(main())
