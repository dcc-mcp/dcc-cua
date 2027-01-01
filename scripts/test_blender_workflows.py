"""Run guarded workflows on a disposable foreground Blender window via DCC-CUA."""
import argparse
from contextlib import contextmanager
import json
import math
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import time
import unittest
from unittest.mock import patch

from test_owned_workflow_e2e import attest, client, structured


ROOT = Path(__file__).resolve().parents[1]
CASES = [("model", "blender-extrude-column.json"), ("rig", "blender-rig-keyframes.json")]
NO_CONSOLE = getattr(subprocess, "CREATE_NO_WINDOW", 0)
WINDOWS_ACTIVATION_ATTEMPTS = 8
WINDOWS_ACTIVATION_RETRY_SECONDS = 1.0


def windows_main_handles(pid):
    import ctypes
    from ctypes import wintypes

    user32 = ctypes.WinDLL("user32", use_last_error=True)
    callback_type = ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)
    user32.EnumWindows.argtypes = [callback_type, wintypes.LPARAM]
    user32.GetWindowThreadProcessId.argtypes = [wintypes.HWND, ctypes.POINTER(wintypes.DWORD)]
    user32.IsWindowVisible.argtypes = [wintypes.HWND]
    user32.GetWindow.argtypes = [wintypes.HWND, wintypes.UINT]
    user32.GetWindow.restype = wintypes.HWND
    handles = []

    @callback_type
    def visit(hwnd, _):
        process = wintypes.DWORD()
        user32.GetWindowThreadProcessId(hwnd, ctypes.byref(process))
        if process.value == pid and user32.IsWindowVisible(hwnd) and not user32.GetWindow(hwnd, 4):  # GW_OWNER
            handles.append(hwnd)
        return True

    if not user32.EnumWindows(visit, 0):
        raise ctypes.WinError(ctypes.get_last_error())
    return handles


def unique_window(process, directory):
    pid = process.pid
    if sys.platform == "darwin":
        command = [str(directory / "blender-launcher"), "find", ""]
    elif sys.platform.startswith("linux"):
        command = ["wmctrl", "-lp"]
    deadline = time.monotonic() + 60
    while time.monotonic() < deadline:
        if process.poll() is not None:
            raise RuntimeError(f"Blender exited before the fixture was ready (exit {process.returncode})")
        if not (directory / "ready").is_file():
            time.sleep(0.1)
            continue
        if sys.platform == "darwin":
            pid_file = directory / "pid"
            if not pid_file.is_file():
                time.sleep(0.1)
                continue
            pid = int(pid_file.read_text())
            command[-1] = str(pid)
        if os.name == "nt":
            candidates = windows_main_handles(pid)
        else:
            lines = subprocess.check_output(command, text=True, timeout=5, creationflags=NO_CONSOLE).splitlines()
            if sys.platform.startswith("linux"):
                candidates = [int(parts[0], 16) for line in lines
                              if len(parts := line.split()) >= 3 and parts[2] == str(pid)]
            else:
                candidates = [int(line) for line in lines if line.isdecimal() and int(line) > 0]
        if len(candidates) == 1:
            return pid, candidates[0]
        time.sleep(0.1)
    if not (directory / "ready").exists():
        raise RuntimeError("the Blender scene fixture did not reach its first UI timer")
    raise RuntimeError("no unique native window for the ready Blender process")


def angle(first, second):
    norm = math.sqrt(sum(v * v for v in first) * sum(v * v for v in second))
    cosine = abs(sum(a * b for a, b in zip(first, second))) / norm
    return math.degrees(2 * math.acos(min(1, cosine)))


