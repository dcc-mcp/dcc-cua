"""Measure admitted WGC samples during confirmed native gestures (single take)."""
import argparse
import hashlib
import json
import math
from bisect import bisect_left, bisect_right
from pathlib import Path


def sidecar(directory, meta):
    data = (directory / Path(meta["path"]).name).read_bytes()
    if not meta["finalized"] or hashlib.sha256(data).hexdigest() != meta["sha256"]:
        raise ValueError("unfinalized sidecar or SHA-256 mismatch")
    return list(map(json.loads, data.splitlines()))


def percentile(values, q):
    return sorted(values)[math.ceil(len(values) * q) - 1] if values else None


def capture_intervals(samples, edges):
    """Report quantization and partial boundary intervals separately."""
    timing = [f["capture_provenance"]["wgc_timing"] for f in samples]
    ticks = [t["compositor_time_100ns"] for t in timing]
    internal = [y - x for x, y in zip(edges[1:-1], edges[2:-1])]
    gaps = [y - x for x, y in zip(edges, edges[1:])]
    if any(y < x for x, y in zip(ticks, ticks[1:])):
        raise ValueError("non-monotone compositor timestamp")
    pool = [t["pool_stats"] for t in timing if t.get("pool_stats") is not None]
    gpu_wait = [(t.get("source_timing") or {}).get("gpu_event_wait_us") for t in timing]
    measured = [v for v in gpu_wait if v is not None]
    slow = sum(v >= 100 for v in internal)
    return dict(
        gaps_at_least_100ms=sum(v >= 100 for v in gaps),
        internal_gaps_at_least_100ms=slow,
        boundary_gaps_at_least_100ms=sum(v >= 100 for v in gaps) - slow,
        compositor_gaps_at_least_100ms=sum(
            y - x >= 1_000_000 for x, y in zip(ticks, ticks[1:])
        ),
        gpu_event_wait_samples=sum(v > 0 for v in measured) if measured else None,
        pool=dict(
            samples=len(pool),
            timeout_probes=sum(t["timeout_probes"] for t in pool),
            recovered=sum(t["recovered_on_timeout"] for t in pool),
            superseded=sum(max(0, t["dequeued"] - 1) for t in pool),
        ) if pool else None,
    )


def measure(path):
    manifest = json.loads(path.read_text(encoding="utf-8"))
    provenance = manifest["capture_provenance"]
    frames = sidecar(path.parent, provenance)
    events = sidecar(path.parent, provenance["input_timeline"])
    if (not manifest["finalized"] or len(manifest["segments"]) != 1
            or provenance["input_timeline"]["truncated"]
            or not frames or len(frames) != manifest["frames"]
            or any(f["kind"] != "frame" or f["capture_time_semantics"] != "wgc_compositor_clock"
                   for f in frames)):
        raise ValueError("expected one complete WGC segment without pauses")
    times = [f["captured_at_ms"] for f in frames]
    if times != sorted(times):
        raise ValueError("non-monotone source clock")
    actions = []
    for event in events:
        stamps = [s["unix_ms"] for s in event["samples"]]
        a, b = stamps[0], stamps[-1]
        lo, hi = bisect_left(times, a), bisect_right(times, b)
        # First admitted compositor sample at/after dispatch. This is sampling
        # latency only. A visible application response needs pixel evidence.
        waits = [times[i] - t for t in stamps if (i := bisect_left(times, t)) < len(times)]
        edges = [a, *times[lo:hi], b]
        # A gap in the final file can reflect a slow source, a scheduling
        # delay, a sequence gap or a combination. Keep these observations
        # separate. Only compare consecutive samples inside a confirmed hold.
        worst = max(range(lo + 1, hi), key=lambda i: times[i] - times[i - 1], default=None)
        detail = None
        if worst is not None:
            after = frames[worst]
            previous = frames[worst - 1]
            sample = after["capture_provenance"]["wgc_timing"]
            detail = dict(
                gap_ms=times[worst] - times[worst - 1],
                at_ms=times[worst] - times[0],
                source_sequence_delta=after["source_sequence"] - previous["source_sequence"],
                pipeline=sample["pipeline"],
                source_timing=sample.get("source_timing"),
            )
        actions.append(dict(
            gap_p95_ms=percentile([y-x for x,y in zip(edges,edges[1:])], .95),
            worst_internal_interval=detail,
            intervals=capture_intervals(frames[lo:hi], edges),
            kind=event["kind"], button=event.get("button"), lines=event.get("lines"),
            batches=len(stamps), start_ms=a-times[0], end_ms=b-times[0], frames=hi-lo,
            fps=round(1000*(hi-lo)/(b-a), 2) if b-a >= 500 else None,
            max_gap_ms=max(y-x for x, y in zip(edges, edges[1:])),
            first_frame_ms=times[lo]-a if lo < len(times) else None,
            next_frame_p50_ms=percentile(waits, .50), next_frame_p95_ms=percentile(waits, .95),
            no_following_frame=len(stamps)-len(waits),
        ))
    timing = [f["capture_provenance"]["wgc_timing"] for f in frames]
    return dict(
        frames=len(frames), duration_ms=manifest["duration_ms"],
        delivery=provenance.get("frame_delivery"),
        fps=round(1000*len(frames)/manifest["duration_ms"], 2),
        clock_max_error_ms=max(abs(f["captured_at_ms"]-times[0]-f["media_start_ms"]) for f in frames),
        admission_p95_us=percentile([t["pipeline"]["recording_admission_us"] for t in timing], .95),
        publication_p95_ms=percentile([t["published_at_unix_ms"]-ts for t, ts in zip(timing, times)], .95),
        actions=actions,
    )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("manifest", type=Path)
    print(json.dumps(measure(parser.parse_args().manifest), indent=2))
