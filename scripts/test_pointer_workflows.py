"""Verify a scripted pointer sequence on a disposable Blender viewport."""
import json
import os
from pathlib import Path
import subprocess
import sys
import time

from test_owned_workflow_e2e import attest, client

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "skills/cua-cli/scripts"))
from action_sequence import window_sequence


def benchmark_pointer(binary, pid, hwnd, directory, report, *, entry="mcp-server", response_projection=None):
    from test_blender_workflows import (
        NO_CONSOLE,
        WINDOWS_ACTIVATION_ATTEMPTS,
        WINDOWS_ACTIVATION_RETRY_SECONDS,
        checked_result,
        initial_snapshot,
        measured_task_call,
        record_connection_metrics,
        wait_scene,
    )

    report.update(entry=entry, response_projection=response_projection or "full")
    version = json.loads(subprocess.check_output([binary, "manifest"], text=True, creationflags=NO_CONSOLE))["version"]
    print(f"provider=dcc-cua runtime={version} pid={pid} hwnd={hwnd}", flush=True)
    report.update(provider="dcc-cua", runtime=version, pid=pid, hwnd=hwnd, window_handle=hwnd, journal=[])
    with client(binary, os.environ.copy(), None, entry=entry) as mcp:
        opened = checked_result(mcp.tool("start_task", {
            "application_label": "Disposable Blender pointer benchmark", "surface": "window",
            "observation_mode": "semantic" if os.name == "nt" else "pixels_only",
            "target_process_id": pid, "target_window_handle": hwnd, "ttl_minutes": 3,
            "allowed_methods": ["snapshot", "execute_action"],
            "allowed_actions": [{"action": name, "input_kind": "raw_input", "secret_input": False,
                                 "authorization_category": "raw_input"} for name in ("move", "click", "drag")],
        }), "start_task", report)
        task = opened["task_id"]
        mcp.tasks.append(task)
        assert attest(opened) == (pid, hwnd) and opened["runtime_version"] == version
        (directory / "bound").touch()

        def call(method, params):
            if sys.platform.startswith("linux") and method == "execute_action" and params.get("capture_after"):
                # Let X11 process frame teardown and the Blender pointer redraw
                # before the Host takes a new guarded capture. A failed X11
                # capture can permanently invalidate its retained window lease.
                params = dict(params, post_snapshot_delay_ms=120)
            refusals = []
            for attempt in range(1, WINDOWS_ACTIVATION_ATTEMPTS + 1):
                try:
                    receipt = measured_task_call(
                        mcp,
                        task,
                        method,
                        params,
                        report,
                        response_projection=response_projection,
                    )
                except RuntimeError:
                    failure = report.get("tool_failure") or {}
                    retryable = (
                        os.name == "nt"
                        and method == "execute_action"
                        and failure.get("code") == "foreground_activation_refused"
                        and failure.get("phase") == "activation_dispatch"
                        and failure.get("action_attempted") is False
                        and failure.get("input_sent") == "not_sent"
                        and failure.get("completion") == "known"
                    )
                    if not retryable or attempt == WINDOWS_ACTIVATION_ATTEMPTS:
                        raise
                    refusals.append(dict(failure, attempt=attempt))
                    report["foreground_action_attempts"] = attempt
                    report["foreground_action_refusals"] = refusals
                    report.pop("tool_failure", None)
                    time.sleep(WINDOWS_ACTIVATION_RETRY_SECONDS)
                    refreshed = measured_task_call(
                        mcp,
                        task,
                        "snapshot",
                        {},
                        report,
                        response_projection=response_projection,
                    )
                    observation = refreshed["observation"]
                    if (observation["process_id"], observation["window_handle"]) != (
                        pid,
                        hwnd,
                    ):
                        raise RuntimeError("pointer retry target changed")
                    params = dict(params, observation_id=refreshed["observation_id"])
                    continue
                report["foreground_action_attempts"] = attempt
                if refusals:
                    report["foreground_action_refusals"] = refusals
                break
            call_metrics = report["calls"][-1]
            post = receipt.get("post_snapshot") or {}
            if post.get("success") is False:
                call_metrics["post_snapshot_error"] = post.get("code")
                if post.get("message") in {
                    "X11 window properties or stacking changed during capture",
                    "the exact X11 target changed during capture",
                    "the exact X11 target is occluded; pixels were discarded",
                }:
                    call_metrics["post_snapshot_reason"] = post["message"]
            return receipt

        snapshot = initial_snapshot(call, pid, hwnd, report)
        scene = wait_scene(directory, lambda s: "pointer_targets" in s)
        source, center, destination = scene["pointer_targets"]
        obs = snapshot["observation"]
        def pixel(fraction):
            return {"x": round(fraction[0]*obs["width"]), "y": round(fraction[1]*obs["height"])}
        common = {"input_kind": "raw_input", "intent": "ordinary_edit", "delivery_mode": "foreground"}
        steps = [dict(common, action="move", **pixel(source)), dict(common, action="click", **pixel(center)),
                 dict(common, action="drag", path=[pixel(source), pixel(destination)], duration_ms=320, steps=8)]
        report["script"] = steps
        log = directory / "pointer.jsonl"
        offset = len(log.read_text().splitlines()) if log.is_file() else 0

        def verify(step, receipt):
            nonlocal offset
            def near(event, target):
                return abs(event[1]-target[0]) < .06 and abs(event[2]-target[1]) < .09
            until = time.monotonic() + 3
            while time.monotonic() < until:
                raw = log.read_text().splitlines() if log.is_file() else []
                events = [json.loads(line) for line in raw[offset:]]
                moves = [e for e in events if e[0] == "move"]
                downs = [e for e in events if e[0] == "down"]
                ups = [e for e in events if e[0] == "up"]
                if step["action"] == "move":
                    ok = not downs and not ups and any(near(e, source) and not e[3] for e in moves)
                elif step["action"] == "click":
                    ok = len(downs) == len(ups) == 1 and all(near(e, center) for e in downs + ups)
                else:
                    ok = (len(downs) == len(ups) == 1 and near(downs[0], source) and near(ups[0], destination)
                          and any(e[3] and source[0]+.05 < e[1] < destination[0]-.05 for e in moves))
                if ok:
                    offset = len(raw)
                    return events
                time.sleep(.02)
            report["last_events"] = events
            raise RuntimeError(f"Blender did not confirm {step['action']}")

        # Start the drag from the click's checked final capture on this same lease.
        boundary = window_sequence(call, (pid, hwnd), snapshot, steps[:2], report["journal"], verify,
                                   capture_final=True)
        window_sequence(call, (pid, hwnd), boundary, steps[2:], report["journal"], verify)
        record_connection_metrics(mcp, report)
        mcp.stop(task)
