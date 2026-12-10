"""NM-096 / NM-097 回归：逐字一致率、检测输入张量逐元素比对、边缘对比图的裁剪范围。"""

import hashlib
import json
import pathlib
import tempfile
import unittest
from unittest.mock import patch

import numpy as np
from PIL import Image

import bench
import detector_preprocess
import edge_compare

BENCH_ARGV = ["bench.py", "--ref-dir", "{ref}", "--rust-dir", "{rust}", "--out-dir", "{out}", "--allow-missing-clean"]


def box(x, y, text):
    return {"bbox": [x, y, 0.1, 0.1], "source_text": text}


class CaseFixture:
    """建一对参考 / Rust 用例目录：写 regions 与 timing（PyTorch 参考、未完成擦除），擦除底图与输入张量按需另加"""

    def __init__(self, root: pathlib.Path):
        self.ref, self.rust, self.out = root / "ref", root / "rust", root / "out"
        self.out.mkdir(parents=True)

    def case(self, name, ref_boxes, rust_boxes=None):
        a, b = self.ref / name, self.rust / name
        a.mkdir(parents=True)
        b.mkdir(parents=True)
        (a / "ref_regions.json").write_text(json.dumps(ref_boxes), encoding="utf-8")
        (b / "regions.json").write_text(json.dumps(ref_boxes if rust_boxes is None else rust_boxes), encoding="utf-8")
        timing = json.dumps({"detector_reference_backend": "pytorch", "det_ms": 1, "ocr_ms": 1, "lama_ms": 1, "total_ms": 3})
        for d in (a, b):
            (d / "timing.json").write_text(timing, encoding="utf-8")
        return a, b


class ExactMatchRatioTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.fx = CaseFixture(pathlib.Path(tmp.name))

    def test_ratio_is_share_of_boxes_whose_text_matches_reference_exactly(self):
        a, b = self.fx.case("ja_1", [box(0, 0, "甲"), box(0.3, 0, "乙"), box(0.6, 0, "丙")],
                            [box(0, 0, "甲"), box(0.3, 0, "乙"), box(0.6, 0, "丙X")])
        res = bench.evaluate_case(a, b, self.fx.out, require_clean=False)
        self.assertEqual((res["ocr_exact"], res["ocr_boxes"]), (2, 3))
        self.assertAlmostEqual(res["exact_match_ratio"], 2 / 3, places=4)

    def test_one_wrong_char_is_a_mismatch_and_an_unmatched_box_still_counts_in_the_denominator(self):
        a, b = self.fx.case("ja_1", [box(0, 0, "你好"), box(0.3, 0, "世界"), box(0.6, 0, "再见")],
                            [box(0, 0, "你号"), box(0.3, 0, "世界")])
        res = bench.evaluate_case(a, b, self.fx.out, require_clean=False)
        self.assertEqual((res["ocr_exact"], res["ocr_boxes"]), (1, 3))
        self.assertAlmostEqual(res["exact_match_ratio"], 1 / 3, places=4)

    def test_identical_output_reports_ratio_one_and_no_text_reports_none(self):
        a, b = self.fx.case("ja_1", [box(0, 0, "甲"), box(0.3, 0, "乙")])
        self.assertEqual(bench.evaluate_case(a, b, self.fx.out, require_clean=False)["exact_match_ratio"], 1.0)
        c, d = self.fx.case("ja_2", [box(0, 0, "")])
        res = bench.evaluate_case(c, d, self.fx.out, require_clean=False)
        self.assertEqual((res["exact_match_ratio"], res["ocr_exact"], res["ocr_boxes"]), (None, 0, 0))

    def test_report_aggregates_exact_matches_across_cases(self):
        for i in range(15):
            self.fx.case(("kr_" if i % 2 else "ja_") + str(i),
                         [box(0, 0, "甲乙丙"), box(0.3, 0, "丁戊"), box(0.6, 0, "己庚辛")],
                         [box(0, 0, "甲乙丙"), box(0.3, 0, "丁戊"), box(0.6, 0, "己庚X")])
        report = self.run_bench()
        self.assertEqual((report["total_ocr_exact"], report["total_ocr_boxes"]), (30, 45))
        self.assertAlmostEqual(report["exact_match_ratio"], 2 / 3, places=4)

    def run_bench(self):
        argv = [a.format(ref=self.fx.ref, rust=self.fx.rust, out=self.fx.out) for a in BENCH_ARGV]
        with patch("sys.argv", argv), patch("builtins.print"):
            bench.main()
        return json.loads((self.fx.out / "bench_report.json").read_text(encoding="utf-8"))


class PreprocessCompareTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.fx = CaseFixture(pathlib.Path(tmp.name))
        self.name = detector_preprocess.PREPROCESS_FILE

    def test_tensor_matches_the_steps_formerly_inlined_in_rfdetr_tile(self):
        import torch
        import torch.nn.functional as F

        tile = Image.fromarray(np.random.default_rng(7).integers(0, 256, (23, 37, 3), dtype=np.uint8))
        size = 64
        got = detector_preprocess.detector_preprocess(tile, size=size)
        t_in = torch.from_numpy(np.asarray(tile, dtype=np.float32)).permute(2, 0, 1)[None] / 255.0
        arr = F.interpolate(t_in, size=(size, size), mode="bilinear", align_corners=False, antialias=True)[0].permute(1, 2, 0).numpy()
        mean, std = np.array([0.485, 0.456, 0.406], np.float32), np.array([0.229, 0.224, 0.225], np.float32)
        want = ((arr - mean) / std).transpose(2, 0, 1)[None]
        self.assertEqual((got.shape, got.dtype, got.flags["C_CONTIGUOUS"]), ((1, 3, size, size), np.float32, True))
        np.testing.assert_array_equal(got, want)

    def test_tensor_shape_and_pixel_values_follow_imagenet_normalization(self):
        got = detector_preprocess.detector_preprocess(Image.new("RGB", (40, 30), (255, 255, 255)), size=16)
        self.assertEqual(got.shape, (1, 3, 16, 16))
        np.testing.assert_allclose(got[0, :, 0, 0], [(1 - m) / s for m, s in zip(detector_preprocess.MEAN, detector_preprocess.STD)], rtol=1e-5)

    def test_rtdetr_tensor_is_only_scaled_and_keeps_channels_first(self):
        import torch
        import torch.nn.functional as F

        # 与 gen_pytorch_ref.py 的 `_rtdetr_tile_pt` 相同的预处理，结果应逐步相同
        tile = Image.fromarray(np.random.default_rng(11).integers(0, 256, (21, 33, 3), dtype=np.uint8))
        got = detector_preprocess.rtdetr_preprocess(tile)
        t_in = torch.from_numpy(np.asarray(tile, dtype=np.float32)).permute(2, 0, 1)[None] / 255.0
        want = F.interpolate(t_in, size=(640, 640), mode="bilinear", align_corners=False, antialias=True).numpy()
        self.assertEqual((got.shape, got.dtype, got.flags["C_CONTIGUOUS"]), ((1, 3, 640, 640), np.float32, True))
        np.testing.assert_array_equal(got, want)
        # 只缩放、不归一化：纯色图的值就是该颜色除以 255
        solid = detector_preprocess.rtdetr_preprocess(Image.new("RGB", (40, 30), (255, 128, 51)), size=8)
        np.testing.assert_allclose(solid[0, :, 0, 0], [255 / 255, 128 / 255, 51 / 255], rtol=1e-5)

    def test_export_picks_tensor_kind_size_and_file_name_by_detector(self):
        case_out = self.fx.ref / "ja_1"
        case_out.mkdir(parents=True)
        img = Image.new("RGB", (500, 500), "white")
        self.assertTrue(detector_preprocess.export_preprocess_tensor(img, case_out, detector="rtdetr-v2"))
        rtdetr = case_out / detector_preprocess.PREPROCESS_FILES["rtdetr-v2"]
        self.assertTrue(rtdetr.is_file() and not (case_out / self.name).exists(), "备选检测器的张量用自己的文件名")
        self.assertEqual(np.load(rtdetr).shape, (1, 3, 640, 640), "备选检测器的输入尺寸缺省是 640")
        self.assertTrue(detector_preprocess.export_preprocess_tensor(img, case_out))
        self.assertEqual(np.load(case_out / self.name).shape, (1, 3, 1152, 1152), "主力检测器的输入尺寸缺省是 1152")

    def test_tensor_is_exported_only_for_pages_sent_as_a_single_input(self):
        case_out = self.fx.ref / "ja_1"
        case_out.mkdir(parents=True)
        at_the_ratio_limit = Image.new("RGB", (500, 2000), "white")
        beyond_the_ratio_limit = Image.new("RGB", (500, 2001), "white")
        self.assertTrue(detector_preprocess.export_preprocess_tensor(at_the_ratio_limit, case_out, size=32))
        self.assertEqual(np.load(case_out / self.name).shape, (1, 3, 32, 32))
        (case_out / self.name).unlink()
        self.assertFalse(detector_preprocess.export_preprocess_tensor(beyond_the_ratio_limit, case_out, size=32))
        self.assertFalse((case_out / self.name).exists())

    def test_compare_reports_largest_absolute_difference(self):
        a, b = self.fx.case("ja_1", [])
        self.write_tensor(a, 0.5)
        self.write_tensor(b, 0.5)
        self.assertEqual(detector_preprocess.compare_preprocess(a, b), (0.0, ""))
        self.write_tensor(b, 0.75)
        self.assertEqual(detector_preprocess.compare_preprocess(a, b), (0.25, ""))

    def write_tensor(self, case_dir, value):
        np.save(case_dir / self.name, np.full((1, 3, 4, 4), value, np.float32))

    def test_compare_skips_when_neither_side_exported_and_flags_a_one_sided_export(self):
        a, b = self.fx.case("ja_1", [])
        self.assertEqual(detector_preprocess.compare_preprocess(a, b), (None, ""))
        self.write_tensor(a, 0.0)
        diff, note = detector_preprocess.compare_preprocess(a, b)
        self.assertIsNone(diff)
        self.assertEqual(note, f"只有一侧导出了 {self.name}")

    def test_compare_rejects_tensors_of_different_shapes(self):
        a, b = self.fx.case("ja_1", [])
        self.write_tensor(a, 0.0)
        np.save(b / self.name, np.zeros((1, 3, 8, 8), np.float32))
        with self.assertRaises(ValueError):
            detector_preprocess.compare_preprocess(a, b)

    def test_compare_finds_the_tensor_whichever_detector_exported_it(self):
        name = detector_preprocess.PREPROCESS_FILES["rtdetr-v2"]
        a, b = self.fx.case("ja_1", [])
        np.save(a / name, np.full((1, 3, 4, 4), 0.25, np.float32))
        np.save(b / name, np.full((1, 3, 4, 4), 0.5, np.float32))
        self.assertEqual(detector_preprocess.compare_preprocess(a, b), (0.25, ""))
        (b / name).unlink()
        self.assertEqual(detector_preprocess.compare_preprocess(a, b), (None, f"只有一侧导出了 {name}"))

    def test_report_contains_exact_match_ratio_and_preprocess_max_abs_diff(self):
        for i in range(15):
            a, b = self.fx.case(("kr_" if i % 2 else "ja_") + str(i), [box(0, 0, "甲")])
            self.write_tensor(a, 0.0)
            # 最后 4 页的 Rust 侧张量最大相差 0.25，超过主力检测器的门槛；其余逐元素相同
            self.write_tensor(b, 0.25 if i >= 11 else 0.0)
        argv = [a.format(ref=self.fx.ref, rust=self.fx.rust, out=self.fx.out) for a in BENCH_ARGV]
        with patch("sys.argv", argv), patch("builtins.print"), self.assertRaises(SystemExit) as stop:
            bench.main()
        self.assertEqual(stop.exception.code, 1, "有页不通过时退出码为 1")
        report = json.loads((self.fx.out / "bench_report.json").read_text(encoding="utf-8"))
        for key in ("exact_match_ratio", "preprocess_max_abs_diff", "preprocess_compared_cases"):
            self.assertIn(key, report)
        self.assertEqual((report["exact_match_ratio"], report["preprocess_max_abs_diff"], report["preprocess_compared_cases"]), (1.0, 0.25, 15))
        self.assertEqual([c["preprocess_max_abs_diff"] for c in report["cases"]],
                         [0.25 if int(c["case"].split("_")[1]) >= 11 else 0.0 for c in report["cases"]])
        self.assertEqual([c["exact_match_ratio"] for c in report["cases"]], [1.0] * 15)
        # 输入张量差值超过门槛的页不通过并写明原因，其余页照常通过
        over = [int(c["case"].split("_")[1]) >= 11 for c in report["cases"]]
        self.assertEqual([c["passed"] for c in report["cases"]], [not o for o in over])
        self.assertFalse(report["checks_passed"])
        self.assertTrue(all(("超过门槛" in c["preprocess_note"]) == o for c, o in zip(report["cases"], over)))

    def test_report_says_when_no_case_has_tensors_on_both_sides(self):
        for i in range(15):
            a, b = self.fx.case(("kr_" if i % 2 else "ja_") + str(i), [box(0, 0, "甲")])
            if i % 2:
                self.write_tensor(a, 0.0)
        argv = [a.format(ref=self.fx.ref, rust=self.fx.rust, out=self.fx.out) for a in BENCH_ARGV]
        # 只有一侧导出了张量就没法比对：这些页不通过；两侧都没有的页不受影响
        with patch("sys.argv", argv), patch("builtins.print"), self.assertRaises(SystemExit) as stop:
            bench.main()
        self.assertEqual(stop.exception.code, 1)
        report = json.loads((self.fx.out / "bench_report.json").read_text(encoding="utf-8"))
        self.assertEqual((report["preprocess_max_abs_diff"], report["preprocess_compared_cases"]), (None, 0))
        # 用例目录按名称的字典序排列
        one_sided = ("kr_1", "kr_11", "kr_13", "kr_3", "kr_5", "kr_7", "kr_9")
        self.assertEqual(report["preprocess_notes"], [f"{name}: 只有一侧导出了 {self.name}" for name in one_sided])
        self.assertEqual([c["case"] for c in report["cases"] if not c["passed"]], list(one_sided))


