"""D19（NM-097）回归：检测输入张量的差值门槛按检测器区分，并计入每页的通过判定。"""

import json
import pathlib
import tempfile
import unittest

import numpy as np

import bench
import detector_preprocess
from test_bench_alignment import box


class PreprocessGateTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = pathlib.Path(tmp.name)

    def case(self, name, kind, values):
        """一对参考 / Rust 用例目录：检测输出完全相同，两侧的输入张量分别取 values 里的常数值"""
        a, b = self.root / "ref" / name, self.root / "rust" / name
        rows = json.dumps([box(0, 0, "甲")])
        timing = json.dumps({"detector_reference_backend": "pytorch", "det_ms": 1, "ocr_ms": 1, "lama_ms": 1, "total_ms": 3})
        for d, value in ((a, values[0]), (b, values[1])):
            d.mkdir(parents=True)
            (d / ("ref_regions.json" if d is a else "regions.json")).write_text(rows, encoding="utf-8")
            (d / "timing.json").write_text(timing, encoding="utf-8")
            np.save(d / detector_preprocess.PREPROCESS_FILES[kind], np.full((1, 3, 4, 4), value, np.float32))
        return a, b

    def evaluate(self, name, kind, values):
        a, b = self.case(name, kind, values)
        return bench.evaluate_case(a, b, self.root / "out", require_clean=False)

    def test_rtdetr_tensor_is_aligned_only_within_the_measured_margin(self):
        # 备选检测器的门槛 1e-4 来自实测最大 4.8e-5：它以内算对齐，再大一级就不通过
        ok = self.evaluate("ja_ok", "rtdetr-v2", (0.0, 4.8e-5))
        self.assertTrue(ok["preprocess_ok"] and ok["passed"])
        bad = self.evaluate("ja_bad", "rtdetr-v2", (0.0, 2e-4))
        self.assertFalse(bad["preprocess_ok"] or bad["passed"])
        self.assertIn("超过门槛 0.0001", bad["preprocess_note"])

    def test_main_detector_limit_follows_the_measured_value(self):
        # 2026-12-10 用独立 PyTorch 参考实测 13 页最大 3.38e-4，门槛收紧到 2e-3：
        # 实测值以内算对齐，明显超出（5e-3，是旧门槛下的样板值）就不通过
        ok = self.evaluate("ja_ok", "rfdetr-seg-2xl", (0.0, 3.38e-4))
        self.assertTrue(ok["preprocess_ok"] and ok["passed"])
        bad = self.evaluate("ja_bad", "rfdetr-seg-2xl", (0.0, 5e-3))
        self.assertFalse(bad["preprocess_ok"] or bad["passed"])
        self.assertIn("超过门槛 0.002", bad["preprocess_note"])
        huge = self.evaluate("ja_huge", "rfdetr-seg-2xl", (0.0, 0.25))
        self.assertFalse(huge["preprocess_ok"] or huge["passed"])

    def test_one_sided_export_fails_but_pages_without_tensors_are_not_gated(self):
        name = detector_preprocess.PREPROCESS_FILES["rtdetr-v2"]
        a, b = self.case("ja_one", "rtdetr-v2", (0.0, 0.0))
        (b / name).unlink()
        one_sided = bench.evaluate_case(a, b, self.root / "out", require_clean=False)
        self.assertFalse(one_sided["passed"])
        self.assertEqual(one_sided["preprocess_note"], f"只有一侧导出了 {name}")
        # 长图页两侧都不导出张量：无从比较，也不受此项约束
        c, d = self.case("ja_none", "rtdetr-v2", (0.0, 0.0))
        for p in (c, d):
            (p / name).unlink()
        none = bench.evaluate_case(c, d, self.root / "out", require_clean=False)
        self.assertTrue(none["preprocess_ok"] and none["passed"])


if __name__ == "__main__":
    unittest.main()
