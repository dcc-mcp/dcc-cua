"""Synthetic contract tests. Native acceptance is a separate Linux workflow."""

import copy
import os
from pathlib import Path
import sys
import tempfile
import threading
import time
import unittest
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))
import blender_dual_display as dual
import test_blender_workflows as workflows
from blender_dual_display_worker import verify_events, wait_pointer_events


BINDINGS = {worker: dict(provider="dcc-cua", runtime="fixture", pid=100 + index,
    hwnd=200, display=f":{index}", worker=worker) for index, worker in enumerate(dual.WORKERS)}


def phase(mode):
    return dict(mode=mode, workers=[dict(worker=worker, worker_pid=300 + index,
        target=BINDINGS[worker], started=100 + index * (200 if mode == "serial" else 1),
        ended=200 + index * (200 if mode == "serial" else 1), status="passed",
        objects=sorted(dual.expected_inventory(worker, 0))) for index, worker in enumerate(dual.WORKERS)])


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