def verified(case, state, before):
    if state["mode"] != "OBJECT" or set(state["objects"]) - before != {state.get("name")}:
        return False
    if case == "model":
        return (state.get("name", "").startswith("macrocolumn") and state.get("vertices") == 8
                and state.get("faces") == 6 and state.get("height") == 2 and state.get("scale") == [3, 1, 1])
    bones = state.get("bones", [])
    if state["frame"] != 9 or len(bones) != 3 or bones[0]["parent"] is not None:
        return False
    if [(b["head"], b["tail"]) for b in bones] != [([0,0,0], [0,0,1]), ([0,0,1], [0,0,2]), ([0,0,2], [1,0,2])]:
        return False
    if any(not bones[i]["connected"] or bones[i]["parent"] != bones[i-1]["name"] for i in (1, 2)):
        return False
    curves = state.get("curves", [])
    for path in {c["path"] for c in curves if c["path"].endswith(".rotation_quaternion")}:
        channels = sorted((c for c in curves if c["path"] == path), key=lambda c: c["index"])
        if len(channels) != 4 or not all([p[0] for p in c["points"]] == [1, 9] for c in channels):
            continue
        first, last = ([c["points"][i][1] for c in channels] for i in (0, 1))
        if abs(angle(first, last) - 30) < 0.05 and 10 < angle(first, [c["mid"] for c in channels]) < 20:
            return True
    return False


def wait_scene(directory, predicate):
    deadline = time.monotonic() + 8
    last_read_error = None
    while time.monotonic() < deadline:
        file = directory / "scene.json"
        if file.is_file():
            try:
                state = json.loads(file.read_text(encoding="utf-8"))
            except PermissionError as error:
                # Atomic replacement can briefly deny a Windows reader access.
                last_read_error = error
            else:
                last_read_error = None
                if predicate(state):
                    return state
        time.sleep(0.03)
    raise RuntimeError("Blender scene readback did not confirm the expected state") from last_read_error


def checked_result(response, method, report):
    if response.get("isError"):
        diagnostic = {"method": method}
        for item in response.get("content", []):
            if item.get("type") == "text":
                try:
                    error = json.loads(item["text"])
                except ValueError:
                    continue
                if isinstance(error, dict):
                    diagnostic.update(code=error.get("error_code", error.get("code")), reason=error.get("reason"))
                    # Keep only content-free native facts in the public report.
                    native = re.search(r"guarded physical input failed: ([A-Za-z]+)", str(error.get("message", "")))
                    if native:
                        diagnostic["reason"] = native.group(1)
                    message = str(error.get("message", ""))
                    reason = message.split(": ", 1)[-1]
                    blocker = re.fullmatch(
                        r"(?P<reason>.+) \(window (?P<window>\d+), layer (?P<layer>-?\d+), "
                        r"system_dock (?P<system_dock>[01]), center_hit (?P<center_hit>-?\d+)\)",
                        reason,
                    )
                    if blocker:
                        reason = blocker["reason"]
                    if not native and reason in {
                        "guarded native pixel input requires the connected task deadline",
                        "the exact macOS window lacks AX focus",
                        "the exact macOS foreground window must be unobscured",
                        "no exposed macOS execution frame",
                        "macOS foreground window or execution frame lost exposure",
                        "macOS execution frame or Escape monitor unavailable",
                        "macOS input requires Accessibility and Screen Recording permission",
                        "macOS application is not frontmost",
                        "macOS window does not fit its display",
                        "macOS WindowServer bounds changed",
                        "macOS execution frame has no visible band",
                        "macOS window is covered by another on-screen surface",
                        "macOS click point does not hit the bound window",
                        "macOS WindowServer exposure could not be verified",
                        "the exact X11 window lacks keyboard focus",
                        "the exact X11 target is occluded; pixels were discarded",
                        "X11 input geometry or instance changed",
                        "X11 target is clipped or shaped by an ancestor",
                        "the exact X11 target is outside its screen",
                        "no exposed X11 execution frame band",
                    }:
                        diagnostic["reason"] = reason
                        if blocker:
                            diagnostic["native_input_blocker"] = {
                                field: int(blocker[field])
                                for field in ("window", "layer", "system_dock", "center_hit")
                            }
                    details = error.get("details") or {}
                    for field in ("phase", "action_attempted", "input_sent", "completion", "recovery_reason"):
                        if field in details:
                            diagnostic[field] = details[field]
                    fence = details.get("native_input_fence") or {}
                    for field in ("unobscured", "point_visible", "hit_is_target_or_child", "redaction_count"):
                        if field in fence:
                            diagnostic[field] = fence[field]
                    break
        report["tool_failure"] = diagnostic
        reason = diagnostic.get("reason") or diagnostic.get("recovery_reason")
        raise RuntimeError(f"{method} failed: {diagnostic.get('code')} ({reason})")
    return structured(response)


