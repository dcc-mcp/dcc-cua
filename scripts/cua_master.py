"""Offline conversion of one verified DCC-CUA window master to a lossless RGB edit file.

The native BGRA archive is authoritative, including its alpha bytes. The H.264
RGB MP4 carries the exact visible RGB samples, native geometry and source PTS.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import tempfile
from fractions import Fraction
from pathlib import Path

from cua_stagecut import Recording, check, sha256, validate_recording

CLOCK = Fraction(1, 1000)
ARCHIVE = "showcase.master.bgra.zst"


def archive_info(folder: Path, data: Recording):
    proof = json.loads(
        (folder / "showcase.manifest.json").read_text(encoding="utf-8-sig")
    )["capture_provenance"]
    info = proof.get("master") or {}
    source = folder / ARCHIVE
    first = data.rows[0]
    dims = (first["source_width"], first["source_height"])
    check(
        info.get("schema") == "dcc-cua-window-master-v1"
        and info.get("finalized") is True
        and info.get("timeline") == "media_sample_index"
        and info.get("codec") == "zstd-frames"
        and info.get("pixel_format") == "bgra"
        and info.get("frames") == len(data.rows)
        and proof["sha256"] == data.proof_hash
        and info.get("path") == ARCHIVE,
        "No matching finalized lossless master",
    )
    check(
        (info.get("width"), info.get("height")) == dims
        and min(dims) > 0
        and dims[0] * dims[1] <= 16 * 1024 * 1024,
        "Unexpected source geometry",
    )
    check(
        source.is_file()
        and source.resolve().parent == folder.resolve()
        and source.stat().st_size == info["bytes"]
        and sha256(source) == info["sha256"],
        "Invalid master location, length or digest",
    )
    return info


def _deps():
    try:
        import av
        import numpy as np
        import zstandard as zstd
    except ImportError as exc:
        raise RuntimeError(
            "Install av, numpy and zstandard to export the master"
        ) from exc
    check(
        "libx264rgb" in av.codecs_available,
        "PyAV needs the lossless libx264rgb encoder",
    )
    return av, np, zstd


def _read_exact_into(reader, destination):
    """Fill one reusable frame even when Zstd returns partial rows."""
    remaining = memoryview(destination)
    while remaining:
        size = reader.readinto(remaining)
        check(
            size is not None and 0 < size <= len(remaining), "Incomplete source master"
        )
        remaining = remaining[size:]


def _hash_visible_rgb(digest, frame, np):
    # Hash contiguous bytes directly. A padded array still needs a tight copy.
    digest.update(np.ascontiguousarray(frame.to_ndarray(format="bgr24")))


def _encode(path, raw, data, size):
    av, np, zstd = _deps()
    w, h = size
    source_rgb = hashlib.sha256()
    raw_bgra = hashlib.sha256()
    starts = [row["media_start_ms"] for row in data.rows] + [data.duration_ms]
    z = zstd.ZstdDecompressor(max_window_size=64 * 1024 * 1024)
    with (
        raw.open("rb") as stream,
        z.stream_reader(stream, read_across_frames=True) as reader,
        av.open(str(path), "w", format="mp4") as output,
    ):
        track = output.add_stream("libx264rgb", rate=30)
        ctx = track.codec_context
        ctx.width, ctx.height = w, h
        ctx.pix_fmt = "bgr0"
        ctx.options = {
            "preset": "ultrafast",
            "crf": "0",
            "tune": "zerolatency",
            "bf": "0",
            "g": "30",
            "threads": "4",
        }
        track.time_base = ctx.time_base = CLOCK
        pixels = bytearray(w * h * 4)
        bgra = np.frombuffer(pixels, dtype=np.uint8).reshape(h, w, 4)
        for i, row in enumerate(data.rows):
            _read_exact_into(reader, pixels)
            raw_bgra.update(pixels)
            image = av.VideoFrame.from_ndarray(bgra, format="bgra")
            _hash_visible_rgb(source_rgb, image, np)
            image.pts = row["media_start_ms"]
            image.time_base = CLOCK
            packets = track.encode(image)
            check(
                len(packets) == 1 and packets[0].pts == image.pts,
                "Encoder changed the frame order",
            )
            packet = packets[0]
            packet.duration = starts[i + 1] - starts[i]
            output.mux(packet)
        check(not reader.read(1), "Unexpected pixels after the last frame")
        check(not track.encode(), "Delayed frames in lossless encoder")
    return source_rgb.hexdigest(), raw_bgra.hexdigest()


def _verify(path, data, size, digest):
    av, np, _ = _deps()
    decoded = hashlib.sha256()
    count = 0
    with av.open(str(path)) as media:
        check(
            len(media.streams) == 1 and len(media.streams.video) == 1,
            "Unexpected master stream",
        )
        stream = media.streams.video[0]
        check(
            abs(stream.duration * stream.time_base * 1000 - data.duration_ms) < 1,
            "Master duration changed",
        )
        for i, frame in enumerate(media.decode(stream)):
            check(
                i < len(data.rows)
                and (frame.width, frame.height) == size
                and frame.pts * frame.time_base * 1000
                == data.rows[i]["media_start_ms"],
                "Frame alignment changed",
            )
            _hash_visible_rgb(decoded, frame, np)
            count += 1
    check(
        count == len(data.rows) and decoded.hexdigest() == digest,
        "Lossless RGB verification failed",
    )


def export_master(folder: Path, data: Recording, target: Path) -> dict:
    check(
        target.suffix.lower() == ".mp4"
        and not target.exists()
        and not target.with_suffix(".json").exists(),
        "Choose new master video and receipt paths",
    )
    info = archive_info(folder, data)
    native = folder / ARCHIVE
    target.parent.mkdir(parents=True, exist_ok=True)
    size = (info["width"], info["height"])
    with tempfile.TemporaryDirectory(dir=target.parent, prefix="master-") as temp:
        path = Path(temp) / "lossless.mp4"
        rgb, bgra = _encode(path, native, data, size)
        _verify(path, data, size, rgb)
        check(sha256(native) == info["sha256"], "Source changed while encoding")
        result = {
            "schema": "dcc-cua-lossless-rgb-v1",
            "frames": len(data.rows),
            "duration_ms": data.duration_ms,
            "width": size[0],
            "height": size[1],
            "rgb_verified": True,
            "bgr24_sha256": rgb,
            "bgra_sha256": bgra,
            "capture_sha256": data.proof_hash,
            "archive_sha256": info["sha256"],
            "video_sha256": sha256(path),
            "file": target.name,
        }
        os.link(path, target)
        with target.with_suffix(".json").open("x", encoding="utf-8") as stream:
            json.dump(result, stream, indent=2)
        return result


def project_from_master(
    folder: Path,
    data: Recording,
    result: dict,
    video: Path,
    stagecut: Path,
    digest: str,
    destination: Path,
) -> None:
    """Verify the original timeline in StageCut, then relink one unedited source."""
    from cua_stagecut import import_project

    check(
        destination.suffix.lower() == ".json" and not destination.exists(),
        "Use a new project path",
    )
    check(
        result["rgb_verified"]
        and result["capture_sha256"] == data.proof_hash
        and result["frames"] == len(data.rows)
        and result["duration_ms"] == data.duration_ms
        and result["video_sha256"] == sha256(video),
        "Invalid lossless video receipt",
    )
    destination.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=destination.parent, prefix="verify-") as temp:
        draft = Path(temp) / "proxy.json"
        import_project(folder, data, stagecut, digest, draft)
        doc = json.loads(draft.read_text(encoding="utf-8"))
        check(
            not doc["recording"].get("events") and not doc["edit"].get("camera"),
            "Cannot relink an existing event track without coordinate remapping",
        )
        try:
            relative = os.path.relpath(video.resolve(), destination.parent.resolve())
        except ValueError:
            relative = str(video.resolve())
        doc["recording"]["path"] = relative
        doc["render"].update(width=1920, height=1080)
        with destination.open("x", encoding="utf-8") as f:
            json.dump(doc, f, ensure_ascii=False, indent=2)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("folder", type=Path)
    p.add_argument("--pid", type=int, required=True)
    p.add_argument("--hwnd", type=int, required=True)
    p.add_argument("--output", type=Path, required=True)
    p.add_argument("--stagecut", type=Path)
    p.add_argument("--sha256", help="Trusted hash of the selected StageCut executable")
    p.add_argument(
        "--project",
        type=Path,
        help="Save a new editable project using the verified lossless RGB file",
    )
    args = p.parse_args()
    supplied = [args.stagecut, args.sha256, args.project]
    if any(supplied) and not all(supplied):
        p.error("Provide --stagecut, --sha256 and --project together")
    data = validate_recording(args.folder, args.pid, args.hwnd)
    result = export_master(args.folder, data, args.output)
    if args.project:
        project_from_master(
            args.folder,
            data,
            result,
            args.output,
            args.stagecut,
            args.sha256,
            args.project,
        )
    print(json.dumps(result))


if __name__ == "__main__":
    main()
