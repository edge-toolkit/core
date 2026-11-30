import json
import unittest
from unittest.mock import AsyncMock, Mock, patch

from pyface1 import face_detection
from pyface1.face_detection import Detection


def detection(box: list[float], score: float) -> Detection:
    return {"label": "face", "class_index": 0, "score": score, "box": box, "landmarks": []}


def capture(*, has_face: bool) -> dict[str, object]:
    count = len(face_detection.model_priors())
    confidence = [0.0] * (count * 2)
    confidence[1] = 20.0 if has_face else 0.0
    return {
        "loc": [0.0] * (count * 4),
        "conf": confidence,
        "landm": [0.0] * (count * 10),
        "resize_ratio": 1.0,
        "source_width": 640.0,
        "source_height": 608.0,
    }


class FacePostprocessingTests(unittest.TestCase):
    def test_nms_retains_the_best_overlap_and_a_separate_face(self) -> None:
        best = detection([0.0, 0.0, 9.0, 9.0], 0.95)
        overlap = detection([1.0, 1.0, 10.0, 10.0], 0.8)
        separate = detection([20.0, 20.0, 29.0, 29.0], 0.9)
        self.assertEqual(face_detection.apply_nms([overlap, separate, best], 0.4), [best, separate])
        self.assertAlmostEqual(face_detection.compute_iou(best, overlap), 81 / 119)
        self.assertEqual(face_detection.compute_iou(best, separate), 0.0)
        self.assertEqual(face_detection.compute_iou(best, best), 1.0)

    def test_degenerate_boxes_have_zero_overlap(self) -> None:
        empty = detection([5.0, 5.0, 1.0, 1.0], 0.9)
        self.assertEqual(face_detection.compute_iou(empty, empty), 0.0)

    def test_output_names_require_three_outputs_and_coerce_names(self) -> None:
        self.assertEqual(face_detection.validate_output_names([1, 2, 3]), ["1", "2", "3"])
        with self.assertRaisesRegex(ValueError, "expected outputs"):
            face_detection.validate_output_names(["loc", "conf"])

    def test_output_values_reject_invalid_stride_and_non_numeric_values(self) -> None:
        with self.assertRaisesRegex(ValueError, "stride must be positive"):
            face_detection.output_values([], "loc", 0)
        for value in (None, "bad"):
            with self.subTest(value=value), self.assertRaisesRegex(ValueError, "loc output contained non-numeric"):
                face_detection.output_values([value], "loc", 1)

    def test_decode_box_rejects_invalid_lengths(self) -> None:
        with self.assertRaisesRegex(ValueError, "loc must contain exactly 4"):
            face_detection.decode_box([], [0.5, 0.5, 0.1, 0.1])
        with self.assertRaisesRegex(ValueError, "prior must contain exactly 4"):
            face_detection.decode_box([0.0] * 4, [])

    def test_decode_outputs_rejects_empty_mismatched_and_unexpected_prior_counts(self) -> None:
        cases: list[tuple[list[float], list[float], list[float]]] = [
            ([], [], []),
            ([0.0] * 4, [], [0.0] * 10),
            ([0.0] * 4, [0.0] * 2, []),
        ]
        for loc, conf, landmarks in cases:
            with self.subTest(loc=loc, conf=conf), self.assertRaisesRegex(ValueError, "unexpected shapes"):
                face_detection.decode_outputs(loc, conf, landmarks, 1.0, 640.0, 608.0)
        with self.assertRaisesRegex(ValueError, "priors did not match output count"):
            face_detection.decode_outputs([0.0] * 4, [0.0] * 2, [0.0] * 10, 1.0, 640.0, 608.0)

    def test_geometry_and_suppression_reject_invalid_dimensions_and_thresholds(self) -> None:
        for value in (-1.0, float("nan"), float("inf")):
            with self.subTest(value=value):
                with self.assertRaisesRegex(ValueError, "source_width must be a positive finite"):
                    face_detection.preprocess_geometry(value, 480.0)
                with self.assertRaisesRegex(ValueError, "threshold must be a non-negative finite"):
                    face_detection.apply_nms([], value)

    def test_lifecycle_messages_identify_the_workflow_and_model(self) -> None:
        self.assertEqual(face_detection.starting_status(), "pyface1 face detection: starting")
        self.assertEqual(face_detection.stopped_status(), "pyface1 face detection demo stopped.")
        self.assertIn("/modules/@edge-toolkit/et-model-face1/video_cv.onnx", face_detection.model_log_message())


class FaceWorkflowTests(unittest.IsolatedAsyncioTestCase):
    async def test_detection_changes_are_published_and_rendering_continues_between_inferences(self) -> None:
        infer = AsyncMock(side_effect=[capture(has_face=True), capture(has_face=True), capture(has_face=False)])
        send, render, log, status = Mock(), Mock(), Mock(), Mock()
        sleep = AsyncMock()
        with (
            patch.object(face_detection, "FACE_MAX_INFERENCES", 3),
            patch.object(face_detection, "FACE_INFERENCE_INTERVAL_MS", 100),
            patch.object(face_detection.time, "monotonic", return_value=0.0),
        ):
            await face_detection.run(
                "input", ["loc", "conf", "landm"], infer, send, render, sleep, log, status, lambda: False
            )
        self.assertEqual(infer.await_count, 3)
        events = [json.loads(call.args[0])["event"] for call in send.call_args_list]
        self.assertEqual([event["data"]["changed"] for event in events], [True, False, True])
        self.assertEqual([event["data"]["detected_class"] for event in events], ["face", "face", "no_detection"])
        self.assertTrue(all(event["type"] == "et.face_detection.inference" for event in events))
        self.assertEqual([call.args[0] for call in sleep.await_args_list], [60, 40] * 3)
        self.assertEqual(render.call_count, 9)
        self.assertEqual(json.loads(render.call_args.args[0]), [])
        self.assertTrue(any("best box:" in call.args[0] for call in status.call_args_list))
        status.assert_called_with(face_detection.stopped_status())
        log.assert_called_once_with("workflow finished automatically after 3 inferences")

    async def test_runtime_limit_stops_before_another_inference(self) -> None:
        infer, sleep = AsyncMock(), AsyncMock()
        send, render, log, status = Mock(), Mock(), Mock(), Mock()
        with patch.object(face_detection.time, "monotonic", side_effect=[0.0, 30.0, 30.0]):
            await face_detection.run("input", [], infer, send, render, sleep, log, status, lambda: False)
        infer.assert_not_awaited()
        send.assert_not_called()
        sleep.assert_not_awaited()
        log.assert_called_once_with("workflow finished automatically after 30 seconds")
        status.assert_called_with(face_detection.stopped_status())
        self.assertEqual(render.call_count, 0)
