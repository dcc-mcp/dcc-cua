"""Synthetic contract tests. Native acceptance is a separate Linux workflow."""

import copy
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))
import blender_dual_display as dual
from private_x11 import stop_owned
import test_blender_workflows as workflows
from blender_dual_display_worker import NativeWorker, verify_events, wait_pointer_events


BINDINGS = {worker: dict(provider="dcc-cua", runtime="fixture", pid=100 + index,
    hwnd=200, display=f":{index}", worker=worker) for index, worker in enumerate(dual.WORKERS)}


def phase(mode):
    return dict(mode=mode, workers=[dict(worker=worker, worker_pid=300 + index,
        target=BINDINGS[worker], started=100 + index * (200 if mode == "serial" else 1),
        ended=200 + index * (200 if mode == "serial" else 1), status="passed",
        objects=sorted(dual.expected_inventory(worker, 0))) for index, worker in enumerate(dual.WORKERS)])


class SaveFenceTests(unittest.TestCase):
    def test_save_waits_for_the_matching_document_before_snapshot(self):
        with tempfile.TemporaryDirectory() as directory:
            lane = Path(directory)
            worker = NativeWorker(None, BINDINGS["alpha"], lane)
            worker.shot = {"observation_id": "before"}
            worker.from_post = True
            order = []

            def send(method, params):
                order.append(method)
                if method == "execute_action":
                    self.assertFalse(params["capture_after"])
                    self.assertEqual(params["action"]["keys"], ["CTRL+S", "F5"])
                    return {"status": "succeeded", "result": {"delivery": {
                        "post_dispatch_validated": True, "key_sequence_timing": {"steps": 2}}}}
                self.assertEqual(method, "snapshot")
                return {"observation_id": "after", "observation": {
                    "process_id": worker.binding["pid"], "window_handle": worker.binding["hwnd"]}}

            def receipt(_):
                self.assertIsNone(worker.shot)
                order.append("receipt")
                return {"request": (lane / "request").read_text(encoding="utf-8"),
                        "pid": worker.binding["pid"],
                        "document": str(lane / ("old.blend" if len(order) == 2 else "manual.blend"))}

            (lane / "scene.json").touch()
            worker.call = send
            with mock.patch("blender_dual_display_worker.read_json", side_effect=receipt):
                worker.sequence(["CTRL+S"], save=True)
            self.assertEqual(order, ["execute_action", "receipt", "receipt", "snapshot"])
            self.assertEqual(worker.shot["observation_id"], "after")
            self.assertFalse(worker.from_post)


class SceneReadbackTests(unittest.TestCase):
    def setUp(self):
        self.directory = mock.MagicMock()
        self.scene = self.directory.__truediv__.return_value
        self.scene.is_file.return_value = True

    def test_access_denial_retries_until_native_predicate_is_verified(self):
        self.scene.read_text.side_effect = [
            PermissionError("sharing violation"),
            '{"ready": false}',
            '{"ready": true}',
        ]
        predicate = mock.Mock(side_effect=lambda state: state["ready"])
        with mock.patch.object(workflows.time, "monotonic", side_effect=[10, 10, 11, 12]), \
                mock.patch.object(workflows.time, "sleep") as sleep:
            result = workflows.wait_scene(self.directory, predicate)
        self.assertEqual(result, {"ready": True})
        self.assertEqual(predicate.call_count, 2)
        self.assertEqual(self.scene.read_text.call_count, 3)
        self.assertEqual(sleep.call_args_list, [mock.call(0.03), mock.call(0.03)])

    def test_persistent_access_denial_stops_at_original_deadline(self):
        failure = PermissionError("sharing violation")
        self.scene.read_text.side_effect = failure
        predicate = mock.Mock()
        with mock.patch.object(workflows.time, "monotonic", side_effect=[10, 10, 18]), \
                mock.patch.object(workflows.time, "sleep") as sleep:
            with self.assertRaisesRegex(RuntimeError, "did not confirm") as caught:
                workflows.wait_scene(self.directory, predicate)
        self.assertIs(caught.exception.__cause__, failure)
        self.scene.read_text.assert_called_once_with(encoding="utf-8")
        predicate.assert_not_called()
        sleep.assert_called_once_with(0.03)

    def test_recovered_read_does_not_accept_unverified_native_state(self):
        self.scene.read_text.side_effect = [PermissionError(), '{"ready": false}']
        predicate = mock.Mock(return_value=False)
        with mock.patch.object(workflows.time, "monotonic", side_effect=[10, 10, 11, 18]), \
                mock.patch.object(workflows.time, "sleep"):
            with self.assertRaisesRegex(RuntimeError, "did not confirm") as caught:
                workflows.wait_scene(self.directory, predicate)
        self.assertIsNone(caught.exception.__cause__)
        predicate.assert_called_once_with({"ready": False})

    def test_other_read_failures_are_not_retried(self):
        for failure in (FileNotFoundError(), OSError("disk error")):
            with self.subTest(failure=type(failure).__name__):
                self.scene.read_text.side_effect = failure
                with mock.patch.object(workflows.time, "monotonic", return_value=10), \
                        mock.patch.object(workflows.time, "sleep") as sleep:
                    with self.assertRaises(type(failure)):
                        workflows.wait_scene(self.directory, mock.Mock())
                sleep.assert_not_called()


