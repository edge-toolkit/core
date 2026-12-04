import json
import unittest
from collections.abc import Generator
from contextlib import contextmanager
from unittest.mock import AsyncMock, call, patch

from pydemo1 import (
    config,
    eye_capture_error_json,
    eye_capture_stored_json,
    process_eye_capture,
    process_speech_capture,
    reset_eye_capture,
    run,
)
from pydemo1.demo import POLL_INTERVAL_MS, WS_CONNECT_TIMEOUT_MS, EyeCaptureProcessor


@contextmanager
def detected_eye_processor(timestamps: list[float]) -> Generator[EyeCaptureProcessor]:
    with patch("pydemo1.demo.time.monotonic", side_effect=timestamps):
        processor = EyeCaptureProcessor()
        analysis = processor.window.analyze()
        analysis["misalignment"]["detected"] = True
        with patch.object(processor.window, "analyze", return_value=analysis):
            yield processor


class FakePlatform:
    def __init__(self) -> None:
        self.state = "connecting"
        self.calls: list[str] = []
        self.cleaned = False
        self.stopped = False

    def set_loading_message(self, message: str) -> None:
        self.calls.append(message)

    async def connect_ws(self) -> None:
        self.calls.append("connect")

    def ws_state(self) -> str:
        return self.state

    @staticmethod
    def agent_id() -> str:
        return "fake-agent"

    async def load_models(self) -> None:
        self.calls.append("models")

    def show_demo(self) -> None:
        self.calls.append("show")

    async def capture(self) -> None:
        self.calls.append("capture")

    def should_stop(self) -> bool:
        return self.stopped

    def cleanup(self) -> None:
        self.cleaned = True

    async def sleep(self, _milliseconds: int) -> None:
        self.state = "connected"

    def log(self, message: str) -> None:
        self.calls.append(message)


class DemoTests(unittest.TestCase):
    def test_config_reuses_existing_module_assets(self) -> None:
        value = config()
        self.assertEqual(value["speech"]["capture_seconds"], 30)
        self.assertEqual(value["eye"]["model_path"], "/modules/@edge-toolkit/et-model-eye1/face_landmarker.task")
        self.assertEqual(value["speech"]["model_path"], "/modules/@edge-toolkit/et-model-speech1/speech1.onnx")

    def test_empty_eye_capture_has_no_detections(self) -> None:
        reset_eye_capture()
        result = process_eye_capture(json.dumps({"faces": [], "width": 1280, "height": 720}))
        self.assertEqual(result["face_count"], 0)
        self.assertEqual(result["eye_count"], 0)
        self.assertEqual(result["capture_count"], 0)
        self.assertIsNone(result["event_json"])
        payload = json.loads(result["results_json"])
        self.assertEqual(payload["faces"], [])
        self.assertIsNone(payload["analysis"])
        self.assertIsNone(payload["crop"])

    def test_speech_capture_reuses_speech_classifier(self) -> None:
        result = process_speech_capture([0.9] * 10, 48_000, 30.0)
        self.assertTrue(result["speech_detected"])
        self.assertAlmostEqual(result["confidence"], 0.9)
        event = json.loads(result["event_json"])["event"]
        self.assertEqual(event["type"], "et.speech_detection.inference")
        self.assertEqual(event["source"], "/modules/@edge-toolkit/et-ws-pydemo1")

    def test_consented_eye_capture_is_requested_on_periodic_interval(self) -> None:
        with patch("pydemo1.demo.time.monotonic", side_effect=[0.0, 5.1]):
            processor = EyeCaptureProcessor()
            result = processor.process({"faces": [], "width": 1280, "height": 720, "upload_consent": True})
        self.assertEqual(result["capture_count"], 1)
        event_json = result["event_json"]
        assert event_json is not None
        event = json.loads(event_json)["event"]
        self.assertEqual(event["type"], "et.eye_detection.inference")
        self.assertEqual(event["source"], "/modules/@edge-toolkit/et-ws-pydemo1")

    def test_eye_capture_error_reuses_pyeye1_event(self) -> None:
        event = json.loads(eye_capture_error_json("upload failed"))["event"]
        self.assertEqual(event["type"], "et.pyeye1.eye_capture_failed")
        self.assertEqual(event["source"], "/modules/@edge-toolkit/et-ws-pydemo1")

    def test_detection_capture_waits_for_consent_and_fires_once_per_episode(self) -> None:
        faces: list[list[float]] = []
        capture = {"faces": faces, "width": 1280, "height": 720, "upload_consent": False}
        with detected_eye_processor([0.0, 1.0, 2.0, 3.0]) as processor:
            without_consent = processor.process(capture)
            capture["upload_consent"] = True
            first_consented = processor.process(capture)
            repeated = processor.process(capture)
        self.assertEqual(without_consent["capture_count"], 0)
        self.assertEqual(first_consented["capture_count"], 1)
        self.assertEqual(repeated["capture_count"], 0)
        event_json = first_consented["event_json"]
        assert event_json is not None
        event = json.loads(event_json)["event"]
        self.assertTrue(event["data"]["analysis"]["misalignment"]["detected"])

    def test_detection_and_periodic_captures_are_additive(self) -> None:
        with detected_eye_processor([0.0, 5.1]) as processor:
            result = processor.process({"faces": [], "width": 1280, "height": 720, "upload_consent": True})
        self.assertEqual(result["capture_count"], 2)

    def test_eye_capture_stored_reuses_pyeye1_broadcast(self) -> None:
        broadcast = json.loads(eye_capture_stored_json("agent-1", "capture.png"))
        self.assertEqual(broadcast["type"], "et-broadcast-message")
        self.assertEqual(broadcast["message"]["kind"], "pyeye1_capture_stored")
        self.assertEqual(broadcast["message"]["url"], "/storage/agent-1/capture.png")


