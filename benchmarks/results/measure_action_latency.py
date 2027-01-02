"""Repeatable per-click latency benchmark for one exact pixels_only window.

Drives a single `dcc-cua mcp-server --via local` connection against one already
foreground exact window. For each mode it issues fixed-coordinate clicks, reuses
the returned post-action observation, and records client wall time plus the
opt-in Host phase totals (set DCC_CUA_ACTION_PROFILE=1).

All task calls use the default `response_projection: "full"` so the measured RPC
includes the same native post-action image block in every mode. Standard MCP
`initialize` responses return `result` directly, while `tools/call` responses
wrap the payload in `structuredContent` (or `content[].text`); the client keeps
those two decoding paths separate.

Bring the isolated target to the foreground before running, or use --activate
to request one verified activation inside the same window task. There are no
retries of an input or activation.

Usage:
  DCC_CUA_BENCH_BINARY=/path/to/dcc-cua DCC_CUA_ACTION_PROFILE=1 \
    python measure_action_latency.py --pid PID --hwnd HWND \
      --pads 'x1,y1;x2,y2;...;x6,y6' --cycles 6 --output result.json
"""
from __future__ import annotations

import argparse
import json
import math
import os
import statistics
import subprocess
import time
from pathlib import Path

DEFAULT_BINARY = "dcc-cua"
RESPONSE_PROJECTION = "full"
PAD_COUNT = 6
HOST_PHASES = (
    "returned", "session_authorization", "input_queue", "batch_lease", "pre_dispatch",
    "overlay_yield", "overlay_restore", "native_action", "post_wait", "post_observation",
    "initial_target", "capture_exclusion", "validation_capture", "target_refresh",
    "publication_target", "publication_capture", "verification", "pixel_projection",
    "post_observation_outer", "response_projection",
)
# Host and MCP each contribute one response_projection sample per execute_action;
# mean_ms would halve the per-action cost. Report per-action total_ms / rounds.
HOST_PHASE_PER_ACTION = "response_projection"


def binary_path() -> str:
    return os.environ.get("DCC_CUA_BENCH_BINARY", DEFAULT_BINARY)


class Mcp:
    def __init__(self, exe: str) -> None:
        self.p = subprocess.Popen(
            [exe, "mcp-server", "--via", "local"],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
            text=True,
            encoding="utf-8",
            bufsize=1,
        )
        self.seq = 0
        init = self.rpc("initialize", {
            "protocolVersion": "2025-03-26",
            "capabilities": {},
            "clientInfo": {"name": "dcc-cua-action-latency", "version": "1.0"},
        })
        if not isinstance(init.get("protocolVersion"), str):
            raise RuntimeError("MCP initialize failed")
        self.notify("notifications/initialized")

    def notify(self, method: str, params: dict | None = None) -> None:
        self.p.stdin.write(json.dumps(
            {"jsonrpc": "2.0", "method": method, "params": params or {}},
            separators=(",", ":"),
        ) + "\n")
        self.p.stdin.flush()

    def send(self, payload: dict) -> tuple[dict, float]:
        started = time.perf_counter()
        self.p.stdin.write(json.dumps(payload, separators=(",", ":")) + "\n")
        self.p.stdin.flush()
        sid = payload["id"]
        while True:
            line = self.p.stdout.readline()
            if not line:
                raise RuntimeError("mcp-server closed stdout")
            try:
                resp = json.loads(line)
            except json.JSONDecodeError:
                continue
            if resp.get("id") != sid:
                continue
            elapsed_ms = (time.perf_counter() - started) * 1000
            if "error" in resp:
                raise RuntimeError("MCP request failed")
            return resp["result"], elapsed_ms

    def rpc(self, method: str, params: dict | None = None) -> dict:
        self.seq += 1
        payload = {"jsonrpc": "2.0", "id": self.seq, "method": method}
        if params is not None:
            payload["params"] = params
        body, _ = self.send(payload)
        return body

    def call(self, tool: str, arguments: dict | None = None) -> tuple[dict, float]:
        self.seq += 1
        payload = {"jsonrpc": "2.0", "id": self.seq, "method": "tools/call",
                   "params": {"name": tool, "arguments": arguments or {}}}
        result, elapsed_ms = self.send(payload)
        if result.get("isError"):
            raise RuntimeError(f"{tool} returned an error")
        body = result.get("structuredContent")
        if body is None:
            text = next(
                (c["text"] for c in result.get("content", []) if c.get("type") == "text"),
                "{}",
            )
            body = json.loads(text)
        if (tool == "dcc_cua_task_call" and (arguments or {}).get("method") != "change_window_state"
                and body.get("success") is not False):
            if not any(block.get("type") == "image" and block.get("mimeType") == "image/png"
                       and block.get("data") for block in result.get("content", [])):
                raise RuntimeError("full response missing the PNG readback")
        return body, elapsed_ms

    def close(self, task_id: str | None = None) -> None:
        if task_id:
            try:
                self.call("stop_task", {"task_id": task_id})
            except Exception:
                pass
        try:
            self.p.terminate()
            self.p.wait(timeout=5)
        except Exception:
            self.p.kill()


