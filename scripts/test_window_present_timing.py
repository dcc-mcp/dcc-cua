"""Offline checks for exact-window ETW clock correlation."""

import copy
import unittest

from correlate_window_present import clock_info, notify_latency, stage_times
from trace_window_present import bound_target


class PresentTiming(unittest.TestCase):
    def test_costs_belong_to_their_own_frame(self):
        before = {"pipeline": {"publication_validation_us": 5900}}
        now = {"pipeline": {"source_validation_us": 77456, "publication_validation_us": 0}}
        info = stage_times(before, now, 30000, 41000)
        self.assertEqual(info["previous_publication_validation_ms"], 5.9)
        self.assertIsNone(info["previous_source_validation_ms"])
        self.assertEqual(info["source_validation_ms"], 77.456)
        self.assertEqual(info["publication_validation_ms"], 0)
        self.assertEqual(info["wait_start_to_source_ms"], -1.1)

    def test_missing_costs_are_not_zero(self):
        info = stage_times({}, {}, 16000, 14000)
        self.assertIsNone(info["source_validation_ms"])
        self.assertEqual(info["wait_start_to_source_ms"], 0.2)

    def test_notified_wait_uses_qpc_ticks_only_inside_owner_wait(self):
        facts = {
            "wait_start_100ns": 1100,
            "notification_100ns": 1300,
            "owner_wake_100ns": 1900,
        }
        self.assertEqual(notify_latency(facts), 0.06)
        for hint in (1099, 1901, None):
            self.assertIsNone(notify_latency(dict(facts, notification_100ns=hint)))

    def test_no_notification_on_timeout_is_unknown(self):
        self.assertIsNone(
            notify_latency({"latest_callback_100ns": 34, "owner_wake_100ns": 99})
        )

    def test_trace_rejects_losses_and_bad_clocks(self):
        log = "frequency=10000000\nready 1000\nend 2000 rows=5 lost=0 buffers_lost=0 dropped=0 stop=0 consume=0"
        self.assertEqual(clock_info(log), (10000000, 1000, 2000))
        for old, new in (
            ("lost=0", "lost=2"),
            ("dropped=0", "dropped=1"),
            ("stop=0", "stop=5"),
            ("consume=0", "consume=1"),
            ("end 2000", "end 500"),
            ("10000000", "0"),
        ):
            with self.assertRaises(ValueError):
                clock_info(log.replace(old, new))

    def test_target_evidence_is_session_bound_and_preserves_native_integer(self):
        target = {"process_id": 123, "window_handle": 42}
        grant = {
            "task_id": "a",
            "provider": "dcc-cua",
            "status": "started",
            "target": target,
        }
        native = {
            "process_creation_time_100ns": 134420621831360956,
            "window_thread_id": 300,
        }
        obs = dict(
            **target,
            observation_id="verified",
            capture_provenance={"native_instance": native},
        )
        record = {
            "method": "snapshot",
            "data": {"task_context": copy.deepcopy(grant), "observation": obs},
        }
        self.assertEqual(
            bound_target(grant, record), (123, 42, 134420621831360956, 300)
        )
        for obj, key, bad in (
            (obs, "window_handle", 43),
            (obs, "process_id", 44),
            (grant, "task_id", "other"),
            (record, "method", "execute_action"),
            (grant, "status", "stopped"),
        ):
            good = obj[key]
            obj[key] = bad
            with self.assertRaises(ValueError):
                bound_target(grant, record)
            obj[key] = good


if __name__ == "__main__":
    unittest.main()
