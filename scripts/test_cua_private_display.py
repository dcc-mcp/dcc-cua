"""Private-display contracts. No X server, input, app or recorder is started."""
import json
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parent))
import cua_private_display as worker
from cua_window_task import Refusal, WindowTask, native_key, require_x11_delivery


class PrivateDisplayTests(unittest.TestCase):
    def test_no_host_desktop_or_bus_inheritance_and_no_resident_fallback(self):
        old = dict(DISPLAY=":42", XAUTHORITY="shared", WAYLAND_DISPLAY="wayland-1",
                   DBUS_SESSION_BUS_ADDRESS="host", DCC_MCP_CUA_BINARY="foreign",
                   SESSION_MANAGER="shared", DCC_CUA_ENDPOINT="resident")
        with patch.dict(os.environ, old):
            env = worker.isolated_environment(Path("/private"))
            self.assertFalse(set(old).intersection(env))
            env.update(DISPLAY=":91", XAUTHORITY="/private/private.xauth")
            task = Mock(binary="/approved/dcc-cua", local_environment=env,
                        default_route=False, diagnostics_dir=None)
            with patch("cua_window_task.shutil.which", return_value="/bin/dccmcp"):
                WindowTask._connect(task)
            cmd, child_env = task._open_transport.call_args.args
            self.assertEqual(cmd[-3:], ["mcp-server", "--via", "local"])
            self.assertEqual(child_env["DISPLAY"], ":91")
            self.assertEqual(child_env["DCC_MCP_CUA_BINARY"], "/approved/dcc-cua")
            self.assertEqual(os.environ["DISPLAY"], ":42")

    def test_plan_is_bounded_and_cannot_override_scope_or_transport(self):
        click = dict(action="click", x=10, y=30)
        for invalid in ([], [click] * 65, [dict(action="activate")],
                        [dict(action="type", text="sensitive")], [dict(click, x=True)],
                        [dict(click, x=float("nan"))], [dict(click, y=-1)],
                        [dict(click, delivery_mode="foreground")], [dict(click, target=88)],
                        [dict(action="drag", path=[dict(x=1, y=2)])],
                        [dict(action="key_sequence", keys=["A\nB"])]):
            with self.assertRaises(Refusal):
                worker.parse_plan(invalid)
        self.assertEqual(worker.parse_plan([click]), [click])

    def test_discovery_requires_a_unique_live_owned_window(self):
        app = Mock(pid=42)
        app.poll.return_value = None
        window = dict(pid=42, window_id=7, is_on_screen=True)
        with patch.object(worker.subprocess, "check_output") as lookup:
            lookup.return_value = json.dumps([window, dict(window, pid=9)])
            self.assertEqual(worker.discover({}, {"application": app}), 7)
            lookup.return_value = json.dumps([window, dict(window, window_id=8)])
            with self.assertRaisesRegex(Refusal, "ambiguous"):
                worker.discover({}, {"application": app})
            app.poll.return_value = 0
            with self.assertRaisesRegex(Refusal, "application_exited"):
                worker.discover({}, {"application": app})

    def test_stale_ack_cannot_unlock_reused_container_ids(self):
        with tempfile.TemporaryDirectory() as root, patch("builtins.print"):
            output = Path(root)
            (output / "continue").write_text("prior-run")
            with self.assertRaisesRegex(Refusal, "ack_mismatch"):
                worker.await_binding(output, dict(pid=79, hwnd=42), {})

    def test_new_instance_and_lost_window_proofs_are_detected(self):
        proof = dict(backend="x11-get-image-exact", window_lifecycle_subscription=True,
                     occlusion_checked=True, process_start_ticks=12)
        self.assertNotEqual(native_key(proof, "Linux"),
                            native_key(dict(proof, process_start_ticks=13), "Linux"))
        for field in ("process_start_ticks", "window_lifecycle_subscription", "occlusion_checked"):
            with self.assertRaises(Refusal):
                native_key(dict(proof, **{field: None}), "Linux")

    def test_input_requires_a_complete_exact_receipt(self):
        target = dict(process_id=42, window_handle=7)
        delivery = dict(delivery_completed=True, post_dispatch_validated=True)
        result = dict(success=True, route="x11_exact_window_events", target=target, delivery=delivery)
        require_x11_delivery(dict(status="succeeded", result=result), 42, 7)
        for change in (dict(success=False), dict(route="other"),
                       dict(target=dict(target, window_handle=8)),
                       dict(delivery=dict(delivery, post_dispatch_validated=False)),
                       dict(delivery=dict(delivery, delivery_completed=False))):
            with self.assertRaises(Refusal):
                require_x11_delivery(dict(status="succeeded", result=dict(result, **change)), 42, 7)

    def test_no_input_after_recorder_failure_or_outside_the_window(self):
        task = Mock(shape=[60, 40])
        task.frame.return_value = (dict(backend="x11-get-image-exact", rgb_sha256="start"), None)
        recorder = Mock()
        recorder.poll.return_value = None
        with patch.object(worker.time, "sleep"):
            with self.assertRaisesRegex(Refusal, "outside_bound_window"):
                worker.execute(task, [dict(action="click", x=60, y=2)], {"stagecut": recorder}, [])
            task.frame.assert_called_once_with()
            task.frame.reset_mock()
            recorder.poll.side_effect = [None, None, 1]
            with self.assertRaisesRegex(Refusal, "stagecut_exited"):
                worker.execute(task, [dict(action="click", x=4, y=2)], {"stagecut": recorder}, [])
            task.frame.assert_called_once_with()

    def test_recording_must_be_the_requested_silent_window(self):
        capture = dict(backend="x11", source=dict(kind="window", id="7"), frames=12,
                       observed_frames=8, audio_streams=0, stop_reason="interrupted")
        worker.verify_recording(capture, 7)
        for change in (dict(source=dict(kind="screen", id="7")),
                       dict(source=dict(kind="window", id="8")), dict(backend="wrong"),
                       dict(audio_streams=1), dict(observed_frames=0), dict(stop_reason="duration")):
            with self.assertRaises(Refusal):
                worker.verify_recording(dict(capture, **change), 7)