def initial_snapshot(call, pid, window, report):
    snapshot = call("snapshot", {})
    if sys.platform == "darwin":
        # Window creation precedes the first stable WindowServer hit test.
        # Consume the first usable capture immediately on the usual path.
        deadline = time.monotonic() + 8
        while True:
            current = snapshot["observation"]
            if (current["process_id"], current["window_handle"]) != (pid, window):
                raise RuntimeError("Blender observation target changed")
            provenance = current["capture_provenance"]
            if provenance.get("exact_ax_focus") and provenance.get("input_exposure") == "exposed":
                break
            if time.monotonic() >= deadline:
                report["input_exposure"] = provenance.get("input_exposure")
                report["input_blocker"] = provenance.get("input_blocker")
                raise RuntimeError("Blender did not acquire exact macOS focus and exposure")
            time.sleep(0.1)
            snapshot = call("snapshot", {})
    return snapshot


def pre_input_focus_failure(failure):
    """Identify an AX focus refusal proven to occur before input dispatch.

    The native macOS runtime stamps `phase: "pre_dispatch"` and
    `input_sent: "not_sent"` when its local AX focus check rejects an action
    before posting any event. A post-dispatch focus loss is stamped
    `phase: "action_dispatch"` with `completion: "unknown"`, even when no event
    was posted, and must never be retried blindly.
    """
    return (
        failure.get("code") == "target_unavailable"
        and failure.get("reason") == "the exact macOS window lacks AX focus"
        and failure.get("phase") == "pre_dispatch"
        and failure.get("completion") != "unknown"
        and failure.get("input_sent") in (None, "not_sent", False)
    )


def first_click_with_readiness_retry(
    call, pid, window, snapshot, viewport_fraction, report
):
    """Retry only a pre-input macOS focus race with a fresh exact-window capture."""
    failures = []
    for attempt in range(1, 4):
        if attempt > 1:
            snapshot = initial_snapshot(call, pid, window, report)
        observation = snapshot["observation"]
        x, y = viewport_fraction
        click = {
            "action": "click",
            "input_kind": "raw_input",
            "intent": "navigate",
            "delivery_mode": "foreground",
            "x": round(x * observation["width"]),
            "y": round(y * observation["height"]),
        }
        try:
            result = call(
                "execute_action",
                {
                    "observation_id": snapshot["observation_id"],
                    "action": click,
                    "capture_after": True,
                },
            )
        except RuntimeError:
            failure = report.get("tool_failure") or {}
            retryable = sys.platform == "darwin" and pre_input_focus_failure(failure)
            if not retryable or attempt == 3:
                raise
            failures.append(dict(failure, attempt=attempt))
            report["input_readiness_failures"] = failures
            report.pop("tool_failure", None)
            time.sleep(0.25 * attempt)
            continue
        report["input_readiness_attempts"] = attempt
        if failures:
            report["input_readiness_failures"] = failures
        return result
    raise AssertionError("unreachable")