class EdgeCompareCropTests(unittest.TestCase):
    """三个分散的气泡，各在中心放一个只属于它的纯色标记；对比图裁到哪里，图里就只看得到哪些标记"""

    BOXES = [[0.05, 0.05, 0.1, 0.1], [0.45, 0.5, 0.1, 0.1], [0.8, 0.8, 0.1, 0.1]]
    MARKS = {(255, 0, 0): (20, 15), (0, 255, 0): (100, 82), (0, 0, 255): (170, 127)}
    SIZE = (200, 150)

    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.fx = CaseFixture(pathlib.Path(tmp.name))

    def page(self):
        im = Image.new("RGB", self.SIZE, "white")
        for color, pos in self.MARKS.items():
            im.putpixel(pos, color)
        return im

    def test_union_crop_contains_every_mask(self):
        x0, y0, x1, y1 = edge_compare.crop_rect(edge_compare.union_bbox(self.BOXES), self.SIZE)
        for color, (px, py) in self.MARKS.items():
            self.assertTrue(x0 <= px < x1 and y0 <= py < y1, f"标记 {color} 不在裁剪区域内")
        self.assertIsNone(edge_compare.union_bbox([]))

    def test_compare_image_shows_every_masked_region(self):
        rows = [{"bbox": b, "source_text": ""} for b in self.BOXES]
        a, b = self.fx.case("ja_multi", rows)
        page = self.page()
        page.save(a / "ref_clean.png")
        page.save(b / "clean.png")
        Image.new("L", self.SIZE, 255).save(b / "mask.png")
        mask_sha = hashlib.sha256((b / "mask.png").read_bytes()).hexdigest()
        (b / "timing.json").write_text(json.dumps({"complete": True, "source_sha256": "abc", "mask_sha256": mask_sha}), encoding="utf-8")
        res = bench.evaluate_case(a, b, self.fx.out)
        self.assertTrue(res["inpaint_ok"], res["inpaint_note"])
        out = self.fx.out / "edge_compare_ja_multi.png"
        self.assertTrue(out.is_file(), "有擦除结果时应生成边缘对比图")
        # 三个掩膜的外接框向外扩 16px 后是 196×150（已贴到图像左右边界），放大 4 倍
        canvas = np.asarray(Image.open(out).convert("RGB"))
        self.assertEqual(canvas.shape, (600, 1576, 3))
        present = {tuple(int(v) for v in px) for px in canvas.reshape(-1, 3)}
        for color in self.MARKS:
            self.assertIn(color, present, f"对比图里看不到标记 {color} 所在的掩膜")

    def test_zoom_is_an_integer_not_above_four_and_shrinks_oversized_crops_to_the_limit(self):
        self.assertEqual(edge_compare.fit_zoom(196, 150), (4, 784, 600))
        self.assertEqual(edge_compare.fit_zoom(900, 500), (2, 1800, 1000))
        self.assertEqual(edge_compare.fit_zoom(1500, 900), (1, 1500, 900))
        self.assertEqual(edge_compare.fit_zoom(3000, 1500)[:2], (2048 / 3000, 2048))
        size = (4000, 3000)
        far_apart = [[0.02, 0.02, 0.1, 0.1], [0.85, 0.85, 0.1, 0.1]]
        x0, y0, x1, y1 = edge_compare.crop_rect(edge_compare.union_bbox(far_apart), size)
        longest = max(x1 - x0, y1 - y0)
        out = self.fx.out / "edge_compare_far_apart.png"
        edge_compare.save_edge_compare(Image.new("RGB", size, "white"), Image.new("RGB", size, "white"), edge_compare.union_bbox(far_apart), out)
        self.assertEqual(Image.open(out).size, (round((x1 - x0) * 2048 / longest) * 2 + 8, round((y1 - y0) * 2048 / longest)))


if __name__ == "__main__":
    unittest.main()
