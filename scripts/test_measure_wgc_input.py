"""Coverage of clock rounding, old recordings, and actual GPU/pool evidence."""
import unittest
from measure_wgc_input import capture_intervals


def frame(tick, **facts):
    timing = dict(compositor_time_100ns=tick, **facts)
    return {"capture_provenance": {"wgc_timing": timing}}


class IntervalTests(unittest.TestCase):
    def test_rounding_and_boundaries_are_not_extra_compositor_stalls(self):
        result = capture_intervals(
            [frame(1_070_000), frame(2_069_999), frame(3_070_000)],
            [0, 107, 207, 307, 352],
        )
        self.assertEqual(result["gaps_at_least_100ms"], 3)
        self.assertEqual(result["internal_gaps_at_least_100ms"], 2)
        self.assertEqual(result["boundary_gaps_at_least_100ms"], 1)
        self.assertEqual(result["compositor_gaps_at_least_100ms"], 1)
        self.assertIsNone(result["pool"])
        self.assertIsNone(result["gpu_event_wait_samples"])

    def test_no_samples_is_one_missing_interval(self):
        empty = capture_intervals([], [0, 150])
        self.assertEqual(empty["boundary_gaps_at_least_100ms"], 1)
        self.assertEqual(empty["compositor_gaps_at_least_100ms"], 0)

    def test_pool_activity_is_not_recorded_fps(self):
        sample = frame(101,
            pool_stats=dict(dequeued=2, timeout_probes=4, recovered_on_timeout=True),
            source_timing=dict(gpu_event_wait_us=221))
        report = capture_intervals([sample], [0, 1, 2])
        self.assertEqual(report["pool"], dict(samples=1, timeout_probes=4, recovered=1, superseded=1))
        self.assertEqual(report["gpu_event_wait_samples"], 1)
        self.assertEqual(report["gaps_at_least_100ms"], 0)

    def test_backwards_clock_is_rejected(self):
        with self.assertRaises(ValueError):
            capture_intervals([frame(100), frame(90)], [0, 0, 0, 1])


if __name__ == "__main__":
    unittest.main()
