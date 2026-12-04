import json
import unittest

from pymath1 import fed_avg, run


class FedAvgTests(unittest.TestCase):
    def test_clients_are_weighted_by_their_sample_counts(self) -> None:
        weight, bias = fed_avg([[[1.0, 2.0]], [[2.0, 4.0], [3.0, 6.0], [4.0, 8.0]]], 1, 1, 0.1)
        self.assertAlmostEqual(weight, 3.0)
        self.assertAlmostEqual(bias, 1.0)

    def test_rounds_and_local_epochs_continue_from_the_previous_model(self) -> None:
        clients = [[[1.0, 2.0]]]
        self.assertEqual(fed_avg(clients, 2, 1, 0.125), (0.75, 0.75))
        self.assertEqual(fed_avg(clients, 1, 2, 0.125), (0.75, 0.75))

    def test_zero_rounds_epochs_or_learning_rate_leave_the_initial_model(self) -> None:
        for rounds, epochs, learning_rate in ((0, 1, 0.1), (1, 0, 0.1), (1, 1, 0.0)):
            with self.subTest(rounds=rounds, epochs=epochs, learning_rate=learning_rate):
                self.assertEqual(fed_avg([[[1.0, 2.0]]], rounds, epochs, learning_rate), (0.0, 0.0))

    def test_run_serializes_the_model_and_logs_the_agent_and_parameters(self) -> None:
        params = {"clients": [[[1.0, 2.0]]], "rounds": 2, "epochs": 1, "learning_rate": 0.125}
        logs: list[str] = []
        result = json.loads(run("agent-1", json.dumps(params), logs.append))
        self.assertEqual(result, {"module": "pymath1", "weight": 0.75, "bias": 0.75})
        self.assertIn("[pymath1] connected as agent-1", logs)
        self.assertIn("[pymath1] running FedAvg - 1 clients x 2 rounds x 1 local epochs", logs)
        self.assertIn("[pymath1] global model weight=0.75 bias=0.75", logs)

    def test_invalid_input_is_rejected(self) -> None:
        logs: list[str] = []
        with self.assertRaises(json.JSONDecodeError):
            run("agent-1", "invalid", logs.append)


if __name__ == "__main__":
    unittest.main()
