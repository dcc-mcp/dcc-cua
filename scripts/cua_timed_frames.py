"""Save a bounded sequence of verified DCC-CUA PNGs and a StageCut capture manifest.

This optional method measures client-ready frames. It does not claim native producer
timestamps or silently fall back from a failed recording. Use the original video
bridge when native DCC-CUA MP4 capture is available.
"""

from __future__ import annotations

import argparse
import json
import os
import platform
import shutil
import subprocess
import time
from pathlib import Path

from cua_window_task import WindowTask, require, sha256_file


def checked_output(command, **kwargs):
    return subprocess.run(
        command, check=True, capture_output=True, text=True, timeout=20, **kwargs
    ).stdout.strip()


def verify_binary(cli, binary, version, arch):
    binary = binary.resolve(strict=True)
    require(binary.is_file() and os.access(binary, os.X_OK), "binary_not_executable")
    supported = checked_output(["/usr/bin/lipo", "-archs", str(binary)]).split()
    require(arch in supported, "binary_architecture_mismatch")
    checked_output(["/usr/bin/codesign", "--verify", "--strict", str(binary)])
    env = dict(
        os.environ,
        DCC_MCP_CUA_BINARY=str(binary),
        DCC_CUA_NO_UPDATE_CHECK="1",
        DCC_MCP_DISABLE_UPDATE_CHECK="1",
        DCC_MCP_CLI_NO_UPDATE_MAINTENANCE="true",
    )
    actual = checked_output([cli, "cua", "--", "--version"], env=env)
    require(actual == f"dcc-cua {version}", "runtime_version_mismatch")
    return {"sha256": sha256_file(binary), "archs": supported, "signature_verified": True}


def record_frames(task, folder: Path, count: int) -> dict:
    require(2 <= count <= 300, "use_2_to_300_frames")
    folder.mkdir(exist_ok=False, parents=True)
    frames = []
    with task:
        start = time.perf_counter_ns()
        epoch = time.time_ns()
        offset = epoch - (start + time.perf_counter_ns()) // 2
        previous = -1
        for i in range(count):
            dest = folder / f"f{i:06d}.png"
            sample, _ = task.frame(preview=dest)
            require(
                all(n > 0 and n % 2 == 0 for n in task.shape),
                "StageCut_requires_even_window_pixels",
            )
            ready = sample["ready_ns"]
            require(ready > previous, "frame_clock_regressed")
            previous = ready
            frames.append(
                {
                    "file": dest.name,
                    "epochSeconds": (ready + offset) / 1e9,
                    "sha256": sha256_file(dest),
                    "backend": sample["backend"],
                    "sequence": sample.get("sequence"),
                    "generation": task.last_generation,
                }
            )
        stopped = (time.perf_counter_ns() + offset) / 1e9
    require(stopped > frames[-1]["epochSeconds"], "invalid_tail")
    result = {
        "source": "dcc-cua/exact-window-png",
        "timing": "client_png_ready",
        "stopEpochSeconds": stopped,
        "viewport": dict(zip(("width", "height"), task.shape)),
        "events": [],
        "frames": frames,
        "binding": {
            "provider": "dcc-cua",
            "version": task.version,
            "pid": task.pid,
            "window_id": task.hwnd,
            "runtime_sha256": task.binary_hash,
            "native_key": task.instance,
            "mapping": task.mapping,
        },
    }
    with (folder / "manifest.json").open("x", encoding="utf-8") as f:
        json.dump(result, f, indent=2)
    return result


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--runtime", type=Path, required=True)
    p.add_argument("--version", required=True)
    p.add_argument("--pid", type=int, required=True)
    p.add_argument("--window-id", type=int, required=True)
    p.add_argument("--label", required=True)
    p.add_argument("--frames", type=int, default=20)
    p.add_argument("--out", type=Path, required=True)
    args = p.parse_args()
    system = platform.system()
    require(system in ("Windows", "Darwin"), "unsupported_platform")
    require(
        args.pid > 0 and args.window_id > 0 and args.label.strip(),
        "exact_window_required",
    )
    if system == "Darwin":
        cli = shutil.which("dccmcp")
        require(cli and args.window_id <= 0xFFFFFFFF, "macos_window_or_runtime_invalid")
        verify_binary(cli, args.runtime, args.version, platform.machine())
    print(
        f"provider=dcc-cua runtime={args.version} pid={args.pid} hwnd={args.window_id}",
        flush=True,
    )
    task = WindowTask(
        args.runtime,
        args.version,
        args.pid,
        args.window_id,
        args.label,
        methods=("recording_start", "recording_state", "recording_stop"),
    )
    task.scope["allow_recording"] = True
    os.environ["DCC_CUA_RECORDING_OUTPUT_ROOT"] = str(args.out.resolve())
    data = record_frames(task, args.out, args.frames)
    print(
        json.dumps(
            {
                "manifest": str(args.out.resolve() / "manifest.json"),
                "frames": len(data["frames"]),
                "timing": data["timing"],
            }
        )
    )


if __name__ == "__main__":
    main()
