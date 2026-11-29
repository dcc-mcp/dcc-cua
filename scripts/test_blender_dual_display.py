"""Synthetic contract tests. Native acceptance is a separate Linux workflow."""

import copy
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parent))
import blender_dual_display as dual
from blender_dual_display_worker import verify_events


BINDINGS = {worker: dict(provider="dcc-cua", runtime="fixture", pid=100 + index,
    hwnd=200, display=f":{index}", worker=worker) for index, worker in enumerate(dual.WORKERS)}


def phase(mode):
    return dict(mode=mode, workers=[dict(worker=worker, worker_pid=300 + index,
        target=BINDINGS[worker], started=100 + index * (200 if mode == "serial" else 1),
        ended=200 + index * (200 if mode == "serial" else 1), status="passed",
        objects=sorted(dual.expected_inventory(worker, 0))) for index, worker in enumerate(dual.WORKERS)])


class ContractTests(unittest.TestCase):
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

    def test_planned_native_chords_are_integer_and_bounded(self):
        for worker in dual.WORKERS:
            for part in range(3):
                keys = dual.form_keys(worker, 0, part)
                self.assertLess(len(keys), 64)
                self.assertEqual(keys.count("F6"), 1)
                self.assertNotIn(".", keys)


if __name__ == "__main__":
    unittest.main()
