"""Align exact-window ETW updates, WGC callback hints and QPC sample clocks."""

from __future__ import annotations

import argparse
import csv
import itertools
import json
import math
import re
import statistics
from pathlib import Path

from measure_wgc_input import sidecar


def distribution(values):
    data = sorted(x for x in values if x is not None)
    if not data:
        return {"n": 0}
    return {
        "n": len(data),
        "p50": round(statistics.median(data), 4),
        "p95": round(data[math.ceil(len(data) * 0.95) - 1], 4),
        "max": round(data[-1], 4),
    }


def stage_times(previous, current, source_time, wait_start):
    """Keep overlapping processing costs separate from the compositor clock."""
    def cost(frame, key):
        value = (frame.get("pipeline") or {}).get(key)
        return None if value is None else value / 1000

    # A negative value means the source was already timestamped before
    # this wait began. Do not attribute a buffered frame to the next wake.
    return {
        "wait_start_to_source_ms": (source_time - wait_start) / 10000,
        "previous_publication_validation_ms": cost(previous, "publication_validation_us"),
        "previous_source_validation_ms": cost(previous, "source_validation_us"),
        "source_validation_ms": cost(current, "source_validation_us"),
        "publication_validation_ms": cost(current, "publication_validation_us"),
    }


def read_table(path):
    with path.open(encoding="utf-8", newline="") as handle:
        return list(csv.DictReader(handle))


def clock_info(log):
    rate = re.search(r"frequency=(\d+)", log)
    started = re.search(r"ready (\d+)", log)
    ended = re.search(
        r"end (\d+) rows=(\d+) lost=0 buffers_lost=0 dropped=0 stop=0 consume=0", log
    )
    if not (
        rate
        and started
        and ended
        and int(rate[1]) > 0
        and int(ended[1]) > int(started[1])
    ):
        raise ValueError("incomplete trace or reported event loss")
    return int(rate[1]), int(started[1]), int(ended[1])


def notify_latency(delivery):
    # Only use the callback that actually woke the producer. The most recent
    # callback may be coalesced, and a timeout probe may have no notification.
    t = delivery.get("notification_100ns")
    wake = delivery.get("owner_wake_100ns")
    started = delivery.get("wait_start_100ns")
    if None in (started, t, wake) or not started <= t <= wake:
        return None
    return (wake - t) / 10000


