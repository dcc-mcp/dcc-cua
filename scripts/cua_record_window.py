"""Record one explicitly authorized Windows application via DCC-CUA.

By default retain only the native capture. Optional StageCut encoding operates
on the completed recording and never attaches to the window or desktop.
"""

from __future__ import annotations

import argparse
import json
import os
import platform
import time
from pathlib import Path

from cua_stagecut import encode, import_project, sha256, validate_recording
from cua_window_task import Refusal, WindowTask, require


def record(task, seconds: float) -> None:
    """No activation or input. A rejected recording never falls back to snapshots."""
    task.start_live(30, 4096)
    first, _ = task.frame()
    require(
        first["backend"] == "dcc-cua-wgc-exact-window", "native_wgc_window_required"
    )
    task.call("recording_start")
    interrupted = False
    try:
        stop = time.monotonic() + seconds
        while True:
            state = task.call("recording_state")["structuredContent"]["result"]
            require(
                not state.get("video_paused")
                and not state.get("terminal_reason")
                and state.get("active") is not False,
                "paused_or_ended",
            )
            left = stop - time.monotonic()
            if left <= 0:
                break
            time.sleep(min(left, 0.4))
    except Refusal as exc:
        interrupted = "user_interrupted" in str(exc)
        raise
    finally:
        if not interrupted:
            task.call("recording_stop")


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--runtime", type=Path, required=True)
    p.add_argument("--version", required=True)
    p.add_argument("--pid", type=int, required=True)
    p.add_argument("--hwnd", type=int, required=True)
    p.add_argument("--label", required=True)
    p.add_argument("--seconds", type=float, default=6)
    p.add_argument("--out", type=Path, required=True, help="New local take directory")
    p.add_argument(
        "--quality",
        choices=("preview", "master"),
        default="preview",
        help="master retains native BGRA and creates a verified lossless RGB MP4 for zooms",
    )
    p.add_argument(
        "--archive-only",
        action="store_true",
        help="Keep the lossless archive without an offline RGB conversion",
    )
    p.add_argument("--stagecut", type=Path)
    p.add_argument(
        "--project",
        action="store_true",
        help="Create an editable project from the original video",
    )
    p.add_argument("--sha256", help="Trusted SHA-256 of StageCut")
    p.add_argument("--fps", type=int, default=30, help="StageCut output cadence")
    args = p.parse_args()
    if platform.system() != "Windows":
        p.error(
            "Native WGC recording requires Windows. See cua_timed_frames.py for the explicit snapshot method."
        )
    if (
        args.pid <= 0
        or args.hwnd <= 0
        or not args.label.strip()
        or not 1 <= args.seconds <= 120
    ):
        p.error("Expected an application label, positive PID/HWND and 1..120 seconds")
    if bool(args.stagecut) != bool(args.sha256) or not 1 <= args.fps <= 120:
        p.error("Set --stagecut and --sha256 together. Use 1..120 fps.")
    if args.archive_only and (args.quality != "master" or args.stagecut):
        p.error("--archive-only requires --quality master without a StageCut export")
    if args.quality == "master" and args.stagecut and not args.project:
        p.error("Use --project for native lossless StageCut editing")
    if args.quality == "master" and not args.archive_only:
        from cua_master import _deps

        _deps()
    if args.project and not args.stagecut:
        p.error("--project requires StageCut with import-cua")
    if args.stagecut:
        require(
            sha256(args.stagecut) == args.sha256.lower(), "stagecut_digest_mismatch"
        )
    print(
        f"provider=dcc-cua runtime={args.version} pid={args.pid} hwnd={args.hwnd}",
        flush=True,
    )
    folder = args.out.resolve()
    folder.mkdir(exist_ok=False, parents=True)
    os.environ["DCC_CUA_RECORDING_OUTPUT_ROOT"] = str(folder)
    os.environ["DCC_CUA_RECORDING_MASTER"] = (
        "lossless" if args.quality == "master" else "off"
    )
    methods = ("recording_start", "recording_state", "recording_stop")
    task = WindowTask(
        args.runtime,
        args.version,
        args.pid,
        args.hwnd,
        args.label,
        live=True,
        methods=methods,
        timeout=90,
    )
    task.scope["allow_recording"] = True
    with task:
        record(task, args.seconds)
    sources = list(folder.glob("task-*/showcase.manifest.json"))
    require(
        len(sources) == 1 and sources[0].resolve().parent.parent == folder,
        "missing_or_ambiguous_recording",
    )
    source = sources[0].parent
    data = validate_recording(source, args.pid, args.hwnd)
    path = source / "showcase.mp4"
    require(path.is_file() and path.resolve().parent == source, "missing_native_video")
    report = {
        "provider": "dcc-cua",
        "runtime": args.version,
        "runtime_sha256": task.binary_hash,
        "pid": args.pid,
        "hwnd": args.hwnd,
        "native": str(path),
        "duration_ms": data.duration_ms,
        "frames": len(data.rows),
        "native_sha256": sha256(path),
        "observed_fps": round(1000 * len(data.rows) / data.duration_ms, 4),
        "cleanup": task.cleanup,
    }
    report["quality"] = args.quality
    if args.quality == "master":
        from cua_master import archive_info

        report["master"] = archive_info(source, data)
    with (folder / "take.json").open("x", encoding="utf8") as f:
        json.dump(report, f, indent=2)
    if args.quality == "master" and not args.archive_only:
        from cua_master import export_master, project_from_master

        output = folder / "master.mp4"
        receipt = export_master(source, data, output)
        report.update(rgb_verified=True, lossless_video=str(output))
        if args.project:
            project = folder / "stagecut-project.json"
            project_from_master(
                source, data, receipt, output, args.stagecut, args.sha256, project
            )
            report.update(project=str(project), mapping_verified=True)
    elif args.project:
        output = folder / "stagecut-project.json"
        digest = import_project(source, data, args.stagecut, args.sha256, output)
        require(digest == report["native_sha256"], "source_changed")
        report.update(project=str(output), mapping_verified=True)
    elif args.stagecut:
        output = folder / "stagecut.mp4"
        digest = encode(source, data, args.stagecut, args.sha256, output, args.fps)
        require(digest == report["native_sha256"], "source_changed")
        report.update(stagecut=str(output), delivery_fps=args.fps)
    print(json.dumps(report))


if __name__ == "__main__":
    main()
