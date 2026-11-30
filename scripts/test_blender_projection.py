"""Compare real, fresh-process Blender MCP projection runs and their scene readbacks."""
import argparse
import json
from pathlib import Path
import unittest


def projected_reply_bytes(report):
    calls = [call for call in report["calls"]
             if call["method"] in ("snapshot", "execute_action")]
    if not calls or sum(call["method"] == "snapshot" for call in calls) < 1:
        raise ValueError("projection comparison needs measured snapshot replies")
    if sum(call["method"] == "execute_action" for call in calls) < 1:
        raise ValueError("projection comparison needs measured action replies")
    total = sum(call["mcp_response_bytes"] for call in calls)
    if total <= 0 or total > report["metrics"]["transport"]["output_bytes_total"]:
        raise ValueError("measured projected replies exceed the MCP transport total")
    return total


def compare(full, projected, terminal=None):
    for report, projection in ((full, "full"), (projected, "structured_only")):
        if not report["success"] or report["response_projection"] != projection:
            raise ValueError("both Blender projection workflows must succeed")
        if report["provider"] != "dcc-cua" or report["platform"] != full["platform"]:
            raise ValueError("Blender comparison provider or platform differs")
        if report["runtime"] != full["runtime"]:
            raise ValueError("Blender comparison runtime differs")
        metrics = report["metrics"]
        if metrics["transport"]["output_bytes_total"] != report["measured_mcp_output_bytes"]:
            raise ValueError("reported MCP output differs from measured JSONL bytes")
        if metrics["observations"]["standalone_snapshots_total"] < 1:
            raise ValueError("comparison omitted its initial capture")
        if metrics["observations"]["post_action_snapshots_total"] < 1:
            raise ValueError("comparison omitted guarded post-action captures")
        if [case["case"] for case in report["cases"]] != ["model", "rig"]:
            raise ValueError("comparison requires both the model and rig cases")
        if not all(case["verified"] for case in report["cases"]):
            raise ValueError("Blender scene effects were not verified")
    full_effects = [(case["case"], case["scene"]) for case in full["cases"]]
    projected_effects = [(case["case"], case["scene"]) for case in projected["cases"]]
    if full_effects != projected_effects or full["signed_translation"] != projected["signed_translation"]:
        raise ValueError("projection changed the actual Blender scene effects")
    if full["metrics"]["observations"] != projected["metrics"]["observations"]:
        raise ValueError("projection comparison requires the same observation workload")
    if terminal is not None:
        if (not terminal["success"] or terminal["entry"] != "task-jsonl"
                or terminal["response_projection"] != "structured_only"
                or terminal["measured_terminal_output_bytes"] <= 0
                or terminal["metrics"]["transport"]["output_bytes_total"] != terminal["measured_terminal_output_bytes"]):
            raise ValueError("terminal task did not produce a verified structured run")
        if any(terminal[key] != projected[key] for key in ("provider", "platform", "runtime", "signed_translation")):
            raise ValueError("terminal task binding or signed translation differs from MCP")
        effects = [(case["case"], case["scene"]) for case in terminal["cases"] if case["verified"]]
        if effects != projected_effects or len(effects) != len(terminal["cases"]):
            raise ValueError("terminal task changed Blender scene effects")
        if any(call["image_blocks"] or call["image_base64_bytes"] for call in terminal["calls"]):
            raise ValueError("terminal structured run unexpectedly emitted an image")
    full_bytes = projected_reply_bytes(full)
    projected_bytes = projected_reply_bytes(projected)
    first, second = full["metrics"]["transport"], projected["metrics"]["transport"]
    if first["output_native_images_total"] <= 0 or first["output_image_base64_bytes_total"] <= 0:
        raise ValueError("full baseline did not emit native MCP images")
    if second["output_native_images_total"] != 0 or second["output_image_base64_bytes_total"] != 0:
        raise ValueError("structured_only still emitted native MCP images")
    cli = projected["cli_projection"]
    if cli["runtime"] != projected["runtime"] or len(cli["observations"]) != 3:
        raise ValueError("CLI parity evidence is missing or from another runtime")
    saved = full_bytes - projected_bytes
    if saved <= 0:
        raise ValueError("projection did not reduce measured MCP bytes")
    return {"success": True, "platform": full["platform"], "same_scene_effects": True,
            "full_mcp_bytes": full_bytes, "structured_only_mcp_bytes": projected_bytes,
            "saved_mcp_bytes": saved, "saved_percent": round(100 * saved / full_bytes, 2),
            "full_mcp_transport_bytes": first["output_bytes_total"],
            "structured_only_mcp_transport_bytes": second["output_bytes_total"],
            "full_image_base64_bytes": first["output_image_base64_bytes_total"],
            "structured_only_image_base64_bytes": second["output_image_base64_bytes_total"],
            "full_observations": full["metrics"]["observations"], "projected_observations": projected["metrics"]["observations"],
            "cli_projection": cli,
            "host_binary_transport_savings_measured": False,
            "model_usage": {"full": full["metrics"]["model_tokens"], "projected": projected["metrics"]["model_tokens"]}}