def measured_task_call(mcp, task, method, params, report, *, response_projection=None):
    begin = time.perf_counter()
    arguments = {"task_id": task, "method": method, "params": params}
    if response_projection is not None and method in {"snapshot", "execute_action"}:
        arguments["response_projection"] = response_projection
    result = mcp.tool("dcc_cua_task_call", arguments)
    metrics = {"method": method, "roundtrip_ms": round((time.perf_counter() - begin) * 1000),
               ("mcp_response_bytes" if mcp.entry == "mcp-server" else "terminal_response_bytes"): mcp.last_response_bytes,
               "image_blocks": sum(v["type"] == "image" for v in result.get("content", [])),
               "image_base64_bytes": sum(len(v["data"]) for v in result.get("content", []) if v["type"] == "image")}
    report.setdefault("calls", []).append(metrics)
    receipt = checked_result(result, method, report)
    if receipt.get("success") is False:
        diagnostic = {
            "method": method,
            "code": receipt.get("code") or receipt.get("error_code"),
            "reason": (
                receipt.get("reason")
                or receipt.get("message")
                or receipt.get("error")
                or "structured failure"
            ),
        }
        report["tool_failure"] = diagnostic
        raise RuntimeError(
            f"{method} failed: {diagnostic.get('code')} ({diagnostic.get('reason')})"
        )
    captured = receipt.get("observation") or (receipt.get("post_snapshot") or {}).get("observation", {})
    if captured:
        if (captured["process_id"], captured["window_handle"]) != (report["pid"], report["window_handle"]):
            raise RuntimeError("projected observation changed the bound Blender target")
        observation_id = receipt.get("observation_id") or receipt["post_snapshot"]["observation_id"]
        if captured["observation_id"] != observation_id:
            raise RuntimeError("projected observation ID differs from its capture")
        metrics["observation_id"] = observation_id
    visibility = captured.get("capture_provenance", {}).get("visibility", {})
    if "redacted_rectangles" in visibility:
        metrics["redacted_rectangles"] = visibility["redacted_rectangles"][:16]
    return receipt


def record_connection_metrics(mcp, report):
    byte_counter = "measured_mcp_output_bytes" if mcp.entry == "mcp-server" else "measured_terminal_output_bytes"
    report[byte_counter] = mcp.output_bytes_total
    report["metrics"] = structured(mcp.tool("dcc_cua_metrics", {}))
    if report["metrics"]["transport"]["output_bytes_total"] != report[byte_counter]:
        raise RuntimeError(f"{mcp.entry} byte counter differs from received UTF-8 JSONL bytes")


def activate_window_with_retry(call, operation, report):
    """Retry a pre-input refusal after checking the exact target remains usable."""
    refusals = []
    for attempt in range(1, WINDOWS_ACTIVATION_ATTEMPTS + 1):
        try:
            receipt = call("change_window_state", {"operation": operation})
        except RuntimeError:
            failure = report.get("tool_failure") or {}
            if failure.get("code") != "foreground_activation_refused":
                raise
            refusals.append(dict(failure, attempt=attempt))
            report["activation_attempts"] = attempt
            report["activation_refusals"] = refusals
            if attempt == WINDOWS_ACTIVATION_ATTEMPTS:
                raise
            report.pop("tool_failure", None)
            state = call("get_window_state", {})["state"]
            if not state["visible"] or (
                state["minimized"] and operation != "restore_activate"
            ):
                raise RuntimeError("the exact Blender target became unavailable")
            time.sleep(WINDOWS_ACTIVATION_RETRY_SECONDS)
            continue
        report["activation_attempts"] = attempt
        if refusals:
            report["activation_refusals"] = refusals
        return receipt


