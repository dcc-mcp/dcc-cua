"""Synthetic named-control evidence only. No application, Host or input."""

import sys
import unittest
from pathlib import Path
from unittest.mock import Mock

sys.path.insert(0, str(Path(__file__).resolve().parent))
from cua_reactive import Control, Step, check_controls


def snapshot():
    return {
        "type": "accessibility_snapshot",
        "target": {"process_id": 71, "window_handle": 403},
        "observation_id": "sample-observation",
        "accessibility_state_id": "sample-state",
        "root": {
            "projection": "control_names",
            "accessibility_available": True,
            "full_node_count": 3,
            "node_count": 1,
            "elements": [
                {"name": "Sample B", "role": "item", "enabled": True, "offscreen": False}
            ],
        },
    }


class NamedControlEvidenceTests(unittest.TestCase):
    def setUp(self):
        self.reply = snapshot()
        self.root = self.reply["root"]
        self.reader = Mock(task_id="sample", pid=71, hwnd=403)
        self.reader.call.return_value = {"structuredContent": self.reply}
        self.goals = (Control("Sample B", "item"),)

    def decision(self, nodes=4):
        return check_controls(self.reader, self.goals, nodes=nodes)["decision"]

    def test_unique_match_below_the_requested_limit(self):
        self.assertEqual(self.decision(), Step.VERIFY)
        self.reader.call.assert_called_once_with(
            "accessibility_snapshot",
            {"max_depth": 16, "max_nodes": 4},
            control_names=["Sample B"],
        )

    def test_budget_exhaustion_cannot_prove_uniqueness(self):
        # Only one row survives name projection. A second match might be
        # beyond the three nodes returned by the provider.
        self.assertEqual(self.decision(nodes=3), Step.REVIEW)
        self.reader.call.assert_called_once()

    def test_untrustworthy_counts_require_review(self):
        for count in (None, False, True, 0, -1, 2.5, "2", 5):
            with self.subTest(count=count):
                self.root["full_node_count"] = count
                self.assertEqual(self.decision(), Step.REVIEW)

    def test_truncation_requires_review_even_below_limit(self):
        self.root["truncated"] = True
        self.assertEqual(self.decision(), Step.REVIEW)

    def test_windows_requires_explicit_complete_traversal_before_projection(self):
        self.root["backend"] = "windows_uia"
        self.assertEqual(self.decision(), Step.REVIEW)
        for value in (True, 0, None, ""):
            with self.subTest(truncated=value):
                self.root["truncated"] = value
                self.assertEqual(self.decision(), Step.REVIEW)
        self.root["truncated"] = False
        self.assertEqual(self.decision(), Step.VERIFY)

    def test_missing_accessibility_or_projection_evidence(self):
        for field in ("accessibility_available", "projection", "full_node_count"):
            with self.subTest(field=field):
                self.reply["root"] = snapshot()["root"]
                del self.reply["root"][field]
                self.assertEqual(self.decision(), Step.REVIEW)

    def test_missing_snapshot_identity(self):
        for field in ("type", "observation_id", "accessibility_state_id"):
            with self.subTest(field=field):
                response = snapshot()
                del response[field]
                self.reader.call.return_value = {"structuredContent": response}
                self.assertEqual(self.decision(), Step.REVIEW)

    def test_unrelated_window_stops_without_retry(self):
        for field in ("process_id", "window_handle"):
            with self.subTest(field=field):
                self.reply["target"] = {**snapshot()["target"], field: 404}
                self.assertEqual(self.decision(), Step.STOP)
        self.assertEqual(self.reader.call.call_count, 2)

    def test_unbound_reader_stops_before_reading(self):
        self.reader.hwnd = 0
        self.assertEqual(self.decision(), Step.STOP)
        self.reader.call.assert_not_called()

    def test_invalid_budget_is_not_sent_to_the_provider(self):
        for value in (True, 0, 5001):
            with self.subTest(value=value), self.assertRaises(ValueError):
                self.decision(nodes=value)
        self.reader.call.assert_not_called()

    def test_malformed_window_identity_is_not_coerced(self):
        self.reply["target"]["process_id"] = 71.0
        self.assertEqual(self.decision(), Step.STOP)

    def test_inconsistent_projection_requires_review(self):
        for updates in (
            {"node_count": 2},
            {"node_count": True},
            {"diff": {}},
            {"degraded": True},
            {"elements": [None]},
        ):
            with self.subTest(updates=updates):
                self.reply["root"] = {**snapshot()["root"], **updates}
                self.assertEqual(self.decision(), Step.REVIEW)

    def test_ambiguous_or_disabled_controls_do_not_verify(self):
        self.root["elements"].append(dict(self.root["elements"][0]))
        self.root["node_count"] = 2
        self.assertEqual(self.decision(), Step.REVIEW)
        self.root["elements"].pop()
        self.root["node_count"] = 1
        self.root["elements"][0]["enabled"] = False
        self.assertEqual(self.decision(), Step.REVIEW)


if __name__ == "__main__":
    unittest.main()
