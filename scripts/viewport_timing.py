"""Summarize host paint paths and compositor scheduling for a verified window.
No claim of frame ownership is inferred from a DWM session-wide clock tick.
"""

import argparse
import bisect
import itertools
import json
import statistics
from collections import Counter
from pathlib import Path

from correlate_window_present import correlate, distribution, read_table
from measure_wgc_input import sidecar


def following(t, series, limit):
    i = bisect.bisect_left(series, t)
    return (series[i] - t) / 10000 if i < len(series) and series[i] <= limit else None


def region_match(x, y, width, height, rect):
    left, top, right, bottom = rect
    if width <= 0 or height <= 0:
        return False
    return min(x + width, right) > max(x, left) and min(y + height, bottom) > max(
        y, top
    )


def viewport_cadence(holds, intervals, events, by_sequence, gestures, fps, scale):
    """Separate source clocks, region notifications and encoded delivery."""
    if fps <= 0 or scale <= 0:
        raise ValueError("positive cadence and bitmap scale required")
    if len(holds) != len(gestures):
        raise ValueError("stroke count mismatch")
    period = 1000 / fps
    in_view = [item for item in events if item["intersects"]]
    times = sorted(item["tick"] for item in in_view)
    slow = [g for g in intervals if g["clock_gap_ms"] >= 1.5 * period]
    counts = Counter()
    for gap in slow:
        # Use half-open intervals to count each region submission just once.
        count = bisect.bisect_right(times, gap["source_qpc"]) - bisect.bisect_right(
            times, gap["before_qpc"]
        )
        counts[min(count, 2)] += 1
    strokes = []
    for number, (hold, gesture) in enumerate(zip(holds, gestures), 1):
        positions = [s["position"] for s in gesture["samples"]]
        # This is a coordinate hypothesis, never an inferred host frame count.
        # Preserve re-visits to a cell and collapse only consecutive duplicates.
        cells = [(x // scale, y // scale) for x, y in positions]
        duration = hold["end_ms"] - hold["start_ms"]
        paints = sum(e["stroke"] == number for e in in_view)
        strokes.append({
            "stroke": number,
            "duration_ms": duration,
            "physical_runs": sum(1 for _ in itertools.groupby(positions)),
            "projected_cell_runs": sum(1 for _ in itertools.groupby(cells)),
            "region_updates": paints,
            "source_samples": hold["frames"],
        })
    duration = sum(s["duration_ms"] for s in strokes)
    return {
        "target_fps": fps,
        "bitmap_scale_assumption": scale,
        "strokes": strokes,
        "viewport_updates_per_second": round(1000 * len(times) / duration, 3) if duration else None,
        "threshold_ms": round(1.5 * period, 4),
        "long_intervals": len(slow),
        "no_update": counts[0],
        "one_update": counts[1],
        "multiple_updates": counts[2],
        "wait_at_least_half_period": sum(g["wait_ms"] >= period / 2 for g in slow),
        "wait_started_after_source": sum(g["wait_start_to_source_ms"] < 0 for g in slow),
        "drained_multiple": sum(by_sequence[g["sequence"]]["dequeued"] > 1 for g in slow),
        "clock_gap_ms": distribution(g["clock_gap_ms"] for g in intervals),
    }


def analyze(manifest, trace, roi, origin, fps=30, bitmap_scale=1):
    result = correlate(manifest, trace, origin)
    prov = json.loads(manifest.read_text(encoding="utf-8"))["capture_provenance"]
    frames = sidecar(manifest.parent, prov)
    timing = [f["capture_provenance"]["wgc_timing"] for f in frames]
    qpc = [x["compositor_time_100ns"] for x in timing]
    period = result["rate"]
    zero = statistics.median(
        t - (f["captured_at_ms"] - origin) * 10000 for t, f in zip(qpc, frames)
    )
    rows = read_table(trace)
    clock = []
    exact = []
    app = []
    for e in rows:
        ticks = int(e["qpc_ticks"]) * 10000000 // period
        code = int(e["event_id"])
        emitter = int(e.get("emitter_pid", e["pid"]))
        if e["provider"] == "DwmClock" and code == 59 and emitter != result["pid"]:
            clock.append(ticks)
        elif (
            e["provider"] == "DwmWin32k"
            and int(e["hwnd"]) == result["hwnd"]
            and code == 122
        ):
            exact.append(ticks)
        elif (
            e["provider"] == "Win32k"
            and code == 41
            and int(e["hwnd"]) == result["hwnd"]
            and emitter == result["pid"]
            and int(e["tid"]) == result["tid"]
        ):
            x, y, w, h = (int(e.get(k, 0)) for k in ("left", "top", "width", "height"))
            app.append(
                (
                    ticks,
                    x,
                    y,
                    w,
                    h,
                    int(e.get("host_path", 0)),
                    int(e.get("host_depth", 0)),
                )
            )
    clock.sort()
    exact.sort()
    app.sort()
    windows = []
    for n, hold in enumerate(result["holds"], 1):
        a, b = (zero + hold[v] * 10000 for v in ("start_ms", "end_ms"))
        for t, x, y, w, h, path, depth in app:
            if a <= t <= b:
                crossed = region_match(x, y, w, h, roi)
                windows.append(
                    {
                        "tick": t,
                        "elapsed_ms": round((t - zero) / 10000, 3),
                        "stroke": n,
                        "left": x,
                        "top": y,
                        "width": w,
                        "height": h,
                        "path": path,
                        "depth": depth,
                        "intersects": crossed,
                        "broad": crossed and min(w, h) >= 96,
                        "next_dwm_clock_ms": following(t, clock, b),
                        "next_hwnd_accum_ms": following(t, exact, b),
                        "next_sample_ms": following(t, qpc, b),
                    }
                )
    detected = [x for x in windows if x["broad"]]
    paths = Counter((x["path"], x["depth"]) for x in windows if x["path"])
    bounds = Counter((x["path"], x["depth"]) for x in detected if x["path"])
    gaps = [
        (v["tick"] - u["tick"]) / 10000
        for u, v in itertools.pairwise(detected)
        if u["stroke"] == v["stroke"]
    ]
    for item in result["slow_intervals"]:
        start = item["delivery"]["wait_start_100ns"]
        end = (
            item["delivery"]["notification_100ns"]
            if item["notify_to_owner_ms"] is not None
            else item["delivery"]["owner_wake_100ns"]
        )
        item["session_render_ticks"] = bisect.bisect_right(
            clock, end
        ) - bisect.bisect_left(clock, start)
        item["hwnd_accum_ticks"] = bisect.bisect_right(exact, end) - bisect.bisect_left(
            exact, start
        )
        item["host_paints"] = [x for x in windows if start <= x["tick"] <= end]
    gestures = sidecar(manifest.parent, prov["input_timeline"])
    result["cadence"] = viewport_cadence(
        result["holds"], result["intervals"], windows,
        {f["source_sequence"]: t["pool_stats"] for f, t in zip(frames, timing)},
        [e for e in gestures if e["kind"] == "drag"], fps, bitmap_scale,
    )
    result["viewport"] = {
        "roi": roi,
        "clock_ticks": len(clock),
        "window_accum": len(exact),
        "window_updates": len(windows),
        "in_view": sum(v["intersects"] for v in windows),
        "broad": len(detected),
        "stack_coverage": sum(bool(v["path"]) for v in windows),
        "host_paths": [
            {"id": x[0], "depth": x[1], "events": v, "broad": bounds[x]}
            for x, v in paths.most_common()
        ],
        "broad_spacing_ms": distribution(gaps),
        "until_session_render": distribution(x["next_dwm_clock_ms"] for x in detected),
        "until_hwnd_accum": distribution(x["next_hwnd_accum_ms"] for x in detected),
        "until_next_sample": distribution(x["next_sample_ms"] for x in detected),
        "events": windows,
    }
    return result


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("manifest", type=Path)
    p.add_argument("trace", type=Path)
    p.add_argument(
        "--roi",
        nargs=4,
        type=int,
        required=True,
        metavar=("LEFT", "TOP", "RIGHT", "BOTTOM"),
    )
    p.add_argument("--origin-ms", type=int, required=True)
    p.add_argument("--fps", type=int, default=30)
    p.add_argument("--bitmap-scale", type=int, default=1)
    a = p.parse_args()
    if a.fps <= 0 or a.bitmap_scale <= 0:
        p.error("expected a positive frame rate and bitmap scale")
    if a.roi[0] >= a.roi[2] or a.roi[1] >= a.roi[3]:
        p.error("empty viewport")
    print(json.dumps(analyze(a.manifest, a.trace, a.roi, a.origin_ms, a.fps, a.bitmap_scale), indent=2))


if __name__ == "__main__":
    main()
