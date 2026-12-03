"""Measure real-window DCC-CUA snapshot latency and Baseline vs SASH context budgets.

Read-only by default: captures real exact-window screenshots via `dcc-cua snapshot`
without injecting any mouse or keyboard input, then replays the captured frames
through both an unbounded baseline context and `SashObservationContext` (PR-1) to
report concrete wall-clock capture timings and active context byte/frame savings.
"""

from __future__ import annotations

import argparse
import json
from pathlib import Path
import statistics
import subprocess
import sys
import tempfile
from time import perf_counter
from typing import Any, Dict, List

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "skills/cua-cli/scripts"))
from sash_context import RecentObservation, SashObservationContext  # noqa: E402


def _percentile(values: List[float], pct: float) -> float:
    if not values:
        return 0.0
    ordered = sorted(values)
    index = max(0, min(len(ordered) - 1, int(round((pct / 100.0) * (len(ordered) - 1)))))
    return round(ordered[index], 2)


def run_benchmark(
    *,
    cua_bin: str,
    pid: int,
    window_id: int,
    steps: int,
    milestone_every: int,
    pixels_only: bool,
    max_episodic: int,
    max_recent: int,
) -> Dict[str, Any]:
    capture_latencies_ms: List[float] = []
    frame_sizes_bytes: List[int] = []
    sash = SashObservationContext(max_episodic=max_episodic, max_recent=max_recent)
    unbounded_peak_frames = 0
    unbounded_peak_bytes = 0
    cumulative_unbounded_bytes = 0

    with tempfile.TemporaryDirectory(prefix="dcc-cua-sash-bench-") as tmp_dir:
        tmp_path = Path(tmp_dir)
        for step in range(1, steps + 1):
            out_png = tmp_path / f"step_{step:03d}.png"
            cmd = [
                cua_bin,
                "snapshot",
                "--pid",
                str(pid),
                "--window-id",
                str(window_id),
                "--output",
                str(out_png),
            ]
            if pixels_only:
                cmd.append("--pixels-only")

            t0 = perf_counter()
            proc = subprocess.run(cmd, capture_output=True, text=True, check=False)
            elapsed_ms = (perf_counter() - t0) * 1000.0
            if proc.returncode != 0:
                raise RuntimeError(
                    f"dcc-cua snapshot failed on step {step} (rc={proc.returncode}): "
                    f"{proc.stdout.strip() or proc.stderr.strip()}"
                )

            payload = json.loads(proc.stdout)
            obs_id = payload.get("observation_id") or f"obs-{step}"
            img_bytes = out_png.stat().st_size if out_png.is_file() else 0

            capture_latencies_ms.append(elapsed_ms)
            frame_sizes_bytes.append(img_bytes)

            unbounded_peak_frames += 1
            unbounded_peak_bytes += img_bytes
            cumulative_unbounded_bytes += unbounded_peak_bytes

            sash.record_recent(
                RecentObservation(
                    step=step,
                    action="observe",
                    observation_id=obs_id,
                    image_path=str(out_png),
                    image_bytes=img_bytes,
                    verified=True,
                )
            )
            if step % milestone_every == 0:
                batch_num = step // milestone_every
                sash.commit_milestone(
                    f"milestone-{batch_num}",
                    batch_id=f"batch-{batch_num}",
                    observation_id=obs_id,
                    summary=f"Verified stage {batch_num} at step {step}",
                    verified_facts={"step": step, "pixels_only": pixels_only},
                    anchor_image_path=str(out_png),
                    anchor_image_bytes=img_bytes,
                )

    sash_metrics = sash.metrics()
    avg_frame_bytes = int(statistics.mean(frame_sizes_bytes)) if frame_sizes_bytes else 0
    return {
        "target": {"pid": pid, "window_id": window_id, "pixels_only": pixels_only},
        "steps": steps,
        "milestone_every": milestone_every,
        "capture_latency_ms": {
            "p50": _percentile(capture_latencies_ms, 50),
            "p95": _percentile(capture_latencies_ms, 95),
            "max": round(max(capture_latencies_ms), 2) if capture_latencies_ms else 0.0,
            "total": round(sum(capture_latencies_ms), 2),
        },
        "frame_size_bytes": {
            "avg": avg_frame_bytes,
            "total": sum(frame_sizes_bytes),
            "avg_mb": round(avg_frame_bytes / (1024 * 1024), 3),
            "total_mb": round(sum(frame_sizes_bytes) / (1024 * 1024), 3),
        },
        "baseline_unbounded": {
            "final_active_frames": unbounded_peak_frames,
            "final_active_image_mb": round(unbounded_peak_bytes / (1024 * 1024), 3),
            "peak_active_frames": unbounded_peak_frames,
            "peak_active_image_mb": round(unbounded_peak_bytes / (1024 * 1024), 3),
        },
        "sash_pr1": {
            "final_active_frames": sash_metrics["active_frame_count"],
            "final_active_image_mb": round(sash_metrics["active_image_bytes"] / (1024 * 1024), 3),
            "peak_active_frames": sash_metrics["peak_active_frames"],
            "peak_active_image_mb": round(sash_metrics["peak_active_image_bytes"] / (1024 * 1024), 3),
            "sawtooth_resets": sash_metrics["sawtooth_resets"],
            "image_byte_reduction_ratio": sash_metrics["image_byte_reduction_ratio"],
        },
    }


def main() -> int:
    parser = argparse.ArgumentParser(description="Benchmark real-window DCC-CUA Baseline vs SASH PR-1")
    parser.add_argument("--cua-bin", required=True, help="Path to dcc-cua executable")
    parser.add_argument("--pid", type=int, required=True, help="Target process ID")
    parser.add_argument("--window-id", type=int, required=True, help="Target window handle (HWND)")
    parser.add_argument("--steps", type=int, default=12, help="Number of capture steps (default: 12)")
    parser.add_argument("--milestone-every", type=int, default=4, help="Commit milestone every N steps (default: 4)")
    parser.add_argument("--pixels-only", action="store_true", help="Use --pixels-only exact-window capture")
    parser.add_argument("--max-episodic", type=int, default=15)
    parser.add_argument("--max-recent", type=int, default=8)
    args = parser.parse_args()

    result = run_benchmark(
        cua_bin=args.cua_bin,
        pid=args.pid,
        window_id=args.window_id,
        steps=args.steps,
        milestone_every=args.milestone_every,
        pixels_only=args.pixels_only,
        max_episodic=args.max_episodic,
        max_recent=args.max_recent,
    )
    print(json.dumps(result, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
