"""Check recovery after a delivered action loses its post-action observation."""
from pathlib import Path
import json
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "skills/cua-cli/scripts"))
sys.path.insert(0, str(Path(__file__).resolve().parent))
from action_sequence import WindowReadback, timed_trajectory_chunk, window_sequence
from test_blender_workflows import checked_result


class WorkflowFailureDiagnosticsTests(unittest.TestCase):
    def test_native_blocker_is_reported_without_window_content(self):
        report = {}
        message = ("Computer Use failed: macOS window is covered by another on-screen surface "
                   "(window 43, layer 20, system_dock 1, center_hit -1)")
        response = {"isError": True, "content": [{"type": "text", "text": json.dumps({
            "code": "backend_unavailable", "message": message,
            "details": {"action_attempted": True, "input_sent": "unknown", "completion": "unknown"},
        })}]}
        with self.assertRaisesRegex(RuntimeError, "macOS window is covered"):
            checked_result(response, "execute_action", report)
        self.assertEqual(report["tool_failure"], {
            "method": "execute_action", "code": "backend_unavailable",
            "reason": "macOS window is covered by another on-screen surface",
            "native_input_blocker": {"window": 43, "layer": 20, "system_dock": 1, "center_hit": -1},
            "action_attempted": True, "input_sent": "unknown", "completion": "unknown",
        })

    def test_unknown_or_content_bearing_blocker_is_not_published(self):
        for message in (
            "private window title (window 43, layer 20, system_dock 1, center_hit -1)",
            "macOS window is covered by another on-screen surface (window 43, layer 20, "
            "system_dock 1, center_hit -1) private content",
        ):
            with self.subTest(message=message):
                report = {}
                response = {"isError": True, "content": [{"type": "text", "text": json.dumps({
                    "code": "backend_unavailable", "message": message,
                })}]}
                with self.assertRaises(RuntimeError):
                    checked_result(response, "execute_action", report)
                self.assertIsNone(report["tool_failure"]["reason"])
                self.assertNotIn("native_input_blocker", report["tool_failure"])


class ObservationRecoveryTests(unittest.TestCase):
    def test_followup_uses_verified_final_capture(self):
        def snapshot(number):
            return {"observation_id": str(number), "observation": {"process_id": 1, "window_handle": 2}}

        requests = []

        def call(method, params):
            self.assertEqual(method, "execute_action")
            requests.append((params["observation_id"], params["capture_after"]))
            return {"status": "succeeded", "post_snapshot": snapshot(len(requests))}

        initial = snapshot(0)
        journal = []
        boundary = window_sequence(call, (1, 2), initial, [{"action": "move"}], journal, capture_final=True)
        self.assertIsNone(window_sequence(call, (1, 2), boundary, [{"action": "click"}], journal))
        self.assertEqual(requests, [("0", True), ("1", False)])
        self.assertEqual([entry["step"] for entry in journal], [1, 2])

    def test_final_capture_rejects_changed_target_after_delivery(self):
        initial = {"observation_id": "before", "observation": {"process_id": 1, "window_handle": 2}}
        changed = {"observation_id": "after", "observation": {"process_id": 3, "window_handle": 2}}
        journal = []
        with self.assertRaisesRegex(RuntimeError, "target changed"):
            window_sequence(lambda *_: {"status": "succeeded", "post_snapshot": changed},
                            (1, 2), initial, [{"action": "click"}], journal, capture_final=True)
        self.assertEqual(journal[0]["delivery_status"], "succeeded")
        self.assertEqual(journal[0]["status"], "observation_failed")

    def test_verifier_snapshot_supersedes_the_action_capture(self):
        def snapshot(token):
            return {"observation_id": token, "observation": {"process_id": 1, "window_handle": 2}}

        def call(method, params):
            if method == "snapshot":
                return snapshot("verified")
            return {"status": "succeeded", "post_snapshot": snapshot("dispatched")}

        journal = []
        result = window_sequence(call, (1, 2), snapshot("initial"), [{"action": "click"}], journal,
                                 lambda *_: WindowReadback("selected", call("snapshot", {})), capture_final=True)
        self.assertEqual(result["observation_id"], "verified")
        self.assertEqual(journal[0]["readback"], "selected")

    def test_failed_recovery_preserves_delivery_and_stops_before_next_action(self):
        observation = {"observation_id": "before", "observation": {"process_id": 1, "window_handle": 2}}
        calls, journal = [], []

        def call(method, params):
            calls.append(method)
            if method == "snapshot":
                raise RuntimeError("target unavailable")
            self.assertEqual(params["observation_id"], "before")
            return {"status": "succeeded", "observation_required": True,
                    "post_snapshot": {"success": False, "action_was_executed": True}}

        with self.assertRaisesRegex(RuntimeError, "target unavailable"):
            window_sequence(call, (1, 2), observation, [{"action": "click"}, {"action": "drag"}], journal)
        self.assertEqual(calls, ["execute_action", "snapshot"])
        self.assertEqual(len(journal), 1)
        self.assertEqual(journal[0]["delivery_status"], "succeeded")
        self.assertEqual(journal[0]["status"], "observation_failed")


class TimedTrajectoryChunkTests(unittest.TestCase):
    def test_valid_six_slice_orbit_chunk_matches_protocol_bounds(self):
        chunk = timed_trajectory_chunk(
            "obs-orbit-1",
            [{"duration_ms": 33, "dx": 18, "dy": -6, "held_keys": ["ALT"], "mouse_buttons": ["middle"]}] * 6,
        )
        self.assertEqual(chunk["mode"], "trajectory")
        self.assertEqual(chunk["total_duration_ms"], 198)
        self.assertTrue(chunk["interruptible"])

    def test_rejects_excessive_duration_and_invalid_buttons(self):
        with self.assertRaisesRegex(ValueError, "exceeds 500ms"):
            timed_trajectory_chunk("obs-1", [{"duration_ms": 100}] * 6)
        with self.assertRaisesRegex(ValueError, "mouse_buttons"):
            timed_trajectory_chunk("obs-1", [{"duration_ms": 33, "mouse_buttons": ["side"]}])