def summarize(samples: list[float]) -> dict:
    if not samples:
        return {}
    return {
        "n": len(samples),
        "min_ms": round(min(samples), 1),
        "p50_ms": round(statistics.median(samples), 1),
        "p95_ms": round(sorted(samples)[math.ceil(len(samples) * 0.95) - 1], 1),
        "max_ms": round(max(samples), 1),
        "mean_ms": round(statistics.mean(samples), 1),
    }


def start_window_task(mcp: Mcp, pid: int, hwnd: int, *, activate: bool = False) -> str:
    methods = ["snapshot", "execute_action", "execute_batch"]
    if activate:
        methods.extend(["get_window_state", "change_window_state"])
    body, _ = mcp.call("start_task", {
        "application_label": "action-latency-benchmark",
        "surface": "window",
        "target_process_id": pid,
        "target_window_handle": hwnd,
        "observation_mode": "pixels_only",
        "allowed_methods": methods,
        "allowed_actions": [{
            "action": "click",
            "input_kind": "raw_input",
            "authorization_category": "raw_input",
            "secret_input": False,
        }],
    })
    if not body.get("ok"):
        raise RuntimeError("start_task refused")
    target = body.get("target") or {}
    version = body.get("runtime_version")
    if (body.get("provider") != "dcc-cua" or not isinstance(version, str) or not version.strip()
            or not isinstance(target, dict)
            or target.get("process_id") != pid or target.get("window_handle") != hwnd):
        mcp.call("stop_task", {"task_id": body["task_id"]})
        raise RuntimeError("start_task did not bind the requested runtime and exact window")
    print(f"provider=dcc-cua runtime_version={version} PID={pid} HWND={hwnd}", flush=True)
    return body["task_id"]


def activate_fixture(mcp: Mcp, tid: str, pid: int, hwnd: int) -> None:
    result, _ = mcp.call("dcc_cua_task_call", {
        "task_id": tid, "method": "change_window_state", "params": {"operation": "activate"},
    })
    state = result.get("state") or {}
    if (state.get("process_id") != pid or state.get("window_handle") != hwnd
            or state.get("foreground") is not True or state.get("root_overlap") is not False):
        raise RuntimeError("fixture activation did not confirm an unobstructed target")


def phase_deltas(before: dict, after: dict, actions: int = 0) -> dict:
    a = before.get("action_profile") or {}
    b = after.get("action_profile") or {}
    out = {}
    for key in HOST_PHASES:
        ca = a.get(key, {}).get("count", 0)
        cb = b.get(key, {}).get("count", 0)
        na = a.get(key, {}).get("total_ns", 0)
        nb = b.get(key, {}).get("total_ns", 0)
        if cb > ca:
            out[key] = {
                "count": cb - ca,
                "mean_ms": round(((nb - na) / (cb - ca)) / 1e6, 1),
                "total_ms": round((nb - na) / 1e6, 1),
            }
    per_action = out.get(HOST_PHASE_PER_ACTION)
    if per_action is not None and actions > 0:
        per_action["per_action_ms"] = round(per_action["total_ms"] / actions, 1)
    return out