@contextmanager
def guarded_blender_task(binary, pid, window, directory, report, *, click=False, response_projection=None, entry="mcp-server"):
    report.update(entry=entry, response_projection=response_projection or "full")
    manifest = json.loads(subprocess.check_output([binary, "manifest"], text=True, creationflags=NO_CONSOLE))
    version = manifest["version"]
    print(f"provider=dcc-cua runtime={version} pid={pid} hwnd={window}", flush=True)
    report.update(provider="dcc-cua", runtime=version, pid=pid, window_handle=window)
    capability = manifest["runtime"].get("exact_window_pixels", {}).get("key_sequence")
    names = ("click", "key_sequence") if click else ("key_sequence",)
    actions = [{"action": name, "input_kind": "raw_input", "secret_input": False,
                "authorization_category": "raw_input"} for name in names if capability]
    methods = ["snapshot"]
    if os.name == "nt" or sys.platform.startswith("linux"):
        methods.append("get_window_state")
    if capability:
        methods.append("execute_action")
    if os.name == "nt":
        methods.append("change_window_state")
    start = time.perf_counter()
    with client(binary, os.environ.copy(), None, entry=entry) as mcp:
        report["initialize_ms"] = round((time.perf_counter() - start) * 1000)
        start = time.perf_counter()
        response = mcp.tool("start_task", {
            "application_label": "Disposable Blender workflow benchmark", "surface": "window",
            "observation_mode": "pixels_only", "target_process_id": pid, "target_window_handle": window,
            "allowed_methods": methods,
            "allowed_actions": actions, "ttl_minutes": 5})
        report["start_task_ms"] = round((time.perf_counter() - start) * 1000)
        started = checked_result(response, "start_task", report)
        task = started["task_id"]
        mcp.tasks.append(task)
        assert attest(started) == (pid, window)
        assert started["runtime_version"] == version
        (directory / "bound").touch()

        def call(method, params):
            return measured_task_call(mcp, task, method, params, report, response_projection=response_projection)

        if os.name == "nt" or sys.platform.startswith("linux"):
            native_state = call("get_window_state", {})["state"]
            report["initial_window"] = {k: native_state[k] for k in (
                "foreground", "bounds", "visible_bounds", "visible", "minimized", "maximized") if k in native_state}
            deadline = time.monotonic() + (1 if os.name == "nt" else 5)
            while not native_state["foreground"] and time.monotonic() < deadline:
                time.sleep(0.15)
                native_state = call("get_window_state", {})["state"]
            if os.name == "nt":
                if native_state["minimized"]:
                    operation = "restore_activate"
                elif not native_state["visible"]:
                    raise RuntimeError("the bound Blender window is not visible")
                elif not native_state["foreground"]:
                    # A visible normal or maximized window uses the native
                    # foreground handoff without changing its placement.
                    operation = "activate"
                else:
                    operation = None
                if operation is not None:
                    report["activation_operation"] = operation
                    activate_window_with_retry(call, operation, report)
                    native_state = call("get_window_state", {})["state"]
                if native_state["minimized"] or not native_state["visible"]:
                    raise RuntimeError("the bound Blender window is not available for foreground input")
            if not native_state["foreground"]:
                raise RuntimeError("the bound Blender window did not receive foreground focus")
        snapshot = initial_snapshot(call, pid, window, report)
        observation = snapshot["observation"]
        report["capture_size"] = [observation["width"], observation["height"]]
        if sys.platform == "darwin":
            provenance = observation["capture_provenance"]
            for field in ("accessibility_granted", "exact_ax_focus", "input_exposure", "input_blocker", "native_window_bounds"):
                report[field] = provenance.get(field)
        assert (observation["process_id"], observation["window_handle"]) == (pid, window)
        if not capability:
            raise RuntimeError("guarded_key_sequence_v1 is absent from the native runtime manifest")
        yield mcp, call, snapshot
        mcp.stop(task)


