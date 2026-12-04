import unittest
from types import SimpleNamespace
from unittest.mock import AsyncMock, Mock, patch

import pydata1


class DataWorkflowTests(unittest.IsolatedAsyncioTestCase):
    async def test_round_trip_and_consent_gated_upload(self) -> None:
        for consent, fail_upload in ((False, False), (True, False), (True, True)):
            with self.subTest(consent=consent, fail_upload=fail_upload):
                put = AsyncMock(side_effect=[None, RuntimeError("upload failed")] if fail_upload else None)
                get = AsyncMock(
                    side_effect=lambda *_args, put=put, **_kwargs: SimpleNamespace(
                        content=put.await_args_list[-1].kwargs["body"].payload
                    )
                )
                sleep = AsyncMock()
                logs: list[str] = []
                statuses: list[str] = []
                client = AsyncMock()
                client.__aenter__.return_value = client
                with (
                    patch.object(pydata1.pyodide_http, "patch_all") as patch_http,
                    patch.object(pydata1, "Client", return_value=client) as constructor,
                    patch.object(pydata1.put_file, "asyncio_detailed", put),
                    patch.object(pydata1.get_file, "asyncio_detailed", get),
                ):
                    await pydata1.run(
                        "agent-1",
                        "https://example.test",
                        sleep,
                        logs.append,
                        statuses.append,
                        lambda consent=consent: consent,
                    )
                patch_http.assert_called_once_with()
                constructor.assert_called_with(base_url="https://example.test")
                self.assertEqual(put.await_count, 2 if consent else 1)
                first = put.await_args_list[0]
                self.assertEqual(first.args, ("agent-1", "test_data.txt"))
                self.assertTrue(first.kwargs["body"].payload.startswith(b"Hello from pydata1 at "))
                get.assert_awaited_once_with("agent-1", "test_data.txt", client=client)
                self.assertIn("pydata1: VERIFICATION SUCCESS - data matches!", statuses)
                if consent:
                    self.assertEqual(put.await_args_list[1].args, ("agent-1", "consent_test.txt"))
                    expected = "failed: upload failed" if fail_upload else "succeeded: consent_test.txt"
                    self.assertIn(f"pydata1: consent-gated upload {expected}", logs)
                else:
                    self.assertIn("pydata1: upload consent not granted, skipping consent-gated upload", logs)
                sleep.assert_awaited_once_with(2000)
                self.assertEqual(statuses[-1], "pydata1: workflow complete")
                self.assertEqual(client.__aexit__.await_count, 2 if consent else 1)

    async def test_mismatched_storage_content_fails_before_consent_upload(self) -> None:
        put = AsyncMock()
        get = AsyncMock(return_value=SimpleNamespace(content=b"corrupt data"))
        client = AsyncMock()
        sleep, consent = AsyncMock(), Mock(return_value=True)
        logs: list[str] = []
        statuses: list[str] = []
        with (
            patch.object(pydata1.pyodide_http, "patch_all"),
            patch.object(pydata1, "Client", return_value=client),
            patch.object(pydata1.put_file, "asyncio_detailed", put),
            patch.object(pydata1.get_file, "asyncio_detailed", get),
            self.assertRaisesRegex(RuntimeError, "^Data mismatch$"),
        ):
            await pydata1.run("agent-1", "https://example.test", sleep, logs.append, statuses.append, consent)
        self.assertEqual(put.await_count, 1)
        self.assertIn("VERIFICATION FAILURE", statuses[-1])
        self.assertIn("Got: corrupt data", statuses[-1])
        consent.assert_not_called()
        sleep.assert_not_awaited()
        client.__aexit__.assert_awaited_once()


if __name__ == "__main__":
    unittest.main()