def post_observation_id(body: dict, mode: str, round_index: int, previous: str) -> str:
    if body.get("success") is not True or body.get("observation_required"):
        raise RuntimeError(f"{mode} failed at round {round_index}")
    if mode == "batch":
        results = body.get("results") or []
        if (body.get("completed_steps") != PAD_COUNT or len(results) != PAD_COUNT
                or any(step.get("step_index") != index or step.get("success") is not True
                       for index, step in enumerate(results))):
            raise RuntimeError(f"incomplete or unordered batch receipt at round {round_index}")
    snapshot = body.get("post_snapshot") or {}
    obs = snapshot.get("observation_id")
    if (snapshot.get("success") is not True or not isinstance(obs, str)
            or not obs or obs == previous):
        raise RuntimeError(f"{mode} missing fresh post_snapshot at round {round_index}")
    return obs


def verify_events(events: list[dict], modes: dict) -> dict:
    """Validate the fixture's entire trusted event stream, independently of Host receipts."""
    if len(events) != 2 * sum(mode["clicks"] for mode in modes.values()):
        raise ValueError("missing or extra target events")
    previous = -1
    offset = 0
    verified = {}
    for name, mode in modes.items():
        spans = []
        for click in range(mode["clicks"]):
            pad = click % PAD_COUNT + 1
            for kind in ("pointerdown", "click"):
                event = events[offset]
                stamp = event.get("t_ms")
                if (event.get("type") != kind or type(event.get("pad")) is not int
                        or event["pad"] != pad
                        or event.get("trusted") is not True
                        or type(stamp) not in (float, int) or not math.isfinite(stamp)
                        or stamp < 0 or stamp < previous):
                    raise ValueError(f"{name} invalid target event at index {offset}")
                if kind == "pointerdown" and pad == 1:
                    first_down = stamp
                if kind == "click" and pad == PAD_COUNT:
                    spans.append(stamp - first_down)
                previous = stamp
                offset += 1
        verified[name] = {"ordered_clicks": mode["clicks"], "six_pad_span_ms": summarize(spans)}
    return verified


def run_mode(mcp: Mcp, tid: str, pads: list[tuple[int, int]], mode: str,
             rounds: int, delay_ms: int) -> dict:
    snap, snapshot_ms = mcp.call("dcc_cua_task_call", {
        "task_id": tid, "method": "snapshot", "params": {},
        "response_projection": RESPONSE_PROJECTION,
    })
    obs = snap.get("observation_id")
    if not isinstance(obs, str) or not obs or snap.get("success") is False:
        raise RuntimeError("initial snapshot failed")
    before, _ = mcp.call("dcc_cua_metrics", {})
    samples = []
    cycle_times = []
    calls_per_cycle = PAD_COUNT if mode == "serial" else 1
    for i in range(rounds):
        if i % calls_per_cycle == 0:
            cycle_start = time.perf_counter()
        idx = i % len(pads)
        if mode == "serial":
            x, y = pads[idx]
            args = {
                "task_id": tid,
                "method": "execute_action",
                "params": {
                    "observation_id": obs,
                    "action": {"action": "click", "x": x, "y": y,
                               "input_kind": "raw_input", "intent": "ordinary_edit",
                               "delivery_mode": "foreground", "modifiers": []},
                    "capture_after": True,
                    "post_snapshot_delay_ms": delay_ms,
                },
                "response_projection": RESPONSE_PROJECTION,
            }
            body, elapsed = mcp.call("dcc_cua_task_call", args)
        else:
            actions = []
            for x, y in pads:
                actions.append({"action": "click", "x": x, "y": y,
                                "input_kind": "raw_input", "intent": "ordinary_edit",
                                "delivery_mode": "foreground", "modifiers": []})
            body, elapsed = mcp.call("dcc_cua_task_call", {
                "task_id": tid,
                "method": "execute_batch",
                "params": {
                    "observation_id": obs,
                    "actions": actions,
                    "settle_ms": 0,
                    "post_snapshot": {"mode": "full"},
                },
            })
        obs = post_observation_id(body, mode, i, obs)
        samples.append(elapsed)
        if (i + 1) % calls_per_cycle == 0:
            cycle_times.append((time.perf_counter() - cycle_start) * 1000)
    after, _ = mcp.call("dcc_cua_metrics", {})
    phases = phase_deltas(before, after, rounds)
    clicks = rounds if mode == "serial" else rounds * len(pads)
    if "action_profile" in before or "action_profile" in after:
        for key, expected in (("returned", rounds), ("native_action", clicks),
                              ("post_observation", rounds)):
            if phases.get(key, {}).get("count") != expected:
                raise RuntimeError(f"{mode} unexpected {key} count in Host profile")
    return {
        "mode": mode,
        "post_snapshot_delay_ms": delay_ms,
        "response_projection": RESPONSE_PROJECTION,
        "rounds": rounds,
        "clicks": clicks,
        "initial_snapshot_ms": round(snapshot_ms, 1),
        "six_pad_wall_ms": summarize(cycle_times),
        "rpc_ms": samples,
        "rpc_summary": summarize(samples),
        "total_rpc_ms": round(sum(samples), 1),
        "host_phases": phases,
    }