def benchmark(binary, pid, window, directory, report, terminal_snapshot, response_projection=None, *, entry="mcp-server"):
    with guarded_blender_task(binary, pid, window, directory, report, click=True,
                              response_projection=response_projection, entry=entry) as (mcp, call, snapshot):
        def next_observation(receipt):
            post = receipt["post_snapshot"]
            if receipt.get("status") != "succeeded":
                raise RuntimeError("Blender action did not complete")
            if post.get("success") is False:
                report["calls"][-1]["post_snapshot_error"] = post.get("code")
                if post.get("action_was_executed") is not True or receipt.get("observation_required") is not True:
                    raise RuntimeError("Blender action completion or capture status is ambiguous")
                # The action already ran. Only recover its missing observation.
                post = call("snapshot", {})
            observed = post["observation"]
            if (observed["process_id"], observed["window_handle"]) != (pid, window):
                raise RuntimeError("Blender observation target changed")
            return post["observation_id"]

        observation = snapshot["observation"]
        state = wait_scene(directory, lambda s: "viewport_fraction" in s)
        if sys.platform == "darwin":
            snapshot = initial_snapshot(call, pid, window, report)
            observation = snapshot["observation"]
        result = first_click_with_readiness_retry(
            call, pid, window, snapshot, state["viewport_fraction"], report
        )
        observation_id = next_observation(result)
        for case, example in CASES:
            before = set(state["objects"])
            action = json.loads((ROOT / "examples" / example).read_text(encoding="utf-8"))
            begin = time.perf_counter()
            capture_after = case != CASES[-1][0] or terminal_snapshot
            timings = []
            if case == "rig":
                boundary = action["keys"].index("ALT+R")
                advance = dict(action, keys=action["keys"][:boundary])
                arrived = call("execute_action", {"observation_id": observation_id, "action": advance, "capture_after": True})
                timings.append(confirmed_sequence(arrived, advance))
                wait_scene(directory, lambda s: s["mode"] == "POSE" and s["frame"] == 9
                           and len(s.get("bones", [])) == 3 and bool(s.get("curves")))
                observation_id = next_observation(arrived)
                action = dict(action, keys=action["keys"][boundary:])
            result = call("execute_action", {"observation_id": observation_id, "action": action, "capture_after": capture_after})
            # The execution frame lease has ended by the time the ordinary
            # banner status is sampled. The native receipt covers the actual
            # dispatch interval: each completed chord passed its frame guard.
            timings.append(confirmed_sequence(result, action))
            state = wait_scene(directory, lambda s: verified(case, s, before))
            report["cases"].append({"case": case, "steps": sum(t["steps"] for t in timings), "verified": True,
                                    "capture_after": capture_after,
                                    "batch_timings": timings,
                                    "verified_ms": round((time.perf_counter() - begin) * 1000),
                                    "scene": state})
            if capture_after:
                observation_id = next_observation(result)
            if case == "model":
                name = state["name"]
                move = dict(action, keys=["G", "X", "-", "0", ".", "2", "5", "ENTER"])
                moved = call("execute_action", {"observation_id": observation_id, "action": move, "capture_after": True})
                confirmed_sequence(moved, move)
                state = wait_scene(directory, lambda s: s.get("name") == name and s.get("location") == [-0.25, 0, 0])
                report["signed_translation"] = {"name": name, "location": state["location"]}
                observation_id = next_observation(moved)
        record_connection_metrics(mcp, report)


