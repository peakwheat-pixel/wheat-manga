"""Read-only PDF check. Optionally render selected pages into a separate temporary directory."""
from pathlib import Path
import sys
import pymupdf

root = Path(__file__).resolve().parent.parent / "user-guide"
doc = pymupdf.open(root / "wheat-translator.pdf")
outline = doc.get_toc()
texts = [page.get_text() for page in doc]
assert len([x for x in outline if x[0] == 1]) == len(list(root.glob("*.md")))
assert all(0 < page <= len(doc) for _, _, page in outline)
assert all(len(t.strip()) > 50 and "\ufffd" not in t for t in texts)
assert all(phrase in "".join(texts) for phrase in ("精修", "仅重译", "明天见", "确认恢复", "429"))
assert all(link.get("page", 0) in range(len(doc)) for page in doc for link in page.get_links())
assert all(len(page.get_pixmap(matrix=pymupdf.Matrix(.3,.3)).samples) for page in doc)
print(len(doc), "pages", len(outline), "bookmarks", sum(len(p.get_links()) for p in doc), "links")
if len(sys.argv)>1:
    out = Path(sys.argv[1])
    out.mkdir(exist_ok=True)
    for i, page in enumerate(doc):
        page.get_pixmap().save(out / f"page-{i+1}.png")
