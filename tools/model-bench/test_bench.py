import hashlib
import json
import pathlib
import tempfile
import unittest
from unittest.mock import patch

from PIL import Image

import bench


class GateTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = pathlib.Path(tmp.name)
        self.ref, self.rust, self.out = [self.root / n for n in ("ref", "rust", "out")]
        self.out.mkdir()

    def case(self, name="ja_1", text="甲"):
        a, b = self.ref / name, self.rust / name
        a.mkdir(parents=True)
        b.mkdir(parents=True)
        boxes = json.dumps([{"bbox": [0, 0, 1, 1], "source_text": text}])
        (a / "ref_regions.json").write_text(boxes, encoding="utf-8")
        (b / "regions.json").write_text(boxes, encoding="utf-8")
        im = Image.new("RGB", (16, 16), "white")
        im.save(a / "ref_clean.png")
        im.save(b / "clean.png")
        im.save(b / "mask.png")
        timing = dict(complete=True, source_sha256="abc", detector_reference_backend="pytorch",
                      mask_sha256=hashlib.sha256((b / "mask.png").read_bytes()).hexdigest(),
                      det_ms=1, ocr_ms=2, lama_ms=3, total_ms=6)
        for d in (a, b):
            (d / "timing.json").write_text(json.dumps(timing), encoding="utf-8")
        return a, b

    def test_no_reuse_of_prediction(self):
        a, b = self.case()
        rows = json.loads((a / "ref_regions.json").read_text(encoding="utf-8")) * 2
        (a / "ref_regions.json").write_text(json.dumps(rows), encoding="utf-8")
        result = bench.evaluate_case(a, b, self.out)
        self.assertEqual(result["mean_iou"], 0.5)
        self.assertEqual(result["ocr_edits"], 1)
        # 辅助指标（N29）：一个参考框没匹配上，单独给出「已匹配框的均值」与漏检数；mean_iou 与 passed 口径不变
        self.assertEqual(result["unmatched_ref"], 1)
        self.assertEqual(result["mean_iou_matched"], 1.0)

    def test_stale_clean_rejected(self):
        a, b = self.case()
        self.assertTrue(bench.evaluate_case(a, b, self.out)["passed"])
        (b / "timing.json").write_text('{"complete":false}', encoding="utf-8")
        self.assertFalse(bench.evaluate_case(a, b, self.out)["passed"])

    def test_missing_rust_output_reports_unknown_unmatched_ref(self):
        _, rust_case = self.case()
        (rust_case / "regions.json").unlink()
        argv = ["bench.py", "--ref-dir", str(self.ref), "--rust-dir", str(self.rust), "--out-dir", str(self.out)]
        with patch("sys.argv", argv), patch("builtins.print"), self.assertRaises(SystemExit) as exc:
            bench.main()
        self.assertEqual(exc.exception.code, 1)
        report = json.loads((self.out / "bench_report.json").read_text(encoding="utf-8"))
        case = report["cases"][0]
        self.assertTrue(case["missing_rust_output"])
        self.assertIsNone(case["mean_iou_matched"])
        self.assertIsNone(case["unmatched_ref"])

    def test_empty_ocr_fails_with_nonzero_exit(self):
        for i in range(15):
            self.case(("kr_" if i % 2 else "ja_") + str(i), text="")
        argv = ["bench.py", "--ref-dir", str(self.ref), "--rust-dir", str(self.rust), "--out-dir", str(self.out)]
        with patch("sys.argv", argv), patch("builtins.print"), self.assertRaises(SystemExit) as exc:
            bench.main()
        self.assertEqual(exc.exception.code, 1)
        report = json.loads((self.out / "bench_report.json").read_text(encoding="utf-8"))
        self.assertFalse(report["all_passed"])
        self.assertIsNone(report["dataset_cer_diff"])

    def test_enforce_strict_fp32_disables_cuda_tf32(self):
        import types
        import torch
        import gen_pytorch_ref
        fake_matmul = types.SimpleNamespace(allow_tf32=True)
        fake_cudnn = types.SimpleNamespace(allow_tf32=True)
        with patch.object(torch.backends.cuda, "matmul", fake_matmul), patch.object(torch.backends, "cudnn", fake_cudnn):
            gen_pytorch_ref._enforce_strict_fp32(torch.device("cpu"))
            self.assertTrue(fake_matmul.allow_tf32)
            self.assertTrue(fake_cudnn.allow_tf32)
            gen_pytorch_ref._enforce_strict_fp32(torch.device("cuda"))
            self.assertFalse(fake_matmul.allow_tf32)
            self.assertFalse(fake_cudnn.allow_tf32)

    def test_gate_rejects_non_pytorch_ref_bad_hash_outside_px_and_high_cer(self):
        a, b = self.case()
        t_ref = json.loads((a / "timing.json").read_text(encoding="utf-8"))
        # 1. 非 PyTorch 检测参考缺省判失败
        (a / "timing.json").write_text(json.dumps({**t_ref, "detector_reference_backend": "onnx_cpu_cross_check"}), encoding="utf-8")
        self.assertFalse(bench.evaluate_case(a, b, self.out)["passed"])
        (a / "timing.json").write_text(json.dumps(t_ref), encoding="utf-8")
        # 2. mask_sha256 不匹配判失败
        (b / "timing.json").write_text(json.dumps({**t_ref, "mask_sha256": "deadbeef"}), encoding="utf-8")
        self.assertFalse(bench.evaluate_case(a, b, self.out)["passed"])
        (b / "timing.json").write_text(json.dumps(t_ref), encoding="utf-8")
        # 3. 非空掩膜但掩膜外改动任何像素判失败（且空掩膜同样判失败）
        msk = Image.new("L", (24, 24), 0)
        msk.putpixel((20, 20), 255)
        msk.save(b / "mask.png")
        Image.new("RGB", (24, 24), "white").save(a / "ref_clean.png")
        dirty = Image.new("RGB", (24, 24), "white")
        dirty.putpixel((0, 0), (0, 0, 0))
        t_ref["mask_sha256"] = hashlib.sha256((b / "mask.png").read_bytes()).hexdigest()
        for d in (a, b):
            (d / "timing.json").write_text(json.dumps(t_ref), encoding="utf-8")
        dirty.save(b / "clean.png")
        res = bench.evaluate_case(a, b, self.out)
        self.assertFalse(res["passed"])
        self.assertGreater(res["outside_changed_px"], 0)
        # 4. 全数据集 CER 超过 0.5% 时 all_passed=false 且退出码 1
        for i in range(15):
            pa, pb = self.case(("kr_" if i % 2 else "ja_") + str(i), text="甲乙丙丁戊")
            if i == 0:
                (pb / "regions.json").write_text(json.dumps([{"bbox": [0, 0, 1, 1], "source_text": "己庚辛"}]), encoding="utf-8")
        argv = ["bench.py", "--ref-dir", str(self.ref), "--rust-dir", str(self.rust), "--out-dir", str(self.out)]
        with patch("sys.argv", argv), patch("builtins.print"), self.assertRaises(SystemExit) as exc:
            bench.main()
        self.assertEqual(exc.exception.code, 1)
        self.assertFalse(json.loads((self.out / "bench_report.json").read_text(encoding="utf-8"))["all_passed"])