def confirmed_sequence(result, action):
    delivery = result["result"]["delivery"]
    timing = delivery["key_sequence_timing"]
    if (result["status"] != "succeeded" or not delivery["post_dispatch_validated"]
            or timing["steps"] != len(action["keys"])):
        raise RuntimeError("Blender input did not complete the guarded sequence")
    return timing


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--blender", type=Path, required=True)
    parser.add_argument("--report", type=Path, required=True)
    case = parser.add_mutually_exclusive_group()
    case.add_argument("--pointer-sequence", action="store_true", help="verify move, click and held drag events")
    case.add_argument("--checkpoint-resume", action="store_true", help="verify a partial batch across coordinator exit")
    parser.add_argument("--terminal-snapshot", action="store_true",
                        help="include the terminal screenshot when comparing image transport")
    parser.add_argument("--entry", choices=("mcp-server", "task-jsonl"), default="mcp-server",
                        help="public entry point for model, rig, pointer and checkpoint workflows")
    parser.add_argument("--response-projection", choices=("full", "structured_only"),
                        help="opt in to the MCP response projection for observations and actions")
    parser.add_argument("--window-geometry", type=int, nargs=4, metavar=("X", "Y", "WIDTH", "HEIGHT"),
                        default=(40, 64, 700, 420), help="placement of the disposable Blender window")
    args = parser.parse_args()
    start = time.perf_counter()
    report = {"platform": sys.platform, "entry": args.entry, "calls": [], "cases": [], "success": False,
              "response_projection": args.response_projection or "full"}
    try:
        with tempfile.TemporaryDirectory() as folder:
            directory = Path(folder)
            if args.pointer_sequence:
                (directory / "pointer-benchmark").touch()
            if args.checkpoint_resume:
                (directory / "checkpoint-benchmark").touch()
            env = dict(os.environ, DCC_CUA_BLENDER_BENCH=folder, BLENDER_USER_CONFIG=str(directory / "config"))
            # Leave space for the title bar, taskbar and exterior execution
            # frame even on the hosted Windows and macOS virtual displays.
            launch = [str(args.blender.resolve())]
            if sys.platform == "darwin":
                helper = directory / "blender-launcher"
                subprocess.run(["swiftc", str(ROOT / "scripts/fixtures/blender_macos.swift"), "-o", str(helper)],
                               check=True, timeout=120)
                launch = [str(helper), "launch", folder, str(args.blender.resolve().parents[2])]
            process = subprocess.Popen([*launch, "--factory-startup", "-p", *map(str, args.window_geometry),
                                        "--python", str(ROOT / "scripts/fixtures/blender_scene_readback.py")],
                                       env=env, stdin=subprocess.PIPE if sys.platform == "darwin" else subprocess.DEVNULL,
                                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                                       creationflags=NO_CONSOLE)
            try:
                pid, window = unique_window(process, directory)
                try:
                    if args.pointer_sequence:
                        from test_pointer_workflows import benchmark_pointer
                        benchmark_pointer(args.binary.resolve(), pid, window, directory, report,
                                          entry=args.entry, response_projection=args.response_projection)
                    elif args.checkpoint_resume:
                        from blender_checkpoint_workflow import benchmark_checkpoint
                        benchmark_checkpoint(args.binary.resolve(), pid, window, directory, report,
                                             entry=args.entry, response_projection=args.response_projection)
                    else:
                        benchmark(args.binary.resolve(), pid, window, directory, report,
                                  args.terminal_snapshot, args.response_projection, entry=args.entry)
                        if args.entry == "mcp-server" and args.response_projection == "structured_only":
                            from blender_cli_projection import verify_cli_projection
                            report["cli_projection"] = verify_cli_projection(args.binary, pid, window)
                except Exception:
                    scene = directory / "scene.json"
                    if scene.is_file():
                        report["last_scene"] = json.loads(scene.read_text(encoding="utf-8"))
                    raise
                report["success"] = True
            finally:
                if sys.platform == "darwin":
                    process.stdin.close()
                else:
                    process.terminate()
                try:
                    process.wait(timeout=8)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait(timeout=5)
                if sys.platform == "darwin" and process.returncode:
                    report["success"] = False
                    raise RuntimeError("LaunchServices fixture cleanup did not confirm exit")
    except Exception as error:
        report["failure"] = str(error)
        if error.__context__ and str(error) == "MCP task or process cleanup failed":
            report["failure"] = str(error.__context__)
            report["cleanup_failure"] = str(error)
        raise
    finally:
        report["workflow_wall_ms"] = round((time.perf_counter() - start) * 1000)
        args.report.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()


if __name__ != "__main__":
    from test_owned_workflow_e2e import attest, client, structured


