"""Validate a silent DCC-CUA window recording and optionally encode it with StageCut.

This is an offline importer. It has no screen capture, input or network path.
Use --stagecut only with an explicit executable and its trusted SHA-256 digest.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import shutil
import subprocess
import tempfile
from dataclasses import dataclass
from pathlib import Path


def check(ok, message):
    if not ok:
        raise ValueError(message)


def sha256(path):
    with path.open("rb") as f:
        result = hashlib.sha256()
        for chunk in iter(lambda: f.read(1024 * 1024), b""):
            result.update(chunk)
        return result.hexdigest()


@dataclass(frozen=True)
class Recording:
    rows: list
    duration_ms: int
    width: int
    height: int
    proof_hash: str

    @property
    def origin_ms(self):
        return self.rows[0]["captured_at_ms"]


def validate_recording(folder: Path, pid: int, hwnd: int) -> Recording:
    check(pid > 0 and hwnd > 0, "Require a known PID and window handle")
    meta = folder / "showcase.manifest.json"
    trace = folder / "showcase.capture.jsonl"
    for path in (meta, trace):
        check(
            path.is_file() and path.resolve().parent == folder.resolve(),
            "Missing or non-local evidence",
        )
    m = json.loads(meta.read_text(encoding="utf-8-sig"))
    proof = m["capture_provenance"]
    check(
        m["finalized"] is True and m["active"] is False and proof["finalized"] is True,
        "Unfinished recording",
    )
    check("audio" in m and m["audio"] is None, "Expected silent recording")
    check(
        len(m["segments"]) == 1 and m["segments"][0]["finalized"] is True,
        "Expected one continuous segment",
    )
    raw = trace.read_bytes()
    check(
        hashlib.sha256(raw).hexdigest() == proof["sha256"],
        "Frame evidence digest mismatch",
    )
    rows = [json.loads(line) for line in raw.splitlines()]
    check(
        rows and len(rows) == m["frames"] == proof["frames"] == proof["records"],
        "Frame count mismatch",
    )
    w, h, duration = m["width"], m["height"], m["duration_ms"]
    check(
        w > 0 and h > 0 and w % 2 == h % 2 == 0 and duration > 0,
        "Invalid video dimensions or time",
    )
    first = rows[0]
    first_proof = first["capture_provenance"]
    native = first_proof["native_instance"]
    size = (first["source_width"], first["source_height"])
    check(
        native.get("process_creation_time_100ns", 0) > 0 and min(size) > 0,
        "Missing native identity",
    )
    previous_sequence = previous_pts = previous_capture = -1
    for i, row in enumerate(rows):
        check(
            row["kind"] == "frame"
            and row["schema"] == "dcc-cua-recorded-frame-v1"
            and row["segment_index"] == 0
            and row["media_sample_index"] == i,
            "Discontinuous recording",
        )
        p = row["capture_provenance"]
        check(
            p["source"] == "wgc"
            and p["kind"] == "native_exact_window"
            and not p.get("whole_desktop_capture")
            and p["process_id"] == pid
            and p["window_handle"] == hwnd
            and p["native_instance"] == native,
            "Window identity or capture scope changed",
        )
        check(
            (row["source_width"], row["source_height"]) == size
            and tuple(p["source_rect"][2:]) == size
            and (row["encoded_width"], row["encoded_height"]) == (w, h),
            "Geometry changed",
        )
        pts, captured = row["media_start_ms"], row["captured_at_ms"]
        check(
            previous_pts < pts < duration
            and previous_capture < captured
            and previous_sequence < row["source_sequence"]
            and (i or pts == 0)
            and abs(captured - first["captured_at_ms"] - pts) <= 2,
            "Timing or sequence mismatch",
        )
        previous_pts, previous_capture, previous_sequence = (
            pts,
            captured,
            row["source_sequence"],
        )
    check(previous_capture < first["captured_at_ms"] + duration, "No tail duration")
    return Recording(rows, duration, w, h, proof["sha256"])


def capture_manifest(data: Recording) -> dict:
    return {
        "source": "dcc-cua/native_exact_window/wgc",
        "viewport": {"width": data.width, "height": data.height},
        "stopEpochSeconds": (data.origin_ms + data.duration_ms) / 1000,
        "events": [],
        "frames": [
            {"file": f"f{i:06d}.png", "epochSeconds": r["captured_at_ms"] / 1000}
            for i, r in enumerate(data.rows)
        ],
    }


def check_video(path: Path, data: Recording) -> str:
    check(
        path.is_file() and path.resolve().parent == path.parent.resolve(),
        "Missing or redirected video",
    )
    probe = shutil.which("ffprobe")
    check(probe, "Install ffprobe to verify source frame mapping")
    result = subprocess.run(
        [
            probe,
            "-v",
            "error",
            "-show_entries",
            "stream=codec_type,width,height,duration:frame=best_effort_timestamp_time",
            "-of",
            "json",
            str(path.resolve()),
        ],
        capture_output=True,
        check=True,
        timeout=180,
    )
    info = json.loads(result.stdout)
    check(
        not result.stderr and len(info["streams"]) == 1,
        "Decode errors or extra streams",
    )
    stream = info["streams"][0]
    check(
        stream["codec_type"] == "video"
        and (stream["width"], stream["height"]) == (data.width, data.height)
        and abs(float(stream["duration"]) * 1000 - data.duration_ms) <= 2,
        "Video does not match manifest",
    )
    check(len(info["frames"]) == len(data.rows), "Video and frame proof lengths differ")
    for f, row in zip(info["frames"], data.rows):
        check(
            abs(float(f["best_effort_timestamp_time"]) * 1000 - row["media_start_ms"])
            <= 2,
            "Video sample timestamps differ from proof",
        )
    return sha256(path)


def encode(
    folder: Path,
    data: Recording,
    stagecut: Path,
    expected_hash: str,
    target: Path,
    fps: int,
):
    stagecut = stagecut.resolve(strict=True)
    check(
        sha256(stagecut) == expected_hash.lower(), "StageCut executable digest mismatch"
    )
    check(1 <= fps <= 120, "Unsupported delivery fps")
    check(
        target.suffix.lower() == ".mp4"
        and not target.exists()
        and not target.with_suffix(".json").exists(),
        "Use a new MP4 and metadata destination",
    )
    ffmpeg = shutil.which("ffmpeg")
    check(ffmpeg, "Install ffmpeg to decode source frames")
    path = folder / "showcase.mp4"
    digest = check_video(path, data)
    env = dict(
        os.environ,
        STAGECUT_FFMPEG_DIR=str(stagecut.parent),
        STAGECUT_NO_UPDATE_CHECK="1",
    )
    target.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(
        prefix="stagecut-frames-", dir=target.parent
    ) as scratch:
        temp = Path(scratch)
        subprocess.run(
            [
                ffmpeg,
                "-nostdin",
                "-v",
                "error",
                "-xerror",
                "-i",
                str(path.resolve()),
                "-map",
                "0:v:0",
                "-fps_mode",
                "passthrough",
                "-start_number",
                "0",
                "-compression_level",
                "1",
                str(temp / "f%06d.png"),
            ],
            check=True,
            timeout=300,
        )
        files = capture_manifest(data)
        check(
            len(list(temp.glob("f*.png"))) == len(data.rows)
            and all((temp / row["file"]).is_file() for row in files["frames"])
            and digest == sha256(path),
            "Source changed or decoded frame mismatch",
        )
        manifest = temp / "manifest.json"
        manifest.write_text(json.dumps(files), encoding="utf-8")
        subprocess.run(
            [
                str(stagecut),
                "encode-capture",
                str(manifest),
                "-o",
                str(target.resolve()),
                "--fps",
                str(fps),
                "--json",
            ],
            env=env,
            check=True,
            timeout=600,
            stdout=subprocess.PIPE,
        )
    result = json.loads(target.with_suffix(".json").read_text(encoding="utf-8-sig"))
    check(
        result["capture"]["raw_frame_count"] == len(data.rows)
        and abs(result["capture"]["duration_ms"] - data.duration_ms) < 1,
        "StageCut timing mismatch",
    )
    return digest


def import_project(
    folder: Path, data: Recording, stagecut: Path, expected_hash: str, target: Path
) -> str:
    """Import the verified original in place with StageCut import-cua."""
    stagecut = stagecut.resolve(strict=True)
    check(
        sha256(stagecut) == expected_hash.lower(), "StageCut executable digest mismatch"
    )
    check(
        target.suffix.lower() == ".json" and not target.exists(),
        "Use a new JSON project path",
    )
    original = folder / "showcase.mp4"
    check(
        original.is_file() and original.resolve().parent == folder.resolve(),
        "Missing or redirected video",
    )
    digest = sha256(original)
    target.parent.mkdir(parents=True, exist_ok=True)
    env = dict(
        os.environ,
        STAGECUT_FFMPEG_DIR=str(stagecut.parent),
        STAGECUT_NO_UPDATE_CHECK="1",
    )
    with tempfile.TemporaryDirectory(
        prefix="cua-import-", dir=target.parent
    ) as scratch:
        project = Path(scratch) / "scene.json"
        receipt = json.loads(
            subprocess.check_output(
                [
                    str(stagecut),
                    "import-cua",
                    str((folder / "showcase.manifest.json").resolve()),
                    "-o",
                    str(project.resolve()),
                    "--json",
                ],
                env=env,
                timeout=180,
            )
        )
        check(
            receipt.get("mapping_verified") is True
            and receipt["segments"] == 1
            and receipt["frames"] == len(data.rows)
            and receipt["duration_ms"] == data.duration_ms
            and receipt["media_sha256"] == [digest]
            and sha256(original) == digest
            and sha256(folder / "showcase.capture.jsonl") == data.proof_hash,
            "StageCut source mapping not verified",
        )
        document = json.loads(project.read_text(encoding="utf-8-sig"))
        path = Path(document["recording"]["path"])
        check(
            (project.parent / path).samefile(original),
            "StageCut project selected different media",
        )
        # Preserve the recording reference when publishing outside the scratch folder.
        try:
            media = os.path.relpath(original.resolve(), target.parent.resolve())
        except ValueError:
            media = str(original.resolve())
        document["recording"]["path"] = media
        with target.open("x", encoding="utf8") as stream:
            json.dump(document, stream, ensure_ascii=False, indent=2)
    return digest


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument(
        "folder", type=Path, help="Folder containing the three showcase.* files"
    )
    p.add_argument("--pid", type=int, required=True)
    p.add_argument("--hwnd", type=int, required=True)
    p.add_argument("--stagecut", type=Path)
    p.add_argument("--sha256", help="Trusted StageCut executable hash")
    p.add_argument(
        "--output",
        type=Path,
        help="New .json for import-cua or .mp4 for encode-capture",
    )
    p.add_argument("--fps", type=int, default=30)
    args = p.parse_args()
    group = [args.stagecut, args.sha256, args.output]
    if any(group) and not all(group):
        p.error(
            "Set --stagecut, --sha256 and --output together or omit all three to verify only"
        )
    data = validate_recording(args.folder, args.pid, args.hwnd)
    source = args.folder / "showcase.mp4"
    direct = args.output and args.output.suffix.lower() == ".json"
    if direct:
        digest = import_project(args.folder, data, *group)
    elif args.output:
        digest = encode(args.folder, data, *group, args.fps)
    else:
        digest = check_video(source, data)
    print(
        json.dumps(
            {
                "provider": "dcc-cua",
                "pid": args.pid,
                "hwnd": args.hwnd,
                "source": str(source.resolve()),
                "source_sha256": digest,
                "frame_proof_sha256": data.proof_hash,
                "origin_epoch_ms": data.origin_ms,
                "duration_ms": data.duration_ms,
                "captured_frames": len(data.rows),
                "observed_fps": round(1000 * len(data.rows) / data.duration_ms, 4),
                "size": [data.width, data.height],
                "stagecut": str(args.output.resolve()) if args.output else None,
                "delivery_fps": args.fps if args.output and not direct else None,
                "mapping_verified": True if direct else None,
            }
        )
    )


if __name__ == "__main__":
    main()
