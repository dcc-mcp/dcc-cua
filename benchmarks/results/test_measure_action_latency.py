"""Synthetic MCP receipts and fixture logs only. No window or real input."""
import unittest
from unittest.mock import Mock

import measure_action_latency as bench
import click_fixture


PADS = [(i, 10) for i in range(1, 7)]


def receipt(index):
    return {
        "success": True,
        "post_snapshot": {"success": True, "observation_id": f"obs-{index}"},
        "completed_steps": 6,
        "results": [{"step_index": i, "success": True} for i in range(6)],
    }


class LatencyTests(unittest.TestCase):
    def test_activation_requires_the_exact_uncovered_foreground_window(self):
        ready = dict(process_id=44, window_handle=77, foreground=True, root_overlap=False)
        for change in ({"process_id": 45}, {"window_handle": 88}, {"foreground": False},
                       {"root_overlap": True}, {"root_overlap": None}):
            client = Mock()
            client.call.return_value = ({"state": ready | change}, 0)
            with self.assertRaises(RuntimeError):
                bench.activate_fixture(client, "task", 44, 77)
            client.call.assert_called_once()
        client = Mock()
        client.call.return_value = ({"state": ready}, 0)
        bench.activate_fixture(client, "task", 44, 77)
        client.call.assert_called_once()

    def test_fixture_records_misses_and_untrusted_events_but_never_extra_fields(self):
        event = dict(type="pointerdown", pad=0, trusted=False, t_ms=12.5)
        self.assertTrue(click_fixture.valid_event(event))
        for change in ({"pad": 7}, {"pad": True}, {"trusted": 1}, {"t_ms": float("nan")},
                       {"type": "keydown"}, {"text": "unexpected"}):
            self.assertFalse(click_fixture.valid_event(event | change))

    def test_median_and_nearest_rank_tail(self):
        summary = bench.summarize(list(range(1, 13)))
        self.assertEqual(summary["p50_ms"], 6.5)
        self.assertEqual(summary["p95_ms"], 12)

    def test_batch_requires_six_native_steps_and_one_observation_in_profile(self):
        for native_count, observations in [(6, 1), (1, 1), (6, 6)]:
            profile = {"action_profile": {
                "returned": {"count": 1, "total_ns": 100},
                "native_action": {"count": native_count, "total_ns": 50},
                "post_observation": {"count": observations, "total_ns": 20},
            }}
            mcp = Mock()
            mcp.call.side_effect = [
                ({"observation_id": "obs-0"}, 1), ({"action_profile": {}}, 0),
                (receipt(1), 5), (profile, 0),
            ]
            if (native_count, observations) == (6, 1):
                report = bench.run_mode(mcp, "task", PADS, "batch", 1, 0)
                self.assertEqual(report["host_phases"]["native_action"]["count"], 6)
            else:
                with self.assertRaises(RuntimeError):
                    bench.run_mode(mcp, "task", PADS, "batch", 1, 0)

    def test_equal_cycles_preserve_order_and_chain_each_readback(self):
        for mode, delay, calls in [("serial", 0, 12), ("serial", 75, 12), ("batch", 0, 2)]:
            with self.subTest(mode=mode, delay=delay):
                mcp = Mock()
                mcp.call.side_effect = [
                    ({"observation_id": "obs-0"}, 42), ({}, 0),
                    *((receipt(i + 1), 5) for i in range(calls)), ({}, 0),
                ]
                report = bench.run_mode(mcp, "task", PADS, mode, calls, delay)
                self.assertEqual(report["clicks"], 12)
                self.assertEqual(report["six_pad_wall_ms"]["n"], 2)
                self.assertEqual(report["rpc_summary"]["n"], calls)
                self.assertEqual(report["total_rpc_ms"], calls * 5)
                self.assertEqual(report["host_phases"], {})
                actual = []
                for i, call in enumerate(mcp.call.call_args_list[2:-1]):
                    params = call.args[1]["params"]
                    self.assertEqual(params["observation_id"], f"obs-{i}")
                    if mode == "serial":
                        self.assertTrue(params["capture_after"])
                        self.assertEqual(params["post_snapshot_delay_ms"], delay)
                        actions = [params["action"]]
                    else:
                        self.assertEqual(params["post_snapshot"]["mode"], "full")
                        self.assertEqual(params["settle_ms"], 0)
                        actions = params["actions"]
                    actual.extend((a["x"], a["y"]) for a in actions)
                self.assertEqual(actual, PADS * 2)

    def test_incomplete_receipts_and_stale_images_stop_the_run(self):
        for change in [
            {"completed_steps": 5}, {"results": receipt(1)["results"][::-1]},
            {"post_snapshot": {"success": True, "observation_id": "obs-0"}},
            {"post_snapshot": {"success": False, "observation_id": "obs-1"}},
            {"observation_required": True},
        ]:
            mcp = Mock()
            mcp.call.side_effect = [
                ({"observation_id": "obs-0"}, 1), ({}, 0), (receipt(1) | change, 5),
            ]
            with self.assertRaises(RuntimeError):
                bench.run_mode(mcp, "task", PADS, "batch", 2, 0)
            self.assertEqual(mcp.call.call_count, 3)

    def test_wrong_window_stops_before_snapshot(self):
        mcp = Mock()
        mcp.call.return_value = ({
            "ok": True, "provider": "dcc-cua", "runtime_version": "test",
            "task_id": "task", "target": {"process_id": 42, "window_handle": 88},
        }, 0)
        with self.assertRaises(RuntimeError):
            bench.start_window_task(mcp, 42, 77)
        self.assertEqual([c.args[0] for c in mcp.call.call_args_list], ["start_task", "stop_task"])

    def test_native_png_block_required(self):
        mcp = bench.Mcp.__new__(bench.Mcp)
        mcp.seq = 0
        mcp.send = Mock(return_value=({"structuredContent": receipt(1)}, 0))
        with self.assertRaises(RuntimeError):
            mcp.call("dcc_cua_task_call", {"method": "execute_action"})

    def test_event_order_and_span_are_independent_of_receipts(self):
        modes = {"serial0": {"clicks": 6}, "batch0": {"clicks": 6}}
        events = [
            {"pad": i // 2 % 6 + 1, "trusted": True, "t_ms": i * 2,
             "type": "click" if i % 2 else "pointerdown"} for i in range(24)
        ]
        result = bench.verify_events(events, modes)
        self.assertEqual(result["batch0"]["six_pad_span_ms"]["p50_ms"], 22)
        for invalid in (events[:-1], events + events[:1], events[::-1]):
            with self.assertRaises(ValueError):
                bench.verify_events(invalid, modes)
        for change in [{"pad": 2}, {"type": "click"}, {"trusted": False}, {"t_ms": 0}]:
            invalid = events.copy()
            invalid[12] = invalid[12] | change
            with self.assertRaises(ValueError):
                bench.verify_events(invalid, modes)

    def test_phase_deltas_filter_content_and_keep_subphases_separate(self):
        def metrics(n):
            return {"action_profile": {
                "post_observation": {"count": n, "total_ns": n * 10_000_000},
                "validation_capture": {"count": n * 2, "total_ns": n * 3_000_000},
                "post_observation_outer": {"count": n, "total_ns": n * 12_000_000},
                "response_projection": {"count": n * 2, "total_ns": n * 4_000_000},
                "untrusted_label": {"count": n, "total_ns": n},
            }}
        self.assertEqual(bench.phase_deltas(metrics(2), metrics(3), 1), {
            "post_observation": {"count": 1, "mean_ms": 10, "total_ms": 10},
            "validation_capture": {"count": 2, "mean_ms": 1.5, "total_ms": 3},
            "post_observation_outer": {"count": 1, "mean_ms": 12, "total_ms": 12},
            "response_projection": {
                "count": 2, "mean_ms": 2, "total_ms": 4, "per_action_ms": 4,
            },
        })
        self.assertNotIn(
            "per_action_ms", bench.phase_deltas(metrics(2), metrics(3))["response_projection"]
        )
