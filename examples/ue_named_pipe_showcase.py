#!/usr/bin/env python3
"""Example: Automate Unreal Engine (UE 4.18–5.x) via the in-process C++ Slate
Named Pipe probe while coordinating an interactive-desktop MCP recorder
(such as `dcc-mcp-obs` or OpenCine/OpenScreen MCP) so recording is unaffected
by non-interactive agent executor desktop isolation.

Usage:
    python examples/ue_named_pipe_showcase.py --pid <UE_PID> [--recorder-mcp-url http://127.0.0.1:8765/mcp]
"""

from __future__ import annotations

import argparse
import json
import os
import time
import urllib.request
from pathlib import Path
from typing import Any, Dict, Optional, Tuple


def load_ue_receipt(pid: int) -> Dict[str, Any]:
    receipt_path = (
        Path(os.environ["LOCALAPPDATA"]) / "dcc-cua" / "ue-probes" / f"ue-{pid}.json"
    )
    if not receipt_path.exists():
        raise FileNotFoundError(
            f"No live UE probe receipt found at {receipt_path}. "
            "Ensure DccMcpUnreal plugin is enabled in the target UE Editor."
        )
    return json.loads(receipt_path.read_text(encoding="utf-8"))


def pipe_rpc(pipe_name: str, token: str, method: str, **kwargs: Any) -> Tuple[Dict[str, Any], float]:
    payload = {"schema": "dcc-cua.ue-probe.v1", "token": token, "method": method, **kwargs}
    raw = (json.dumps(payload) + "\n").encode("utf-8")
    t0 = time.perf_counter()
    with open(pipe_name, "r+b", buffering=0) as pipe:
        pipe.write(raw)
        buf = bytearray()
        while not buf.endswith(b"\n"):
            ch = pipe.read(1)
            if not ch:
                break
            buf.extend(ch)
    return json.loads(buf.decode("utf-8")), round((time.perf_counter() - t0) * 1000.0, 2)


def call_recorder_mcp(url: Optional[str], tool_name: str, arguments: Dict[str, Any]) -> None:
    """Optional MCP Streamable HTTP hook for dcc-mcp-obs / OpenCine MCP recorder."""
    if not url:
        return
    body = json.dumps(
        {
            "jsonrpc": "2.0",
            "id": int(time.time() * 1000),
            "method": "tools/call",
            "params": {"name": tool_name, "arguments": arguments},
        }
    ).encode("utf-8")
    req = urllib.request.Request(
        url,
        data=body,
        headers={"Content-Type": "application/json", "Accept": "application/json"},
        method="POST",
    )
    try:
        with urllib.request.urlopen(req, timeout=5) as resp:
            resp.read()
    except Exception as exc:
        print(f"[recorder-mcp] skipped {tool_name}: {exc}")


def main() -> None:
    parser = argparse.ArgumentParser(description="UE Named Pipe CUA + MCP Recorder Showcase")
    parser.add_argument("--pid", type=int, required=True, help="Target UE4Editor/UnrealEditor PID")
    parser.add_argument(
        "--recorder-mcp-url",
        default=os.environ.get("DCC_MCP_RECORDER_URL"),
        help="Optional MCP endpoint for dcc-mcp-obs or OpenCine/OpenScreen recorder",
    )
    args = parser.parse_args()

    receipt = load_ue_receipt(args.pid)
    pipe_name, token = receipt["pipe_name"], receipt["token"]
    ping, ping_ms = pipe_rpc(pipe_name, token, "ping")
    print(f"[ue-probe] connected ({ping_ms} ms): {ping}")

    call_recorder_mcp(args.recorder_mcp_url, "start_recording", {"profile": "ue_cua_showcase"})
    try:
        for query in ("Cube", "PointLight", "PlayerStart"):
            snap, rt_ms = pipe_rpc(pipe_name, token, "snapshot", max_nodes=200)
            refs = snap["result"]["refs"]
            print(
                f"[ue-probe] snapshot in_proc={snap['result']['elapsed_ms']}ms "
                f"ipc={rt_ms}ms refs={len(refs)}"
            )
            search = next(
                (
                    r
                    for r in refs
                    if r["role"] in ("searchbox", "textbox")
                    and "type" in r["actions"]
                    and not r["states"]["sensitive"]
                ),
                None,
            )
            if search:
                res, act_ms = pipe_rpc(
                    pipe_name,
                    token,
                    "type",
                    snapshot_id=snap["result"]["snapshot_id"],
                    ref=search["ref"],
                    text=query,
                    replace=True,
                )
                print(f"[ue-probe] type '{query}' -> ok={res.get('ok')} ({act_ms} ms)")
                time.sleep(1.0)
    finally:
        call_recorder_mcp(args.recorder_mcp_url, "stop_recording", {})


if __name__ == "__main__":
    main()
