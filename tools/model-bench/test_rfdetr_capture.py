import pathlib
import tempfile
import unittest
from types import SimpleNamespace
from unittest.mock import patch

import numpy as np
from PIL import Image

from detector_preprocess import INPUT_SIZE, MEAN, PREPROCESS_FILE, STD, run_reference_detector


class RfDetrCaptureTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.case_out = pathlib.Path(tmp.name)
        self.input_file = self.case_out / PREPROCESS_FILE

    def test_export_uses_the_tensor_received_by_the_cpu_model(self):
        import torch
        import rfdetr_pt_loader

        received = []

        class Model(torch.nn.Module):
            def forward(self, x):
                received.append(x)
                return {"pred_logits": torch.zeros((1, 0, 4)), "pred_boxes": torch.zeros((1, 0, 4))}

        model = Model()
        wrapper = SimpleNamespace(model=SimpleNamespace(model=model))
        with patch.object(rfdetr_pt_loader, "_resolve_weights_path"), \
                patch.object(rfdetr_pt_loader, "_import_load_model", return_value=lambda _: wrapper):
            detect = rfdetr_pt_loader.load(torch.device("cpu"))
        # 让实际入模的值有独立标记。重新从图片计算参考张量时会漏掉它。
        resized = torch.full((1, 3, INPUT_SIZE, INPUT_SIZE), 0.125, dtype=torch.float32)
        with patch.object(rfdetr_pt_loader.F, "interpolate", return_value=resized) as interpolate:
            detections, elapsed_ms = run_reference_detector(
                detect, Image.new("RGB", (12, 16), (12, 35, 94)), self.case_out, "rfdetr-seg-2xl", "pytorch",
            )
        interpolate.assert_called_once()
        self.assertEqual(interpolate.call_args.kwargs["size"], (INPUT_SIZE, INPUT_SIZE))
        self.assertEqual(detections, [])
        self.assertGreaterEqual(elapsed_ms, 0)
        self.assertEqual(len(received), 1)
        self.assertEqual(tuple(received[0].shape), (1, 3, INPUT_SIZE, INPUT_SIZE))
        np.testing.assert_allclose(received[0][0, :, 0, 0].numpy(), (0.125 - np.array(MEAN)) / STD, rtol=1e-6)
        np.testing.assert_array_equal(np.load(self.input_file), received[0].numpy())

    def test_legacy_loader_and_long_pages_do_not_report_stale_tensors(self):
        def legacy_detect(_img):
            return ["legacy"]

        def opt_in_detect(_img, *, capture_input=None):
            self.assertIsNone(capture_input)
            return ["long"]

        for detect, size, expected in [(legacy_detect, (12, 16), "legacy"), (opt_in_detect, (12, 49), "long")]:
            with self.subTest(expected=expected):
                np.save(self.input_file, np.zeros(1))
                detections, _ = run_reference_detector(
                    detect, Image.new("RGB", size), self.case_out, "rfdetr-seg-2xl", "pytorch",
                )
                self.assertEqual(detections, [expected])
                self.assertFalse(self.input_file.exists())