class ContractTests(unittest.TestCase):
    def test_worker_exit_and_deadline_have_distinct_failures(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "serial3-alpha.done"
            process = mock.Mock()
            process.poll.return_value = 7
            with self.assertRaisesRegex(RuntimeError, "exited with code 7"):
                dual.wait_file(path, [process])
            process.poll.return_value = None
            with self.assertRaisesRegex(RuntimeError, "Timed out waiting"):
                dual.wait_file(path, [process], timeout=0)
            path.touch()
            process.poll.return_value = 7
            dual.wait_file(path, [process])

    def test_phase_failure_retains_pre_cleanup_codes_and_safe_traceback(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            diagnostics = root / "export"
            processes = {worker: mock.Mock() for worker in dual.WORKERS}
            processes["alpha"].poll.return_value = 7
            processes["bravo"].poll.return_value = None

            def fail(stack, root, binary, bindings, phase, mode, index, workers):
                workers.update(processes)
                for worker in workers:
                    lane = root / worker
                    lane.mkdir()
                    (lane / (phase + ".log")).write_text(
                        'private payload and arbitrary credentials\n'
                        '  File "/private/checkout/scripts/blender_dual_display_worker.py", '
                        'line 165, in modeling\n'
                        '    raise RuntimeError(private_payload)\n'
                        'RuntimeError: private payload and credentials\n')
                    stack.callback(lambda p=workers[worker]:
                                   setattr(p.poll, "return_value", -15))
                raise RuntimeError("original failure")

            with mock.patch.object(dual, "execute_phase", side_effect=fail):
                with self.assertRaisesRegex(RuntimeError, "original failure"):
                    dual.run_phase(root, None, BINDINGS, "serial3", "serial", 3,
                                   diagnostics)
            receipt = dual.read_json(diagnostics / "serial3.json")
            alpha = receipt["workers"]["alpha"]
            self.assertEqual(alpha["observed_exit_code"], 7)
            self.assertIsNone(receipt["workers"]["bravo"]["observed_exit_code"])
            self.assertEqual(alpha["final_exit_code"], -15)
            self.assertEqual(alpha["log"]["lines"], [
                "blender_dual_display_worker.py:165", "RuntimeError"])
            self.assertNotIn("private", (diagnostics / "serial3.json").read_text())
            self.assertNotIn("credentials", (diagnostics / "serial3.json").read_text())

    def test_diagnostics_are_bounded_and_missing_logs_are_explicit(self):
        with tempfile.TemporaryDirectory() as directory:
            log = Path(directory) / "worker.log"
            self.assertEqual(dual.traceback_summary(log)["status"], "unavailable")
            log.write_text("RuntimeError: ignored payload\n" * 2000)
            report = dual.traceback_summary(log)
            self.assertEqual(report["status"], "available")
            self.assertEqual(report["lines"], ["RuntimeError"] * 40)

    def test_traceback_summary_keeps_builtin_baseexception_names(self):
        with tempfile.TemporaryDirectory() as directory:
            log = Path(directory) / "worker.log"
            log.write_text(
                "private payload\n"
                "KeyboardInterrupt\n"
                "ValueError: private message\n"
                "NotAPythonException\n")
            lines = dual.traceback_summary(log)["lines"]
            self.assertEqual(lines, ["KeyboardInterrupt", "ValueError"])
            self.assertNotIn("private", " ".join(lines))

    def test_diagnostics_path_never_collides_with_output_file(self):
        self.assertEqual(
            dual.diagnostics_path(Path("result.json")), Path("result.diagnostics"))
        self.assertEqual(
            dual.diagnostics_path(Path("result.diagnostics")),
            Path("result.diagnostics.diagnostics"))

    def test_export_failure_does_not_mask_the_original_phase_error(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            diagnostics = root / "export"
            diagnostics.write_text("occupied")  # mkdir will raise FileExistsError

            def fail(stack, root, binary, bindings, phase, mode, index, workers):
                raise RuntimeError("original failure")

            stderr = mock.MagicMock()
            with mock.patch.object(dual, "execute_phase", side_effect=fail), \
                    mock.patch.object(dual.sys, "stderr", stderr):
                with self.assertRaisesRegex(RuntimeError, "original failure"):
                    dual.run_phase(root, None, BINDINGS, "serial3", "serial", 3,
                                   diagnostics)
            printed = "".join(call.args[0] for call in stderr.write.call_args_list)
            self.assertIn("FileExistsError", printed)
            self.assertNotIn("occupied", printed)

    def test_export_failure_propagates_after_a_successful_phase(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            diagnostics = root / "export"
            diagnostics.write_text("occupied")

            with mock.patch.object(dual, "execute_phase", return_value={"ok": True}):
                with self.assertRaises(FileExistsError):
                    dual.run_phase(root, None, BINDINGS, "serial3", "serial", 3,
                                   diagnostics)

    def test_real_child_exit_exports_diagnostics_and_stops_waiting_peer(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            children = []
            for worker in dual.WORKERS:
                (root / worker).mkdir()
                dual.write_json(root / worker / "environment.json", {})

            def child(stack, command, env, log):
                lane = Path(env["DCC_CUA_DUAL_LANE"])
                script = (
                    "import pathlib,sys,time; "
                    "signal=pathlib.Path(sys.argv[1]); "
                    "signal.with_suffix('.ready').touch(); "
                    "exec(\"while not signal.with_suffix('.go').exists(): time.sleep(.01)\"); "
                    "sys.exit(7)"
                )
                process = dual.subprocess.Popen(
                    [sys.executable, "-c", script, str(root / ("serial3-" + lane.name))],
                    stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
                children.append(process)
                stack.callback(stop_owned, process)
                return process

            with mock.patch.object(dual, "owned_process", side_effect=child):
                with self.assertRaisesRegex(RuntimeError, "code 7 before serial3-alpha.done"):
                    dual.run_phase(root, None, BINDINGS, "serial3", "serial", 3,
                                   root / "export")
            self.assertTrue(all(process.poll() is not None for process in children))
            receipt = dual.read_json(root / "export/serial3.json")["workers"]
            self.assertEqual(receipt["alpha"]["observed_exit_code"], 7)
            self.assertIsNone(receipt["bravo"]["observed_exit_code"])
            self.assertIsNotNone(receipt["bravo"]["final_exit_code"])

    def test_displayfd_reader_consumes_fragmented_number_and_newline(self):
        chunks = iter([b"1", b"2", b"\n"])
        number = dual.read_displayfd_line(
            3, 12, time.monotonic() + 1,
            wait=lambda remaining: True,
            read_chunk=lambda: next(chunks))
        self.assertEqual(number, "12")

    def test_displayfd_reader_rejects_incomplete_mismatched_or_trailing_replies(self):
        for chunks in ([b"12", b""], [b"13\n"], [b"12\nmore"],
                       [b"12\r\n"], [b"not-decimal\n"]):
            with self.subTest(chunks=chunks):
                parts = iter(chunks)
                with self.assertRaises(RuntimeError):
                    dual.read_displayfd_line(
                        3, 12, time.monotonic() + 1,
                        wait=lambda remaining: True,
                        read_chunk=lambda: next(parts))

    def test_displayfd_reader_uses_an_absolute_deadline(self):
        observed = []

        def wait(remaining):
            observed.append(remaining)
            return len(observed) < 2

        with mock.patch.object(dual.time, "monotonic", side_effect=[8.0, 9.0]):
            with self.assertRaisesRegex(RuntimeError, "timed out"):
                dual.read_displayfd_line(
                    3, 12, 10.0, wait=wait, read_chunk=lambda: b"12")
        self.assertEqual(observed, [2.0, 1.0])

    @unittest.skipUnless(sys.platform.startswith("linux"), "requires Linux X11 displayfd")
    def test_real_displayfd_pipe_survives_fragmented_number_and_newline(self):
        read_fd, write_fd = os.pipe()

        def publish():
            try:
                os.write(write_fd, b"4")
                time.sleep(0.02)
                os.write(write_fd, b"2")
                time.sleep(0.02)
                os.write(write_fd, b"\n")
            finally:
                os.close(write_fd)

        writer = threading.Thread(target=publish)
        writer.start()
        try:
            number = dual.read_displayfd_line(read_fd, 42, time.monotonic() + 2)
        finally:
            writer.join()
            os.close(read_fd)
        self.assertEqual(number, "42")

    def test_binding_requires_exact_process_window_display(self):
        for field, value in (("pid", 0), ("hwnd", 0), ("display", ""), ("runtime", ""),
                             ("provider", "other")):
            bad = dict(BINDINGS["alpha"], **{field: value})
            with self.subTest(field=field), self.assertRaises(RuntimeError):
                dual.validate_binding(bad, BINDINGS["alpha"])

    def test_same_display_dispatch_is_fifo(self):
        bindings = copy.deepcopy(BINDINGS)
        bindings["bravo"]["display"] = bindings["alpha"]["display"]
        events = []
        dual.dispatch_workers(dual.WORKERS, bindings, "parallel",
                              lambda w: events.append(("release", w)),
                              lambda w: events.append(("completed", w)))
        self.assertEqual(events, [("release", "alpha"), ("completed", "alpha"),
                                  ("release", "bravo"), ("completed", "bravo")])

    def test_separate_displays_release_before_waiting(self):
        events = []
        dual.dispatch_workers(dual.WORKERS, BINDINGS, "parallel",
                              lambda w: events.append(("release", w)),
                              lambda w: events.append(("completed", w)))
        self.assertEqual(events[:2], [("release", "alpha"), ("release", "bravo")])

    def test_serial_control_queues_separate_displays(self):
        events = []
        dual.dispatch_workers(dual.WORKERS, BINDINGS, "serial",
                              lambda w: events.append("release"), lambda w: events.append("completed"))
        self.assertEqual(events, ["release", "completed", "release", "completed"])

    def test_measured_intervals_and_inventory(self):
        self.assertGreater(dual.validate_phase(phase("parallel"), BINDINGS, 0), 0)
        self.assertEqual(dual.validate_phase(phase("serial"), BINDINGS, 0), 0)
        bad = phase("parallel")
        bad["workers"][0]["objects"].pop()
        with self.assertRaises(RuntimeError):
            dual.validate_phase(bad, BINDINGS, 0)

    def test_no_parallel_pass_without_overlap(self):
        bad = phase("serial")
        bad["mode"] = "parallel"
        with self.assertRaises(RuntimeError):
            dual.validate_phase(bad, BINDINGS, 0)

    def test_same_display_overlap_rejected(self):
        same = copy.deepcopy(BINDINGS)
        same["bravo"]["display"] = same["alpha"]["display"]
        bad = phase("parallel")
        bad["workers"][1]["target"] = same["bravo"]
        with self.assertRaises(RuntimeError):
            dual.validate_phase(bad, same, 0)

    def test_pointer_requires_down_held_motion_up(self):
        events = [dict(event="down", held=True, t_ns=1), dict(event="move", held=True, t_ns=2),
                  dict(event="up", held=False, t_ns=3)]
        self.assertEqual(verify_events(events, "drag")["held_interval"], dict(started=1, ended=3))
        for bad in (events[:2], events[1:], [events[0], events[2]]):
            with self.assertRaises(RuntimeError):
                verify_events(bad, "drag")

    def test_pointer_waits_for_delayed_application_events(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "events.jsonl"

            def publish():
                time.sleep(0.03)
                path.write_text('{"event":"down","held":true,"t_ns":1}\n')
                time.sleep(0.03)
                with path.open("a") as stream:
                    stream.write('{"event":"move","held":true,"t_ns":2}\n')
                    stream.write('{"event":"up","held":false,"t_ns":3}\n')

            writer = threading.Thread(target=publish)
            writer.start()
            try:
                receipt, count = wait_pointer_events(path, 0, "drag", timeout=1)
            finally:
                writer.join()
            self.assertEqual(count, 3)
            self.assertEqual(receipt["held_interval"], dict(started=1, ended=3))
            with self.assertRaises(RuntimeError):
                wait_pointer_events(path, count, "drag", timeout=0.02)

    def test_planned_native_chords_are_integer_and_bounded(self):
        for worker in dual.WORKERS:
            for part in range(3):
                keys = dual.form_keys(worker, 0, part)
                self.assertLess(len(keys), 64)
                self.assertEqual(keys.count("F6"), 1)
                self.assertNotIn(".", keys)


if __name__ == "__main__":
    unittest.main()
