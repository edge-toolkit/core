import json
import unittest
from unittest.mock import AsyncMock, Mock

from pyspeech1.speech_detection import (
    CHUNK_SIZE,
    SAMPLE_RATE,
    client_event_json,
    config,
    event_payload,
    model_log_message,
    run,
    starting_status,
    status_text,
    stopped_status,
    summarize_probabilities,
)


class SpeechDetectionTests(unittest.TestCase):
    def test_config_matches_speech1_inputs(self) -> None:
        self.assertEqual(config()["sample_rate"], 16_000)
        self.assertEqual(config()["chunk_size"], 512)
        self.assertEqual(config()["context_size"], 64)

    def test_config_loads_the_model_from_its_served_module(self) -> None:
        self.assertEqual(config()["model_path"], "/modules/@edge-toolkit/et-model-speech1/speech1.onnx")

    def test_silence_is_not_speech(self) -> None:
        result = summarize_probabilities([0.01] * 20)
        self.assertFalse(result["speech_detected"])
        self.assertEqual(result["speech_duration_ms"], 0)

    def test_sustained_speech_is_detected(self) -> None:
        result = summarize_probabilities([0.02] * 3 + [0.91] * 10 + [0.01] * 4)
        self.assertTrue(result["speech_detected"])
        self.assertGreaterEqual(result["speech_duration_ms"], 250)
        self.assertAlmostEqual(result["confidence"], 0.91)

    def test_short_noise_spike_is_rejected(self) -> None:
        result = summarize_probabilities([0.01] * 3 + [0.99] * 3 + [0.01] * 4)
        self.assertFalse(result["speech_detected"])

    def test_invalid_or_empty_output_is_rejected(self) -> None:
        with self.assertRaisesRegex(ValueError, "no probabilities"):
            summarize_probabilities([])
        with self.assertRaisesRegex(ValueError, "invalid"):
            summarize_probabilities([float("nan")])

    def test_event_uses_speech_detection_capability(self) -> None:
        summary = summarize_probabilities([0.9] * 10)
        payload = event_payload(summary, 48_000, 5.0)
        message = json.loads(client_event_json(payload))
        self.assertEqual(message["type"], "et-client-event")
        event = message["event"]
        self.assertEqual(event["specversion"], "1.0")
        self.assertEqual(event["type"], "et.speech_detection.inference")
        self.assertEqual(event["source"], "/modules/@edge-toolkit/et-ws-pyspeech1")
        self.assertEqual(event["data"]["label"], "speech")
        self.assertEqual(event["data"]["model_sample_rate"], SAMPLE_RATE)
        self.assertEqual(CHUNK_SIZE, 512)

    def test_hysteresis_keeps_uncertain_frames_inside_a_speech_segment(self) -> None:
        result = summarize_probabilities([0.9] * 4 + [0.1, 0.4] + [0.9] * 4 + [0.1] * 4)
        self.assertTrue(result["speech_detected"])
        self.assertEqual(result["speech_duration_ms"], 320)
        self.assertEqual(result["frame_count"], 14)
        self.assertAlmostEqual(result["speech_ratio"], 8 / 14)

    def test_probabilities_outside_the_unit_interval_are_rejected(self) -> None:
        for value in (-0.01, 1.01, float("inf"), float("-inf")):
            with self.subTest(value=value), self.assertRaisesRegex(ValueError, "invalid speech probability"):
                summarize_probabilities([value])

    def test_silence_event_and_status_report_no_speech(self) -> None:
        summary = summarize_probabilities([0.0] * 10)
        payload = event_payload(summary, 44_100.4, 1.23456)
        self.assertEqual(payload["label"], "no_speech")
        self.assertEqual(payload["source_sample_rate"], 44_100)
        self.assertEqual(payload["recorded_seconds"], 1.235)
        self.assertIn("NO SPEECH DETECTED", status_text(summary))
        self.assertIn("0 ms", status_text(summary))

    def test_lifecycle_messages_describe_capture_and_model(self) -> None:
        self.assertEqual(starting_status(), "pyspeech1 speech detection: recording for 30 seconds")
        self.assertEqual(stopped_status(), "pyspeech1 speech detection stopped.")
        self.assertIn("/modules/@edge-toolkit/et-model-speech1/speech1.onnx", model_log_message())


class SpeechWorkflowTests(unittest.IsolatedAsyncioTestCase):
    async def test_capture_is_classified_rendered_and_published(self) -> None:
        infer = AsyncMock(
            return_value={"probabilities": [0.9] * 10, "source_sample_rate": 48_000, "recorded_seconds": 0.32}
        )
        send, render, log, status = Mock(), Mock(), Mock(), Mock()
        await run(infer, send, render, log, status)
        infer.assert_awaited_once_with()
        render.assert_called_once_with(True, 0.9)
        self.assertIn("SPEECH DETECTED", status.call_args.args[0])
        event = json.loads(send.call_args.args[0])["event"]
        self.assertEqual(event["type"], "et.speech_detection.inference")
        self.assertEqual(event["data"]["speech_duration_ms"], 320)
        self.assertEqual(event["data"]["source_sample_rate"], 48_000)
        log.assert_called_once_with("speech_detected=True confidence=0.900")

    async def test_capture_failure_propagates_without_publishing_a_result(self) -> None:
        infer = AsyncMock(side_effect=RuntimeError("microphone denied"))
        send, render, log, status = Mock(), Mock(), Mock(), Mock()
        with self.assertRaisesRegex(RuntimeError, "microphone denied"):
            await run(infer, send, render, log, status)
        send.assert_not_called()
        render.assert_not_called()
        status.assert_not_called()
        log.assert_not_called()


if __name__ == "__main__":
    unittest.main()
