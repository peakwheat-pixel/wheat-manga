"""NM-096 验收回归：对比图的裁剪区域要覆盖两侧全部掩膜，包括 Rust 侧多检出来的框。"""

import hashlib
import json
import pathlib
import tempfile
import unittest

import numpy as np
from PIL import Image

import bench
import edge_compare
from test_bench_alignment import CaseFixture

SIZE = (200, 150)
TOP_LEFT = [0.05, 0.05, 0.1, 0.1]
BOTTOM_RIGHT = [0.8, 0.8, 0.1, 0.1]
# 只放在右下角那个框中心的一个红色像素：参考侧没有这个框，只有 Rust 侧擦了这里
MARK = (255, 0, 0)
MARK_POS = (170, 127)


class MasksUnionTests(unittest.TestCase):
    def test_union_covers_the_boxes_only_one_side_has(self):
        union = edge_compare.masks_union_bbox([TOP_LEFT], [TOP_LEFT, BOTTOM_RIGHT])
        self.assertEqual(union, edge_compare.union_bbox([TOP_LEFT, BOTTOM_RIGHT]))
        # 两边的框都要整个落在外接框里
        for b in (TOP_LEFT, BOTTOM_RIGHT):
            self.assertLessEqual(union[0], b[0])
            self.assertLessEqual(union[1], b[1])
            self.assertGreaterEqual(union[0] + union[2], b[0] + b[2])
            self.assertGreaterEqual(union[1] + union[3], b[1] + b[3])
        self.assertEqual(edge_compare.masks_union_bbox([TOP_LEFT], []), edge_compare.union_bbox([TOP_LEFT]))
        self.assertIsNone(edge_compare.masks_union_bbox([], []))


class RustOnlyMaskInCompareImageTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.fx = CaseFixture(pathlib.Path(tmp.name))

    def test_compare_image_shows_the_region_only_rust_erased(self):
        ref_rows = [{"bbox": TOP_LEFT, "source_text": "あ"}]
        rust_rows = ref_rows + [{"bbox": BOTTOM_RIGHT, "source_text": "い"}]
        a, b = self.fx.case("rust_only", ref_rows, rust_rows)
        page = Image.new("RGB", SIZE, "white")
        page.putpixel(MARK_POS, MARK)
        page.save(a / "ref_clean.png")
        page.save(b / "clean.png")
        Image.new("L", SIZE, 255).save(b / "mask.png")
        mask_sha = hashlib.sha256((b / "mask.png").read_bytes()).hexdigest()
        (b / "timing.json").write_text(json.dumps({"complete": True, "source_sha256": "abc", "mask_sha256": mask_sha}), encoding="utf-8")

        res = bench.evaluate_case(a, b, self.fx.out)

        self.assertTrue(res["inpaint_ok"], res["inpaint_note"])
        canvas = np.asarray(Image.open(self.fx.out / "edge_compare_rust_only.png").convert("RGB"))
        present = {tuple(int(v) for v in px) for px in canvas.reshape(-1, 3)}
        self.assertIn(MARK, present, "Rust 侧多擦的那一处不在对比图里：裁剪区域只按参考侧的框取了外接框")


if __name__ == "__main__":
    unittest.main()
