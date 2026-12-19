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


class VerifierCaptureTests(unittest.TestCase):
    def setUp(self):
        self.context = {"provider": "dcc-cua", "runtime_version": "fixture", "task_id": "task-1",
                        "target": {"process_id": 100, "window_handle": 200}}
        self.steps = [{"action": "move"}, {"action": "click"}, {"action": "drag"}]
        self.journal = []
        self.actions = []
        self.captures = []
        self.overrides = {}

    def snapshot(self, token):
        return {"type": "snapshot", "task_context": self.context, "observation_id": token,
                "observation": dict(self.context["target"], observation_id=token)}

    def call(self, method, params):
        if method == "snapshot":
            self.captures.append("verifier")
            return self.snapshot(f"read-{len(self.actions)}")
        self.assertEqual(method, "execute_action")
        self.actions.append(params["observation_id"])
        result = {"type": "action_completed", "task_context": self.context, "status": "succeeded",
                  "success": True, "observation_required": not params["capture_after"]}
        if params["capture_after"]:
            self.captures.append("host")
            result["post_snapshot"] = self.snapshot(f"post-{len(self.actions)}")
        result.update(self.overrides)
        return result

    def verify(self, step, receipt):
        return WindowReadback(step["action"], self.call("snapshot", {}))

    def sequence(self, verify, *, capture_final=True, **options):
        return window_sequence(self.call, (100, 200), self.snapshot("before"), self.steps,
                               self.journal, verify, capture_final=capture_final, **options)

    def test_default_retains_host_capture_for_existing_verifiers(self):
        self.sequence(self.verify)
        self.assertEqual(self.captures, ["host", "verifier"] * 3)

    def test_verifier_supplies_the_only_capture_and_next_action_evidence(self):
        final = self.sequence(self.verify, verifier_captures=True)
        self.assertEqual(self.captures, ["verifier"] * 3)
        self.assertEqual(self.actions, ["before", "read-1", "read-2"])
        self.assertEqual(final["observation_id"], "read-3")
        self.assertEqual([entry["readback"] for entry in self.journal], ["move", "click", "drag"])

    def test_verifier_required_before_input(self):
        with self.assertRaises(ValueError):
            self.sequence(None, verifier_captures=True)
        with self.assertRaises(ValueError):
            self.sequence(self.verify, verifier_captures="false")
        self.context.pop("task_id")
        with self.assertRaises(RuntimeError):
            self.sequence(self.verify, verifier_captures=True)
        self.assertEqual(self.actions, [])

    def test_unconfirmed_delivery_never_reaches_verifier(self):
        for changes in (
            {"status": "pending"}, {"success": False, "error": "permission_denied"},
            {"completion_unknown": True}, {"completion": "unknown"}, {"action_attempted": False},
            {"input_sent": "not_sent"}, {"input_sent": "unknown"},
            {"task_context": dict(self.context, task_id="another")},
            {"post_snapshot": {"success": False, "code": "user_interrupted"}},
        ):
            with self.subTest(changes=changes):
                self.actions.clear()
                self.journal.clear()
                self.overrides = changes
                with self.assertRaises(RuntimeError):
                    self.sequence(self.verify, verifier_captures=True)
                self.assertEqual(self.actions, ["before"])
                self.assertEqual(self.captures, [])
                self.assertEqual(self.journal[0]["status"], "dispatch_unconfirmed")

    def test_untrusted_readback_stops_without_recovery_or_replay(self):
        fresh = self.snapshot("fresh")
        for changed in (
            None, self.snapshot("before"), dict(fresh, success=False), dict(fresh, status="pending"),
            dict(fresh, observation_id="unrelated"),
            dict(fresh, observation=dict(fresh["observation"], process_id=101)),
            dict(fresh, observation=dict(fresh["observation"], window_handle=201)),
            dict(fresh, task_context=dict(self.context, provider="another")),
            dict(fresh, task_context=dict(self.context, task_id="another")),
            dict(fresh, task_context=dict(self.context, runtime_version="another")),
        ):
            with self.subTest(changed=changed):
                self.actions.clear()
                self.journal.clear()
                with self.assertRaises(RuntimeError):
                    self.sequence(lambda *_: WindowReadback("ok", changed) if changed else "ok",
                                  verifier_captures=True)
                self.assertEqual(self.actions, ["before"])
                self.assertEqual(self.captures, [])
                self.assertEqual(self.journal[0]["status"], "verification_failed")
                self.assertEqual(self.journal[0]["delivery_status"], "succeeded")

    def test_terminal_readback_cannot_reuse_an_earlier_observation(self):
        def verify(step, receipt):
            if step["action"] == "drag":
                return WindowReadback("stale", self.snapshot("read-1"))
            return self.verify(step, receipt)

        with self.assertRaisesRegex(RuntimeError, "fresh snapshot"):
            self.sequence(verify, verifier_captures=True, capture_final=False)
        self.assertEqual(self.actions, ["before", "read-1", "read-2"])
        self.assertEqual(self.journal[-1]["status"], "verification_failed")

    def test_refused_readback_never_repeats_input(self):
        for reason in ("user_interrupted", "permission_denied"):
            with self.subTest(reason=reason):
                self.actions.clear()
                self.journal.clear()

                def refused(*_):
                    raise RuntimeError(reason)

                with self.assertRaisesRegex(RuntimeError, reason):
                    self.sequence(refused, verifier_captures=True)
                self.assertEqual(self.actions, ["before"])
                self.assertEqual(self.captures, [])
                self.assertEqual(self.journal[0]["status"], "verification_failed")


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