def parse_pads(raw: str) -> list[tuple[int, int]]:
    pads = []
    for token in raw.split(";"):
        x, y = token.split(",")
        pads.append((int(x), int(y)))
    if len(pads) != PAD_COUNT or len(set(pads)) != PAD_COUNT or any(min(pad) < 0 for pad in pads):
        raise ValueError("--pads requires six distinct nonnegative centers in order")
    return pads


def read_events(path: Path, expected: int) -> list[dict]:
    """Let the fixture flush its last queued acknowledgement outside RPC timing."""
    deadline = time.monotonic() + 2
    while True:
        try:
            lines = path.read_text(encoding="utf-8").splitlines()
        except FileNotFoundError:
            lines = []
        if len(lines) >= expected or time.monotonic() >= deadline:
            return [json.loads(line) for line in lines]
        time.sleep(0.02)


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--pid", type=int, required=True)
    ap.add_argument("--hwnd", type=int, required=True)
    ap.add_argument("--activate", action="store_true", help="activate the exact isolated fixture once before measuring")
    ap.add_argument("--pads", required=True,
                    help="semicolon-separated x,y observation-pixel centers")
    count = ap.add_mutually_exclusive_group()
    count.add_argument("--rounds", type=int, default=6, help="legacy RPC count per mode")
    count.add_argument("--cycles", type=int, help="complete six-pad runs per mode")
    ap.add_argument("--events", type=Path, help="fresh JSONL event log written by the fixture")
    ap.add_argument("--output", required=True)
    ap.add_argument("--modes", nargs="+",
                    default=["serial0", "serial75", "batch0"],
                    choices=["serial0", "serial75", "batch0"])
    args = ap.parse_args()
    if args.rounds < 1 or (args.cycles is not None and args.cycles < 1):
        ap.error("counts must be positive")
    if args.pid <= 0 or args.hwnd <= 0 or len(set(args.modes)) != len(args.modes):
        ap.error("expected a positive PID/HWND and unique modes")
    if args.events and (args.events.exists() or args.events.resolve() == Path(args.output).resolve()):
        ap.error("--events requires a new, separate fixture log")
    try:
        pads = parse_pads(args.pads)
    except ValueError as exc:
        ap.error(str(exc))
    mcp = Mcp(binary_path())
    tid = None
    try:
        tid = start_window_task(mcp, args.pid, args.hwnd, activate=args.activate)
        if args.activate:
            activate_fixture(mcp, tid, args.pid, args.hwnd)
        report = {
            "schema": "dcc-cua.action-latency.v2",
            "target_events": None,
            "response_projection": RESPONSE_PROJECTION,
            "profile_enabled": "action_profile" in mcp.call("dcc_cua_metrics", {})[0],
            "modes": {},
        }
        for mode in args.modes:
            delay = 75 if mode == "serial75" else 0
            kind = "batch" if mode == "batch0" else "serial"
            rounds = args.rounds
            if args.cycles is not None:
                rounds = args.cycles * (PAD_COUNT if kind == "serial" else 1)
            result = run_mode(mcp, tid, pads, kind, rounds, delay)
            report["modes"][mode] = result
            print(mode, result["rpc_summary"], result["host_phases"], flush=True)
    finally:
        mcp.close(tid)
    if args.events:
        expected = 2 * sum(m["clicks"] for m in report["modes"].values())
        report["target_events"] = verify_events(read_events(args.events, expected), report["modes"])
    Path(args.output).write_text(json.dumps(report, indent=2), encoding="utf-8")
    print(f"wrote {args.output}")


if __name__ == "__main__":
    main()
