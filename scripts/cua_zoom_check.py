"""Estimate the native-pixel zoom limit of local StageCut clips and split views.

This read-only sampling check uses the peak camera and overlapping lens magnification
for each scene. It deliberately bounds their product conservatively. It cannot
measure lens focus, antialiasing or codec quality.
"""

from __future__ import annotations

import argparse
import json
import math
from pathlib import Path

from cua_stagecut import check


def native_zoom(source, canvas, fit):
    w, h = source
    cw, ch = canvas
    check(all(type(x) is int and x > 0 for x in (w, h, cw, ch)), "Invalid geometry")
    if fit == "cover":
        return min(w / cw, h / ch)
    check(fit in ("contain", "blur_fill"), "Unknown fit mode")
    scale = min(cw / w, ch / h)
    rw = max(1, min(cw, math.floor(w * scale + 0.5)))
    rh = max(1, min(ch, math.floor(h * scale + 0.5)))
    return min(w / rw, h / rh)


def _camera_peak(shot):
    track = shot.get("camera", [])
    check(
        not any(k.get("tilt_x") or k.get("tilt_y") for k in track),
        "Perspective requires a separate review",
    )
    values = [1.0, *[v.get("zoom", 1.0) for v in track]]
    motion = shot.get("ken_burns")
    if motion:
        if motion["kind"] == "custom":
            values.extend([motion["start_zoom"], motion["end_zoom"]])
        else:
            check(
                motion["kind"] in ("zoom_in", "zoom_out", "pan_left", "pan_right"),
                "Unknown Ken Burns mode",
            )
            values.append(1.14)
    check(all(math.isfinite(v) and v > 0 for v in values), "Invalid camera zoom")
    return max(values)


def _window(item, size):
    w, h = size
    box = item.get("crop") or {"x": 0, "y": 0, "width": w, "height": h}
    x, y, a, b = (box[k] for k in ("x", "y", "width", "height"))
    check(x >= 0 and y >= 0 and x + a <= w and y + b <= h, "Crop outside source")
    return a, b


def _duration(item):
    if "duration_ms" in item:
        return item["duration_ms"]
    check(not item.get("speed_ramp"), "Use a flattened timeline for speed ramps")
    speed = item.get("speed", 1)
    check(speed > 0 and math.isfinite(speed), "Invalid clip speed")
    return (item["end_ms"] - item.get("start_ms", 0)) / speed


def assess(project, dimensions):
    render = project["render"]
    edit = project["edit"]
    canvas = (render["width"], render["height"])
    check(
        not edit.get("backdrop") and not edit.get("insets"),
        "Check framed or inset videos separately",
    )
    scenes = edit.get("scenes")
    if not scenes:
        check(
            render.get("fit", False) and "recording" in project,
            "Expected an explicit fitted recording",
        )
        scenes = [
            {
                "kind": "clip",
                "source": "recording",
                "fit_mode": "contain",
                "camera": edit.get("camera", []),
                "crop": edit.get("crop"),
                "duration_ms": sum(_duration(c) for c in edit["clips"]),
            }
        ]
    reports = []
    start = 0.0
    for i, scene in enumerate(scenes, 1):
        end = start + _duration(scene)
        check(end > start, "Invalid scene duration")
        lens = max(
            [
                1.0,
                *[
                    m["zoom"]
                    for m in edit.get("magnifiers", [])
                    if m["start_ms"] < end and m["end_ms"] > start
                ],
            ]
        )
        check(math.isfinite(lens), "Invalid lens zoom")
        if scene["kind"] == "clip":
            sources = [("clip", scene, canvas)]
        elif scene["kind"] == "compare":
            mode = scene.get("mode", "wipe_slider")
            check(mode in ("side_by_side", "wipe_slider"), "Unsupported comparison")
            pane = (canvas[0] // 2, canvas[1]) if mode == "side_by_side" else canvas
            sources = [(side, scene[side], pane) for side in ("before", "after")]
        else:
            raise ValueError(f"Unsupported scene {i} ({scene['kind']})")
        for side, shot, target in sources:
            check(
                "source" in shot and not shot.get("backdrop"),
                "Only source clips are supported",
            )
            key = shot["source"]
            extent = _window(shot, dimensions[key])
            camera = _camera_peak(shot)
            limit = native_zoom(extent, target, shot.get("fit_mode", "contain"))
            factor = camera * lens / limit
            reports.append(
                {
                    "scene": i,
                    "side": side,
                    "source": key,
                    "start_ms": round(start, 3),
                    "crop": extent,
                    "pane": target,
                    "camera": camera,
                    "lens": lens,
                    "native_zoom_limit": round(limit, 5),
                    "camera_limit_with_lens": round(limit / lens, 5),
                    "upscale": round(factor, 5),
                    "within_budget": factor <= 1 + 1e-8,
                }
            )
        start = end
    return reports


def inspect(project_path):
    import av

    project = json.loads(project_path.read_text(encoding="utf-8-sig"))
    sources = project["edit"].get("sources") or {"recording": project["recording"]}
    sizes = {}
    for name, item in sources.items():
        # Inspect local media only. PyAV is not given the source string as a URL.
        path = (project_path.parent / item["path"]).resolve(strict=True)
        check(
            path.is_file() and path.suffix.lower() in (".mp4", ".mov", ".mkv", ".webm"),
            "Local video required",
        )
        with (
            path.open("rb") as f,
            av.open(f, options={"protocol_whitelist": "file,pipe"}) as movie,
        ):
            ctx = movie.streams.video[0].codec_context
            sizes[name] = (ctx.width, ctx.height)
    return assess(project, sizes)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("project", type=Path)
    p.add_argument(
        "--strict",
        action="store_true",
        help="Exit with code 2 for any required upscaling",
    )
    p.add_argument("--out", type=Path, help="New JSON report path")
    args = p.parse_args()
    rows = inspect(args.project)
    issues = [r for r in rows if not r["within_budget"]]
    report = {
        "layers": len(rows),
        "upscaled": len(issues),
        "peak_ratio": max(r["upscale"] for r in rows),
        "views": rows,
    }
    if args.out:
        with args.out.open("x", encoding="utf8") as f:
            json.dump(report, f, indent=2, ensure_ascii=False)
    print(
        json.dumps(
            {k: v for k, v in report.items() if k != "views"} if args.out else report
        )
    )
    return 2 if args.strict and issues else 0


if __name__ == "__main__":
    raise SystemExit(main())
