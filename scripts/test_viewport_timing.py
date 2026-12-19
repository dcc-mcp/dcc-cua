"""Offline boundary checks for viewport timing reports."""

import unittest

from viewport_timing import following, region_match, viewport_cadence


class ViewportTimingTests(unittest.TestCase):
    def test_partial_dirty_area_and_exclusive_edges(self):
        box = (120, 171, 599, 630)
        self.assertTrue(region_match(119, 170, 2, 2, box))
        self.assertFalse(region_match(0, 0, 921, 24, box))
        self.assertFalse(region_match(599, 230, 60, 50, box))
        self.assertFalse(region_match(120, 630, 1, 1, box))
        self.assertFalse(region_match(160, 175, 0, 1, box))

    def test_cadence_counts_revisits_but_not_adjacent_duplicates(self):
        holds = [dict(start_ms=0, end_ms=100, frames=3)]
        gestures = [dict(samples=[dict(position=[x, 0]) for x in (0, 1, 2, 0, 0)])]
        events = [dict(stroke=1, intersects=t != 25, tick=t) for t in (10, 20, 25)]
        intervals = [dict(sequence=i, clock_gap_ms=50, before_qpc=i * 10,
                          source_qpc=i * 10 + 10, wait_ms=20,
                          wait_start_to_source_ms=10) for i in (1, 2)]
        pools = {1: dict(dequeued=2), 2: dict(dequeued=1)}
        result = viewport_cadence(holds, intervals, events, pools, gestures, 30, 2)
        self.assertEqual(result["strokes"][0]["projected_cell_runs"], 3)
        self.assertEqual(result["strokes"][0]["physical_runs"], 4)
        self.assertEqual(result["no_update"], 1)
        self.assertEqual(result["one_update"], 1)
        self.assertEqual(result["drained_multiple"], 1)

    def test_no_stroke_or_invalid_scale(self):
        self.assertIsNone(viewport_cadence([], [], [], {}, [], 30, 1)["viewport_updates_per_second"])
        with self.assertRaises(ValueError):
            viewport_cadence([], [], [], {}, [], 30, 0)

    def test_first_following_event_must_be_inside_the_hold(self):
        self.assertIsNone(following(1, [], 1000))
        self.assertIsNone(following(11, [10, 1010], 1000))
        self.assertEqual(following(10, [10, 1010], 1000), 0)
        self.assertEqual(following(10, [1, 1010], 1010), 0.1)


if __name__ == "__main__":
    unittest.main()