class FocusReadinessTests(unittest.TestCase):
    def test_pre_dispatch_ax_focus_refusal_is_retryable(self):
        for receipt in (
            {"code": "target_unavailable", "reason": "the exact macOS window lacks AX focus",
             "phase": "pre_dispatch", "action_attempted": False,
             "input_sent": "not_sent", "completion": "known"},
            {"code": "target_unavailable", "reason": "the exact macOS window lacks AX focus",
             "phase": "pre_dispatch"},
        ):
            with self.subTest(receipt=receipt):
                self.assertTrue(pre_input_focus_failure(receipt))

    def test_post_dispatch_recorded_and_unrelated_failures_are_not_retryable(self):
        base = {"code": "target_unavailable", "reason": "the exact macOS window lacks AX focus"}
        for override in (
            # Exact receipt archived from the failing exact-source macOS run.
            {"action_attempted": True, "input_sent": "unknown", "completion": "unknown"},
            {"phase": "action_dispatch", "input_sent": "not_sent", "completion": "unknown"},
            {"phase": "pre_dispatch", "input_sent": True},
            {"phase": "pre_dispatch", "completion": "unknown"},
            {"code": "target_unavailable", "reason": "the exact macOS foreground window must be unobscured"},
            {"code": "stale_observation", "reason": "macOS input observation changed"},
        ):
            with self.subTest(override=override):
                self.assertFalse(pre_input_focus_failure(dict(base, **override)))
        self.assertFalse(pre_input_focus_failure({}))

    def test_first_click_retries_pre_dispatch_focus_refusal_with_fresh_snapshot(self):
        report = {"calls": []}
        snapshots = [
            {"observation_id": f"obs-{i}", "observation": {
                "process_id": 101, "window_handle": 29,
                "width": 700, "height": 508,
                "capture_provenance": {"exact_ax_focus": True, "input_exposure": "exposed"},
            }}
            for i in (1, 2)
        ]
        click_calls = []

        def call(method, params):
            if method == "snapshot":
                return snapshots[len(click_calls)]
            click_calls.append(params)
            if len(click_calls) == 1:
                report["tool_failure"] = {
                    "code": "target_unavailable",
                    "reason": "the exact macOS window lacks AX focus",
                    "phase": "pre_dispatch",
                    "action_attempted": False,
                    "input_sent": "not_sent",
                    "completion": "known",
                }
                raise RuntimeError("execute_action failed: target_unavailable (the exact macOS window lacks AX focus)")
            return {"status": "succeeded", "post_snapshot": {"observation": snapshots[1]["observation"]}}

        with patch.object(sys, "platform", "darwin"), patch("time.sleep"), patch(
            "test_blender_workflows.initial_snapshot", return_value=snapshots[1]
        ) as refresh:
            result = first_click_with_readiness_retry(
                call, 101, 29, snapshots[0], (0.5, 0.5), report
            )
        self.assertEqual(result["status"], "succeeded")
        refresh.assert_called_once_with(call, 101, 29, report)
        self.assertEqual(len(click_calls), 2)
        self.assertEqual(click_calls[1]["observation_id"], "obs-2")
        self.assertEqual(report["input_readiness_attempts"], 2)
        self.assertEqual(len(report["input_readiness_failures"]), 1)
        self.assertNotIn("tool_failure", report)

    def test_first_click_never_retries_recorded_post_dispatch_failure(self):
        report = {"calls": []}
        snapshot = {"observation_id": "obs-1", "observation": {
            "process_id": 101, "window_handle": 29, "width": 700, "height": 508,
            "capture_provenance": {"exact_ax_focus": True, "input_exposure": "exposed"},
        }}
        failure = {
            "code": "target_unavailable",
            "reason": "the exact macOS window lacks AX focus",
            "action_attempted": True,
            "input_sent": "unknown",
            "completion": "unknown",
        }
        calls = []

        def call(method, params):
            if method == "snapshot":
                return snapshot
            calls.append(params)
            report["tool_failure"] = dict(failure)
            raise RuntimeError("execute_action failed: target_unavailable (the exact macOS window lacks AX focus)")

        with patch.object(sys, "platform", "darwin"), patch("time.sleep"):
            with self.assertRaisesRegex(RuntimeError, "the exact macOS window lacks AX focus"):
                first_click_with_readiness_retry(call, 101, 29, snapshot, (0.5, 0.5), report)
        self.assertEqual(len(calls), 1)
        self.assertEqual(report["tool_failure"], failure)
        self.assertNotIn("input_readiness_failures", report)

    def test_exhausted_readiness_retries_keep_the_last_failure(self):
        report = {"calls": []}
        failure = {
            "code": "target_unavailable",
            "reason": "the exact macOS window lacks AX focus",
            "phase": "pre_dispatch",
            "action_attempted": False,
            "input_sent": "not_sent",
            "completion": "known",
        }
        snapshot = {"observation_id": "obs-1", "observation": {
            "process_id": 101, "window_handle": 29, "width": 700, "height": 508,
            "capture_provenance": {"exact_ax_focus": True, "input_exposure": "exposed"},
        }}
        calls = []

        def call(method, params):
            if method == "snapshot":
                return snapshot
            calls.append(params)
            report["tool_failure"] = dict(failure)
            raise RuntimeError("execute_action failed: target_unavailable (the exact macOS window lacks AX focus)")

        with patch.object(sys, "platform", "darwin"), patch("time.sleep"):
            with self.assertRaisesRegex(RuntimeError, "the exact macOS window lacks AX focus"):
                first_click_with_readiness_retry(call, 101, 29, snapshot, (0.5, 0.5), report)
        self.assertEqual(len(calls), 3)
        self.assertEqual(len(report["input_readiness_failures"]), 2)
        self.assertEqual(report["tool_failure"], failure)
