"""Synthetic test book, external target mutations, and file-level assertions."""

from contextlib import closing
from datetime import datetime, timezone
import hashlib
from io import BytesIO
import json
import os
from pathlib import Path
import shutil
import sqlite3
from zipfile import ZipFile

from PIL import Image, ImageChops, ImageDraw
import pymupdf


BOOK = "N19-N21 QA"
SIZE = (660, 850)
TRANSLATIONS = ["Audit text 1", "Audit text 2"]


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def write_json(path, value):
    path.write_text(json.dumps(value, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")


def seed(run, app_dir, schema_path):
    sources = run / "sources"
    sources.mkdir()
    exports = run / "exports"
    exports.mkdir()
    (exports / "saved-book.zip").write_bytes(b"Existing test destination for normal ZIP overwrite")
    for target in ("changed-book.pdf", "changed-proof.json"):
        (exports / target).write_bytes(f"Existing test destination {target}".encode("ascii"))

    db_path = app_dir / "data" / "library.sqlite"
    clean = db_path.parent / "cache" / "clean" / "qa-book"
    clean.mkdir(parents=True)
    schema = schema_path.read_text(encoding="utf-8").split('pub const SCHEMA_SQL: &str = r#"', 1)[1]
    now = datetime.now(timezone.utc).isoformat()
    hashes = {}
    with closing(sqlite3.connect(db_path)) as db, db:
        db.execute("PRAGMA journal_mode=WAL")
        db.execute("PRAGMA foreign_keys=ON")
        db.executescript(schema.split('"#;', 1)[0])
        db.execute(
            """INSERT INTO books(id,title,source_type,source_path,page_count,cover_page_id,created_at,updated_at)
               VALUES (?,?,'folder',?,2,'qa-page-1',?,?)""",
            ("qa-book", BOOK, str(sources), now, now),
        )
        for index, color in enumerate(("#fff1dc", "#deeefe"), 1):
            filename = f"page-{index}.png"
            page_id = f"qa-page-{index}"
            source = sources / filename
            image = Image.new("RGB", SIZE, color)
            pen = ImageDraw.Draw(image)
            pen.rounded_rectangle((30, 30, 630, 820), radius=20, outline="#3e5c76", width=4)
            pen.rounded_rectangle((105, 155, 555, 345), radius=25, fill="white", outline="#3e5c76", width=3)
            pen.text((50, 50), f"N19 N21 SYNTHETIC PAGE {index}", fill="#3e5c76")
            image.save(source)
            hashes[source] = digest(source)
            # The first page opens the real post-selection confirmation for image exports.
            clean_path = None
            if index == 2:
                clean_path = f"cache/clean/qa-book/{page_id}.png"
                shutil.copyfile(source, clean / f"{page_id}.png")
            db.execute(
                """INSERT INTO pages(id,book_id,page_index,rel_path,width,height,status,translate_status,
                                     inpaint_status,clean_image_path,updated_at)
                   VALUES (?,'qa-book',?,?,?,?,'done','done','done',?,?)""",
                (page_id, index - 1, filename, *SIZE, clean_path, now),
            )
            db.execute(
                """INSERT INTO regions(id,page_id,sort_order,bbox_x,bbox_y,bbox_w,bbox_h,source_text,
                                       translated_text,font_family,font_size,writing_mode,text_align,manual_edited,updated_at)
                   VALUES (?,?,0,.22,.23,.55,.13,'Synthetic source',?,'Arial',36,'horizontal','start',1,?)""",
                (f"qa-text-{index}", page_id, TRANSLATIONS[index - 1], now),
            )
        db.execute("INSERT INTO app_settings(key,value_json,updated_at) VALUES ('typeset.auto_font_size','false',?)",
                   (now,))
    return db_path, hashes


def change_target(destination, mode):
    payload = f"External {mode}: {destination.name}".encode("ascii")
    if mode == "create":
        with destination.open("xb") as stream:
            stream.write(payload)
    else:
        original = destination.stat()
        if mode == "rewrite":
            destination.write_bytes(payload)
            current = destination.stat()
            require(current.st_ino == original.st_ino
                    and (current.st_size, current.st_mtime_ns) != (original.st_size, original.st_mtime_ns),
                    "原地改写后文件身份或属性与预期不符")
        elif mode == "replace":
            replacement = destination.with_suffix(".replacement")
            with replacement.open("xb") as stream:
                stream.write(b"R" * original.st_size)
            os.utime(replacement, ns=(original.st_atime_ns, original.st_mtime_ns))
            replacement.replace(destination)
            current = destination.stat()
            require(current.st_ino != original.st_ino
                    and current.st_size == original.st_size and current.st_mtime_ns == original.st_mtime_ns,
                    "文件身份替换后长度或修改时间与预期不符")
        else:
            raise ValueError(mode)
    return {"mode": mode, "sha256": digest(destination), "bytes": destination.stat().st_size}


def validate_output(path, sources):
    match path.suffix:
        case ".zip":
            with ZipFile(path) as archive:
                names = archive.namelist()
                require(names == ["0001.webp", "0002.webp"] and archive.testzip() is None,
                        "ZIP 缺页、页序异常或 CRC 校验失败")
                for name in names:
                    with Image.open(BytesIO(archive.read(name))) as image:
                        require(image.format == "WEBP" and image.size == SIZE, f"{name} 格式或尺寸错误")
                        image.load()
                return {"entries": names, "size": SIZE}
        case ".pdf":
            with pymupdf.open(path) as pdf:
                text = [" ".join(page.get_text().split()) for page in pdf]
                require(len(text) == 2 and all(expected in actual for expected, actual in zip(TRANSLATIONS, text)),
                        f"PDF 页数或可检索译文错误: {text}")
                return {"pages": len(text), "text": text}
        case ".png":
            with Image.open(path) as image, Image.open(sources / "page-1.png") as source:
                require(image.format == "PNG" and image.size == SIZE, "PNG 格式或尺寸错误")
                box = (145, 195, 510, 320)
                diff = ImageChops.difference(image.convert("RGB").crop(box), source.convert("RGB").crop(box))
                require(diff.getbbox(), "PNG 译文区域与原图相同")
                return {"size": SIZE, "translation_layer": True}
        case ".json":
            proof = json.loads(path.read_text(encoding="utf-8"))
            translations = [row["regions"][0]["translated_text"] for row in proof["pages"]]
            require(proof["format"] == "wheat-translator-text-v1" and translations == TRANSLATIONS,
                    "校对 JSON 的格式、译文或页序错误")
            return {"format": proof["format"], "translations": translations}
        case ".txt":
            lines = path.read_text(encoding="utf-8").splitlines()
            translations = [line for line in lines if line.startswith("Audit text")]
            require(translations == TRANSLATIONS, "LabelPlus TXT 的译文或页序错误")
            return {"format": "LabelPlus", "translations": translations}
        case _:
            raise ValueError(path)


def validate_run(run, db_path, hashes, cases):
    required_files = set()
    for case in cases:
        path = Path(case["dialog"]["path_readback"])
        if case["action"] == "cancel":
            require(not path.exists(), f"取消导出仍创建了 {path.name}")
        else:
            required_files.add(path.name)
            require(digest(path) == case["sha256"], f"目标内容发生额外变化: {path.name}")
    require({path.name for path in (run / "exports").iterdir()} == required_files, "导出目录存在额外文件")
    staging = db_path.parent / "export-staging"
    require(not staging.exists() or not any(staging.iterdir()), "导出会话暂存目录存在残留")
    require(all(digest(path) == sha for path, sha in hashes.items()), "测试源图 SHA-256 发生变化")
    with closing(sqlite3.connect(db_path.as_uri() + "?mode=ro", uri=True)) as db:
        require(db.execute("PRAGMA integrity_check").fetchone() == ("ok",), "测试 SQLite 完整性失败")
        require(not db.execute("PRAGMA foreign_key_check").fetchall(), "测试 SQLite 外键检查失败")