def correlate(manifest_path, trace_path, origin_ms=None):
    manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    prov = manifest["capture_provenance"]
    frames = sidecar(manifest_path.parent, prov)
    gestures = sidecar(manifest_path.parent, prov["input_timeline"])
    if (
        not manifest["finalized"]
        or len(manifest["segments"]) != 1
        or not frames
        or len(frames) != manifest["frames"]
        or prov["input_timeline"]["truncated"]
    ):
        raise ValueError("one complete native segment with input timestamps required")
    p = frames[0]["capture_provenance"]
    pid, hwnd = p["process_id"], p["window_handle"]
    tid = p["native_instance"]["window_thread_id"]
    if any(
        x["kind"] != "frame"
        or x["capture_time_semantics"] != "wgc_compositor_clock"
        or any(
            x["capture_provenance"][k] != p[k]
            for k in ("process_id", "window_handle", "native_instance", "stream_id")
        )
        for x in frames
    ):
        raise ValueError("non-WGC source or target changed")
    raw = [x["capture_provenance"]["wgc_timing"] for x in frames]
    times = [x["captured_at_ms"] for x in frames]
    source = [x["compositor_time_100ns"] for x in raw]
    if source != sorted(source) or times != sorted(times):
        raise ValueError("source time went backwards")
    offset = statistics.median(t / 10000 - stamp for t, stamp in zip(source, times))
    origin_ms = times[0] if origin_ms is None else origin_ms
    clock = (origin_ms + offset) * 10000
    log = trace_path.with_suffix(".log").read_text()
    rate, first, last = clock_info(log)

    def convert(ticks):
        return int(ticks) * 10000000 // rate

    if source[0] < convert(first) or source[-1] > convert(last):
        raise ValueError("ETW session does not cover this recording")
    events = read_table(trace_path)
    if any(int(x["pid"]) != pid or int(x["hwnd"]) not in (0, hwnd) for x in events):
        raise ValueError("mixed PID or HWND")
    updates = sorted(
        (convert(row["qpc_ticks"]), int(row["width"]), int(row["height"]))
        for row in events
        if row["provider"] == "Win32k"
        and row["event_id"] == "41"
        and int(row["hwnd"]) == hwnd
        and int(row["tid"]) == tid
    )
    if not updates:
        raise ValueError(
            "no matching AppRenderingUpdate; do not substitute process-wide events"
        )
    cpu = [
        (
            convert(row["qpc_ticks"]),
            int(row["thread_cycles"]),
            int(row["process_user"]) + int(row["process_kernel"]),
        )
        for row in read_table(Path(str(trace_path) + ".cpu.csv"))
    ]
    holds = []
    intervals = []
    for event in gestures:
        if event["kind"] != "drag":
            continue
        samples = [s["unix_ms"] for s in event["samples"]]
        a, b = samples[0], samples[-1]
        indices = [i for i, t in enumerate(times) if a <= t <= b]
        if not indices:
            raise ValueError("a gesture has no samples")
        app = [v for v in updates if a <= v[0] / 10000 - offset <= b]
        broad = [t for t, w, h in app if min(w, h) >= 96]
        holds.append(
            {
                "start_ms": a - origin_ms,
                "end_ms": b - origin_ms,
                "frames": len(indices),
                "updates": len(app),
                "broad_updates": len(broad),
                "broad_interval_ms": distribution(
                    (y - x) / 10000 for x, y in itertools.pairwise(broad)
                ),
                "updates_at_ms": [round((v - clock) / 10000, 2) for v, w, h in app],
                "broad_at_ms": [round((v - clock) / 10000, 2) for v in broad],
            }
        )
        for i in indices[1:]:
            wgc = raw[i]
            delivery = wgc["pool_stats"]["delivery"]
            start = delivery["wait_start_100ns"]
            wake = delivery["owner_wake_100ns"]
            popped = delivery["dequeue_100ns"]
            receipt = delivery["notification_100ns"]
            if None in (start, wake, popped) or not start <= wake <= popped:
                raise ValueError("invalid owner clock")
            delay = notify_latency(delivery)
            end = receipt if delay is not None else wake
            active = [v for v in updates if start <= v[0] <= end]
            # Use bracketing samples, but never extrapolate thread activity.
            local = [z for z in cpu if start <= z[0] <= end]
            cycles = (local[-1][1] - local[0][1]) if len(local) > 1 else None
            prev = raw[i - 1]["published_qpc_100ns"]
            phase = wgc["source_timing"]
            intervals.append(
                {
                    "stroke": len(holds),
                    "sequence": frames[i]["source_sequence"],
                    "gap_ms": times[i] - times[i - 1],
                    "clock_gap_ms": round((source[i] - source[i - 1]) / 10000, 4),
                    "at_ms": times[i] - origin_ms,
                    "wait_ms": phase["frame_wait_us"] / 1000,
                    **stage_times(raw[i - 1], wgc, source[i], start),
                    "previous_age_ms": round((prev - source[i - 1]) / 10000, 4),
                    "before_wait_ms": round((start - prev) / 10000, 4),
                    "notify_to_owner_ms": delay,
                    "owner_to_dequeue_ms": (popped - wake) / 10000,
                    "dequeue_to_publish_ms": (wgc["published_qpc_100ns"] - popped)
                    / 10000,
                    "wait_start_ms": round((start - clock) / 10000, 3),
                    "notify_ms": round((end - clock) / 10000, 3)
                    if delay is not None
                    else None,
                    "handled_ms": round((wake - clock) / 10000, 3),
                    "dequeued_ms": round((popped - clock) / 10000, 3),
                    "updates_while_waiting": len(active),
                    "broad_while_waiting": sum(min(w, h) >= 96 for _, w, h in active),
                    "updates_in_wait": [
                        {
                            "after_ms": round((t - start) / 10000, 2),
                            "width": w,
                            "height": h,
                        }
                        for t, w, h in active
                    ],
                    "thread_cycles": cycles,
                    "thread_sample_span_ms": round(
                        (local[-1][0] - local[0][0]) / 10000, 2
                    )
                    if cycles is not None
                    else None,
                    "input_inside": sum(times[i - 1] < v <= times[i] for v in samples),
                    "gpu_ms": phase["gpu_copy_map_us"] / 1000,
                    "readback_ms": phase["readback_us"] / 1000,
                    "before_qpc": source[i - 1],
                    "source_qpc": source[i],
                    "delivery": delivery,
                }
            )
    slow = [x for x in intervals if x["gap_ms"] >= 100]

    def describe(items):
        return dict(
            n=len(items),
            any_update=sum(q["updates_while_waiting"] > 0 for q in items),
            broad_update=sum(q["broad_while_waiting"] > 0 for q in items),
            input_continued=sum(q["input_inside"] > 0 for q in items),
            unrounded_count=sum(q["clock_gap_ms"] >= 100 for q in items),
            **{
                key: distribution(q[key] for q in items)
                for key in (
                    "wait_ms",
                    "notify_to_owner_ms",
                    "owner_to_dequeue_ms",
                    "gpu_ms",
                    "previous_age_ms",
                    "before_wait_ms",
                    "dequeue_to_publish_ms",
                    "wait_start_to_source_ms",
                    "previous_source_validation_ms",
                    "previous_publication_validation_ms",
                    "source_validation_ms",
                    "publication_validation_ms",
                )
            },
        )

    return {
        "pid": pid,
        "hwnd": hwnd,
        "tid": tid,
        "rate": rate,
        "trace_log": log.splitlines(),
        "app_updates": len(updates),
        "holds": holds,
        "all": describe(intervals),
        "slow": describe(slow),
        "slow_intervals": slow,
        "intervals": intervals,
    }


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("manifest", type=Path)
    parser.add_argument("trace", type=Path)
    parser.add_argument("--origin-ms", type=int)
    args = parser.parse_args()
    print(json.dumps(correlate(args.manifest, args.trace, args.origin_ms), indent=2))