class DemoRunTests(unittest.IsolatedAsyncioTestCase):
    async def test_run_drives_workflow_and_always_cleans_up(self) -> None:
        platform = FakePlatform()
        await run(platform)
        self.assertIn("connect", platform.calls)
        self.assertIn("models", platform.calls)
        self.assertIn("show", platform.calls)
        self.assertIn("capture", platform.calls)
        self.assertTrue(platform.cleaned)

    async def test_cancellation_while_connecting_skips_models_and_cleans_up(self) -> None:
        platform = FakePlatform()
        platform.stopped = True
        with patch.object(platform, "sleep", new_callable=AsyncMock) as sleep:
            await run(platform)
        sleep.assert_not_awaited()
        self.assertEqual(platform.calls, ["Connecting to the local service...", "connect"])
        self.assertTrue(platform.cleaned)

    async def test_cancellation_after_connection_skips_models_and_cleans_up(self) -> None:
        platform = FakePlatform()
        platform.state = "connected"
        platform.stopped = True
        await run(platform)
        self.assertEqual(platform.calls, ["Connecting to the local service...", "connect"])
        self.assertTrue(platform.cleaned)

    async def test_cancellation_during_model_loading_skips_capture_and_cleans_up(self) -> None:
        platform = FakePlatform()

        async def cancel_during_loading() -> None:
            platform.calls.append("models")
            platform.stopped = True

        with patch.object(platform, "load_models", side_effect=cancel_during_loading) as load_models:
            await run(platform)
        load_models.assert_awaited_once()
        self.assertIn("models", platform.calls)
        self.assertNotIn("show", platform.calls)
        self.assertNotIn("capture", platform.calls)
        self.assertTrue(platform.cleaned)

    async def test_connection_timeout_stops_polling_and_cleans_up(self) -> None:
        platform = FakePlatform()
        with (
            patch.object(platform, "sleep", new_callable=AsyncMock) as sleep,
            self.assertRaisesRegex(RuntimeError, "^WebSocket connection timed out$"),
        ):
            await run(platform)
        expected_polls = WS_CONNECT_TIMEOUT_MS // POLL_INTERVAL_MS
        self.assertEqual(sleep.await_args_list, [call(POLL_INTERVAL_MS)] * expected_polls)
        self.assertNotIn("models", platform.calls)
        self.assertNotIn("capture", platform.calls)
        self.assertTrue(platform.cleaned)

    async def test_setup_failure_propagates_and_cleans_up(self) -> None:
        for operation in ("connect_ws", "load_models"):
            with self.subTest(operation=operation):
                platform = FakePlatform()
                with (
                    patch.object(platform, operation, side_effect=RuntimeError("setup failed")) as setup,
                    self.assertRaisesRegex(RuntimeError, "^setup failed$"),
                ):
                    await run(platform)
                setup.assert_awaited_once()
                self.assertNotIn("show", platform.calls)
                self.assertNotIn("capture", platform.calls)
                self.assertTrue(platform.cleaned)

    async def test_capture_failure_still_cleans_up(self) -> None:
        platform = FakePlatform()

        async def fail_capture() -> None:
            raise RuntimeError("capture failed")

        platform.capture = fail_capture  # type: ignore[method-assign]
        with self.assertRaisesRegex(RuntimeError, "capture failed"):
            await run(platform)
        self.assertTrue(platform.cleaned)


if __name__ == "__main__":
    unittest.main()