class ProjectionComparisonTests(unittest.TestCase):
    def report(self, projection):
        images = projection == "full"
        snapshot_bytes = 1100 if images else 0
        action_bytes = 400
        polling_bytes = 400
        byte_count = snapshot_bytes + action_bytes + polling_bytes
        return {"success": True, "response_projection": projection, "platform": "test", "provider": "dcc-cua", "runtime": "1",
                "measured_mcp_output_bytes": byte_count,
                "calls": [{"method": "get_window_state", "mcp_response_bytes": polling_bytes},
                          {"method": "snapshot", "mcp_response_bytes": snapshot_bytes},
                          {"method": "execute_action", "mcp_response_bytes": action_bytes}],
                "cases": [{"case": "model", "verified": True, "scene": {"vertices": 8}},
                                                           {"case": "rig", "verified": True, "scene": {"bones": 3}}],
                "signed_translation": {"location": [-0.25, 0, 0]},
                "cli_projection": {"runtime": "1", "observations": [{}, {}, {}]},
                "metrics": {"transport": {"output_bytes_total": byte_count, "output_native_images_total": 2 if images else 0,
                                          "output_image_base64_bytes_total": 1100 if images else 0},
                            "observations": {"standalone_snapshots_total": 1, "post_action_snapshots_total": 1},
                            "model_tokens": {"available": False}}}

    def test_measured_bytes_and_same_scene(self):
        result = compare(self.report("full"), self.report("structured_only"))
        self.assertEqual(result["saved_mcp_bytes"], 1100)
        self.assertEqual(result["full_mcp_bytes"], 1500)
        self.assertEqual(result["structured_only_mcp_bytes"], 400)
        self.assertEqual(result["full_mcp_transport_bytes"], 1900)
        self.assertEqual(result["structured_only_mcp_transport_bytes"], 800)
        self.assertFalse(result["host_binary_transport_savings_measured"])

    def test_terminal_scene_and_compact_reply_must_match(self):
        full = self.report("full")
        projected = self.report("structured_only")
        terminal = dict(self.report("structured_only"), entry="task-jsonl",
                        measured_terminal_output_bytes=projected["metrics"]["transport"]["output_bytes_total"],
                        calls=[{"image_blocks": 0, "image_base64_bytes": 0}])
        compare(full, projected, terminal)
        terminal["cases"][0]["scene"]["vertices"] = 9
        with self.assertRaisesRegex(ValueError, "scene effects"):
            compare(full, projected, terminal)
        terminal["cases"] = projected["cases"]
        terminal["calls"][0]["image_blocks"] = 1
        with self.assertRaisesRegex(ValueError, "emitted an image"):
            compare(full, projected, terminal)

    def test_foreground_polling_does_not_change_projection_savings(self):
        full, projected = self.report("full"), self.report("structured_only")
        full["calls"].append({"method": "get_window_state", "mcp_response_bytes": 100})
        full["calls"].append({"method": "get_window_state", "mcp_response_bytes": 100})
        full["measured_mcp_output_bytes"] += 200
        full["metrics"]["transport"]["output_bytes_total"] += 200
        result = compare(full, projected)
        self.assertEqual(result["saved_mcp_bytes"], 1100)
        self.assertEqual(result["saved_percent"], 73.33)

    def test_missing_projected_replies_cannot_claim_savings(self):
        for method in ("snapshot", "execute_action"):
            with self.subTest(method=method):
                projected = self.report("structured_only")
                projected["calls"] = [call for call in projected["calls"] if call["method"] != method]
                with self.assertRaisesRegex(ValueError, "measured .* replies"):
                    compare(self.report("full"), projected)

    def test_unequal_observation_workloads_cannot_claim_savings(self):
        for counter in ("standalone_snapshots_total", "post_action_snapshots_total", "post_snapshot_reuses_total"):
            with self.subTest(counter=counter):
                full = self.report("full")
                projected = self.report("structured_only")
                full["metrics"]["observations"][counter] = 100
                projected["metrics"]["observations"][counter] = 1
                with self.assertRaisesRegex(ValueError, "same observation workload"):
                    compare(full, projected)

    def test_missing_cases_cannot_claim_parity(self):
        for count in (0, 1):
            with self.subTest(count=count):
                full, projected = self.report("full"), self.report("structured_only")
                full["cases"] = full["cases"][:count]
                projected["cases"] = projected["cases"][:count]
                with self.assertRaisesRegex(ValueError, "model and rig"):
                    compare(full, projected)

    def test_changed_effect_or_untruthful_counters_fail(self):
        for field in ("scene", "bytes", "images", "captures"):
            with self.subTest(field=field):
                projected = self.report("structured_only")
                if field == "scene":
                    projected["cases"][0]["scene"]["vertices"] = 9
                elif field == "bytes":
                    projected["measured_mcp_output_bytes"] += 1
                elif field == "images":
                    projected["metrics"]["transport"]["output_image_base64_bytes_total"] = 4
                else:
                    projected["metrics"]["observations"]["post_action_snapshots_total"] = 0
                with self.assertRaises(ValueError):
                    compare(self.report("full"), projected)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--full", type=Path, required=True)
    parser.add_argument("--projected", type=Path, required=True)
    parser.add_argument("--terminal", type=Path, help="structured run through the terminal task entry")
    parser.add_argument("--report", type=Path, required=True)
    args = parser.parse_args()
    result = compare(json.loads(args.full.read_text()), json.loads(args.projected.read_text()),
                     json.loads(args.terminal.read_text()) if args.terminal else None)
    if args.terminal:
        result["terminal_scene_effects_match"] = True
    args.report.write_text(json.dumps(result, indent=2) + "\n", encoding="utf-8")
    print(json.dumps(result))
