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

    def test_stale_clean_rejected(self):
        a, b = self.case()
        self.assertTrue(bench.evaluate_case(a, b, self.out)["passed"])
        (b / "timing.json").write_text('{"complete":false}', encoding="utf-8")
        self.assertFalse(bench.evaluate_case(a, b, self.out)["passed"])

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
