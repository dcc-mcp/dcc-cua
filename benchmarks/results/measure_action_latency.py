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

This script does not launch, move, focus or click any window on its own beyond
the granted task actions; bring the target window to the foreground yourself
before running. It does not read credentials or desktop CLI profiles.

Usage:
  DCC_CUA_BENCH_BINARY=/path/to/dcc-cua DCC_CUA_ACTION_PROFILE=1 \
    python measure_action_latency.py --pid PID --hwnd HWND \
      --pads 'x1,y1;x2,y2;...' --rounds 6 --output result.json
"""
from __future__ import annotations

import argparse
import json
import os
import statistics
import subprocess
import time
from pathlib import Path

DEFAULT_BINARY = "dcc-cua"
RESPONSE_PROJECTION = "full"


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
            raise RuntimeError(f"MCP initialize failed: {init}")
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
                raise RuntimeError(resp["error"])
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
        body = result.get("structuredContent")
        if body is None:
            text = next(
                (c["text"] for c in result.get("content", []) if c.get("type") == "text"),
                "{}",
            )
            body = json.loads(text)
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


def percentile(values: list[float], q: float) -> float:
    ordered = sorted(values)
    index = round((len(ordered) - 1) * q)
    return ordered[max(0, min(len(ordered) - 1, index))]


def summarize(samples: list[float]) -> dict:
    if not samples:
        return {}
    return {
        "n": len(samples),
        "min_ms": round(min(samples), 1),
        "p50_ms": round(percentile(samples, 0.5), 1),
        "p95_ms": round(percentile(samples, 0.95), 1),
        "max_ms": round(max(samples), 1),
        "mean_ms": round(statistics.mean(samples), 1),
    }


def start_window_task(mcp: Mcp, pid: int, hwnd: int) -> str:
    body, _ = mcp.call("start_task", {
        "application_label": "action-latency-benchmark",
        "surface": "window",
        "target_process_id": pid,
        "target_window_handle": hwnd,
        "observation_mode": "pixels_only",
        "allowed_methods": ["snapshot", "execute_action", "execute_batch"],
        "allowed_actions": [{
            "action": "click",
            "input_kind": "raw_input",
            "authorization_category": "raw_input",
            "secret_input": False,
        }],
    })
    if not body.get("ok"):
        raise RuntimeError(f"start_task refused: {body}")
    return body["task_id"]


def phase_deltas(before: dict, after: dict) -> dict:
    a = before.get("action_profile") or {}
    b = after.get("action_profile") or {}
    out = {}
    for key in ("returned", "pre_dispatch", "input_queue", "native_action",
                "post_wait", "post_observation", "verification", "pixel_projection"):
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
    return out


def post_observation_id(body: dict, mode: str, round_index: int) -> str:
    if not body.get("success"):
        raise RuntimeError(f"{mode} failed at round {round_index}: {json.dumps(body)[:800]}")
    snapshot = body.get("post_snapshot") or {}
    if snapshot.get("success") is False or not snapshot.get("observation_id"):
        raise RuntimeError(
            f"{mode} post_snapshot failed at round {round_index}: {json.dumps(snapshot)[:800]}"
        )
    return snapshot["observation_id"]


def run_mode(mcp: Mcp, tid: str, pads: list[tuple[int, int]], mode: str,
             rounds: int, delay_ms: int) -> dict:
    snap, _ = mcp.call("dcc_cua_task_call", {
        "task_id": tid, "method": "snapshot", "params": {},
        "response_projection": RESPONSE_PROJECTION,
    })
    obs = snap.get("observation_id")
    if not obs:
        raise RuntimeError(f"initial snapshot failed: {snap}")
    before, _ = mcp.call("dcc_cua_metrics", {})
    samples = []
    for i in range(rounds):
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
            for j in range(len(pads)):
                x, y = pads[(idx + j) % len(pads)]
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
        obs = post_observation_id(body, mode, i)
        samples.append(elapsed)
    after, _ = mcp.call("dcc_cua_metrics", {})
    return {
        "mode": mode,
        "post_snapshot_delay_ms": delay_ms,
        "response_projection": RESPONSE_PROJECTION,
        "rounds": rounds,
        "clicks": rounds if mode == "serial" else rounds * len(pads),
        "rpc_ms": samples,
        "rpc_summary": summarize(samples),
        "total_rpc_ms": round(sum(samples), 1),
        "host_phases": phase_deltas(before, after),
        "task_methods": after.get("task_methods"),
        "observations": after.get("observations"),
    }


def parse_pads(raw: str) -> list[tuple[int, int]]:
    pads = []
    for token in raw.split(";"):
        x, y = token.split(",")
        pads.append((int(x), int(y)))
    if not pads:
        raise ValueError("--pads must contain at least one x,y pair")
    return pads


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--pid", type=int, required=True)
    ap.add_argument("--hwnd", type=int, required=True)
    ap.add_argument("--pads", required=True,
                    help="semicolon-separated x,y observation-pixel centers")
    ap.add_argument("--rounds", type=int, default=6)
    ap.add_argument("--output", required=True)
    ap.add_argument("--modes", nargs="+",
                    default=["serial0", "serial75", "batch0"],
                    choices=["serial0", "serial75", "batch0"])
    args = ap.parse_args()
    if args.rounds < 1:
        ap.error("--rounds must be at least 1")

    pads = parse_pads(args.pads)
    mcp = Mcp(binary_path())
    tid = None
    try:
        tid = start_window_task(mcp, args.pid, args.hwnd)
        report = {
            "schema": "dcc-cua.action-latency.v1",
            "pid": args.pid,
            "hwnd": args.hwnd,
            "pads": pads,
            "response_projection": RESPONSE_PROJECTION,
            "profile_enabled": "action_profile" in mcp.call("dcc_cua_metrics", {})[0],
            "modes": {},
        }
        for mode in args.modes:
            delay = 75 if mode == "serial75" else 0
            kind = "batch" if mode == "batch0" else "serial"
            result = run_mode(mcp, tid, pads, kind, args.rounds, delay)
            report["modes"][mode] = result
            print(mode, result["rpc_summary"], result["host_phases"], flush=True)
        Path(args.output).write_text(json.dumps(report, indent=2), encoding="utf-8")
        print(f"wrote {args.output}")
    finally:
        mcp.close(tid)


if __name__ == "__main__":
    main()
