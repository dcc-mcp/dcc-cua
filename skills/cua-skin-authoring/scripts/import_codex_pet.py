#!/usr/bin/env python3
"""Import & adapt OpenAI Codex Desktop Pets (`pet.json` + `spritesheet.webp`/`.png`)
or arbitrary grid spritesheets into validated `dcc-cua.skin.v1` agent packs.

Examples:
  # List all Codex pets currently installed on this machine (~/.codex/pets)
  python import_codex_pet.py --list

  # Import a Codex pet by ID into workspace .dcc-mcp/cua-skin.json (portable PNG atlas)
  python import_codex_pet.py boba --output .dcc-mcp/cua-skin.json

  # Import a Codex pet folder/pet.json with custom effects & external PNG file
  python import_codex_pet.py ~/.codex/pets/miku --external-png --burst stars --output my-miku/cua-skin.json

  # Import any custom grid spritesheet (e.g. Shimeji / RPG / studio sheet)
  python import_codex_pet.py --from-sheet my-bot.png --id studio.bot --name "Studio Bot" --cols 8 --rows 4 -o bot.skin.json
"""

from __future__ import annotations

import argparse
import base64
import json
import os
import re
import shutil
import struct
import subprocess
import sys
import zlib
from pathlib import Path
from typing import Any

SCRIPT_DIR = Path(__file__).resolve().parent
sys.path.insert(0, str(SCRIPT_DIR))
from validate_skin import (  # noqa: E402
    ALLOWED_AURA,
    ALLOWED_BURST,
    ALLOWED_CELEBRATE,
    ALLOWED_DONE_BADGE,
    ALLOWED_IDLE,
    validate_skin_dict,
)


def codex_pet_roots() -> list[Path]:
    roots: list[Path] = []
    codex_home = os.environ.get("CODEX_HOME", "").strip()
    if codex_home:
        roots.append(Path(codex_home) / "pets")
    roots.append(Path.home() / ".codex" / "pets")
    seen: set[str] = set()
    uniq: list[Path] = []
    for r in roots:
        key = str(r.resolve()) if r.exists() else str(r)
        if key not in seen:
            seen.add(key)
            uniq.append(r)
    return uniq


def probe_image_dims(path: Path) -> tuple[int, int] | None:
    data = path.read_bytes()
    if len(data) >= 24 and data.startswith(b"\x89PNG\r\n\x1a\n") and data[12:16] == b"IHDR":
        return struct.unpack(">II", data[16:24])
    if len(data) >= 30 and data[:4] == b"RIFF" and data[8:12] == b"WEBP":
        pos = 12
        while pos + 8 <= len(data):
            tag = data[pos : pos + 4]
            sz = struct.unpack_from("<I", data, pos + 4)[0]
            if tag == b"VP8X" and pos + 18 <= len(data):
                w = 1 + int.from_bytes(data[pos + 12 : pos + 15], "little")
                h = 1 + int.from_bytes(data[pos + 15 : pos + 18], "little")
                return (w, h)
            if tag == b"VP8L" and pos + 13 <= len(data):
                bits = struct.unpack_from("<I", data, pos + 9)[0]
                return ((bits & 0x3FFF) + 1, ((bits >> 14) & 0x3FFF) + 1)
            pos += 8 + sz + (sz & 1)
    return None


def transcode_to_png_bytes(src_path: Path, target_width: int | None) -> bytes:
    """Convert .webp or .png into clean RGBA PNG bytes (using Pillow or ffmpeg)."""
    if src_path.suffix.lower() == ".png" and target_width is None:
        return src_path.read_bytes()
    try:
        from PIL import Image  # type: ignore
        import io

        with Image.open(src_path) as im:
            im = im.convert("RGBA")
            if target_width and im.width > target_width:
                ratio = target_width / im.width
                im = im.resize((target_width, max(1, round(im.height * ratio))), Image.Resampling.LANCZOS)
            buf = io.BytesIO()
            im.save(buf, format="PNG", optimize=True)
            return buf.getvalue()
    except ImportError:
        pass

    ffmpeg = shutil.which("ffmpeg")
    if not ffmpeg:
        if src_path.suffix.lower() == ".png":
            return src_path.read_bytes()
        raise RuntimeError(
            f"Neither Pillow nor ffmpeg is installed to convert WebP '{src_path}'. "
            "Install ffmpeg or `pip install pillow` and retry."
        )
    cmd = [ffmpeg, "-v", "error", "-i", str(src_path)]
    if target_width:
        cmd += ["-vf", f"scale=min({target_width}\\,iw):-1:flags=lanczos"]
    cmd += ["-f", "image2pipe", "-vcodec", "png", "-"]
    proc = subprocess.run(cmd, capture_output=True, check=False)
    if proc.returncode != 0 or not proc.stdout:
        raise RuntimeError(f"ffmpeg conversion failed: {proc.stderr.decode('utf-8', 'replace').strip()}")
    return proc.stdout


def extract_palette_from_png(png_bytes: bytes) -> tuple[str, str, str]:
    """Pure-stdlib dominant vibrant palette extractor from RGBA PNG bytes."""
    try:
        assert png_bytes.startswith(b"\x89PNG\r\n\x1a\n")
        pos = 8
        width = height = bit_depth = color_type = 0
        idat = bytearray()
        while pos + 8 <= len(png_bytes):
            length, tag = struct.unpack_from(">I4s", png_bytes, pos)
            chunk = png_bytes[pos + 8 : pos + 8 + length]
            pos += 12 + length
            if tag == b"IHDR":
                width, height, bit_depth, color_type = struct.unpack(">IIBB", chunk[:10])
            elif tag == b"IDAT":
                idat.extend(chunk)
            elif tag == b"IEND":
                break
        if bit_depth != 8 or color_type not in (2, 6) or width == 0 or height == 0:
            return ("#16B9E6", "#0A74DA", "#149C9C")
        bpp = 4 if color_type == 6 else 3
        raw = zlib.decompress(bytes(idat))
        stride = width * bpp
        prev = bytearray(stride)
        sr = sg = sb = cnt = 0
        for y in range(height):
            off = y * (stride + 1)
            ftype = raw[off]
            row = bytearray(raw[off + 1 : off + 1 + stride])
            if ftype == 1:
                for i in range(bpp, stride):
                    row[i] = (row[i] + row[i - bpp]) & 0xFF
            elif ftype == 2:
                for i in range(stride):
                    row[i] = (row[i] + prev[i]) & 0xFF
            elif ftype == 3:
                for i in range(stride):
                    a = row[i - bpp] if i >= bpp else 0
                    row[i] = (row[i] + ((a + prev[i]) >> 1)) & 0xFF
            elif ftype == 4:
                for i in range(stride):
                    a = row[i - bpp] if i >= bpp else 0
                    b = prev[i]
                    c = prev[i - bpp] if i >= bpp else 0
                    p = a + b - c
                    pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
                    pr = a if pa <= pb and pa <= pc else (b if pb <= pc else c)
                    row[i] = (row[i] + pr) & 0xFF
            prev = row
            if y % 3 != 0:
                continue
            for x in range(0, width, 3):
                idx = x * bpp
                if bpp == 4 and row[idx + 3] < 200:
                    continue
                r, g, b = row[idx], row[idx + 1], row[idx + 2]
                mx, mn = max(r, g, b), min(r, g, b)
                if mx < 45 or mn > 225 or (mx - mn) < 22:
                    continue
                sr += r
                sg += g
                sb += b
                cnt += 1
        if cnt == 0:
            return ("#16B9E6", "#0A74DA", "#149C9C")
        r, g, b = sr // cnt, sg // cnt, sb // cnt
        primary = f"#{r:02X}{g:02X}{b:02X}"
        secondary = f"#{int(r * 0.72):02X}{int(g * 0.72):02X}{int(b * 0.76):02X}"
        accent = f"#{min(255, int(r * 1.18 + 20)):02X}{min(255, int(g * 1.18 + 20)):02X}{min(255, int(b * 1.18 + 20)):02X}"
        return (primary, secondary, accent)
    except Exception:
        return ("#16B9E6", "#0A74DA", "#149C9C")


def discover_codex_pets() -> list[dict[str, Any]]:
    found: list[dict[str, Any]] = []
    for root in codex_pet_roots():
        if not root.is_dir():
            continue
        for child in sorted(root.iterdir()):
            manifest_path = child / "pet.json"
            if not manifest_path.is_file():
                continue
            try:
                manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
            except Exception:
                continue
            sheet_rel = manifest.get("spritesheetPath", "spritesheet.webp")
            sheet_path = child / sheet_rel
            dims = probe_image_dims(sheet_path) if sheet_path.is_file() else None
            ver = manifest.get("spriteVersionNumber")
            if ver is None and dims:
                ver = 2 if (dims[1] / max(1, dims[0])) > 1.36 else 1
            found.append(
                {
                    "id": manifest.get("id", child.name),
                    "displayName": manifest.get("displayName", child.name),
                    "version": ver or 1,
                    "dims": dims,
                    "pet_json": str(manifest_path),
                    "sheet_exists": sheet_path.is_file(),
                }
            )
    return found


def resolve_codex_source(source: str) -> tuple[Path, dict[str, Any]]:
    p = Path(source).expanduser()
    if p.is_file():
        return p, json.loads(p.read_text(encoding="utf-8"))
    if p.is_dir() and (p / "pet.json").is_file():
        pj = p / "pet.json"
        return pj, json.loads(pj.read_text(encoding="utf-8"))
    for root in codex_pet_roots():
        cand = root / source / "pet.json"
        if cand.is_file():
            return cand, json.loads(cand.read_text(encoding="utf-8"))
    raise FileNotFoundError(
        f"Codex pet '{source}' not found (checked direct path and {', '.join(str(r) for r in codex_pet_roots())})"
    )


def sanitize_slug(raw: str) -> str:
    slug = re.sub(r"[^a-z0-9._-]+", "-", raw.strip().lower()).strip("-.")
    return slug[:56] or "pet"


def main() -> int:
    parser = argparse.ArgumentParser(
        description="Import OpenAI Codex Desktop Pets or custom spritesheets into dcc-cua.skin.v1."
    )
    parser.add_argument("source", nargs="?", help="Codex pet ID (e.g. boba), pet folder, or pet.json path")
    parser.add_argument("--list", action="store_true", help="List all installed Codex pets (~/.codex/pets)")
    parser.add_argument("--from-sheet", type=Path, help="Import an arbitrary grid spritesheet (.png/.webp) directly")
    parser.add_argument("--id", help="Override output skin id (default: codex.<pet-id>)")
    parser.add_argument("--name", help="Override display name")
    parser.add_argument("--cols", type=int, help="Grid columns (default: 8 for Codex)")
    parser.add_argument("--rows", type=int, help="Grid rows (default: auto 9 for v1 or 11 for v2)")
    parser.add_argument("--fps", type=float, default=9.0, help="Animation FPS (1..30, default 9.0)")
    parser.add_argument("--scale", type=float, default=0.98, help="Visual scale multiplier (0.5..2.5, default 0.98 nimble cursor size)")
    parser.add_argument("--cell-width", type=int, default=96, help="Max pixel width per cell when converting (default 96 -> 768px sheet)")
    parser.add_argument("--external-png", action="store_true", help="Save PNG beside output JSON instead of embedding base64")
    parser.add_argument("--accent-ring", action="store_true", help="Draw subtle agent-colored ring halo behind pet")
    parser.add_argument("--idle", choices=sorted(ALLOWED_IDLE), default="gentle_bob")
    parser.add_argument("--celebrate", choices=sorted(ALLOWED_CELEBRATE), default="confetti_hop")
    parser.add_argument("--burst", choices=sorted(ALLOWED_BURST), default="voxels")
    parser.add_argument("--done-badge", choices=sorted(ALLOWED_DONE_BADGE), default="check_orb")
    parser.add_argument("--aura", choices=sorted(ALLOWED_AURA), default="adaptive")
    parser.add_argument("--output", "-o", type=Path, help="Output .skin.json / .dcc-mcp/cua-skin.json path")
    args = parser.parse_args()

    if args.list:
        pets = discover_codex_pets()
        if not pets:
            print("No Codex pets found under ~/.codex/pets.")
            return 0
        print(f"Found {len(pets)} installed Codex pet(s):")
        for pet in pets:
            dims = f"{pet['dims'][0]}x{pet['dims'][1]}" if pet["dims"] else "unknown"
            print(f"  - codex:{pet['id']:<14}  name={pet['displayName']!r:<16}  v{pet['version']}  sheet={dims}  ({pet['pet_json']})")
        return 0

    if not args.output:
        parser.error("--output / -o is required when importing a pet or spritesheet")

    if args.from_sheet:
        sheet_path = args.from_sheet.expanduser()
        if not sheet_path.is_file():
            print(f"[FAIL] Spritesheet not found: {sheet_path}", file=sys.stderr)
            return 1
        raw_id = args.id or f"community.{sanitize_slug(sheet_path.stem)}"
        display_name = args.name or sheet_path.stem
        cols = args.cols or 8
        rows = args.rows or 9
        atlas_format = "custom_grid"
        author = "Community Spritesheet"
    else:
        if not args.source:
            parser.error("Provide a Codex pet ID/path, --from-sheet, or --list")
        pet_json_path, manifest = resolve_codex_source(args.source)
        sheet_rel = manifest.get("spritesheetPath", "spritesheet.webp")
        sheet_path = pet_json_path.parent / sheet_rel
        if not sheet_path.is_file():
            print(f"[FAIL] Spritesheet missing: {sheet_path}", file=sys.stderr)
            return 1
        pet_id = sanitize_slug(manifest.get("id", pet_json_path.parent.name))
        raw_id = args.id or f"codex.{pet_id}"
        display_name = args.name or f"{manifest.get('displayName', pet_id)} (Codex Pet)"
        dims = probe_image_dims(sheet_path)
        ver = manifest.get("spriteVersionNumber")
        if ver is None and dims:
            ver = 2 if (dims[1] / max(1, dims[0])) > 1.36 else 1
        cols = args.cols or 8
        rows = args.rows or (11 if ver == 2 else 9)
        atlas_format = "codex_v2" if rows >= 11 else "codex_v1"
        author = "Codex Pet Ecosystem"

    target_w = cols * args.cell_width if args.cell_width and args.cell_width > 0 else None
    png_bytes = transcode_to_png_bytes(sheet_path, target_w)
    primary, secondary, accent = extract_palette_from_png(png_bytes)

    args.output.parent.mkdir(parents=True, exist_ok=True)
    if args.external_png:
        png_name = f"{args.output.stem}.atlas.png"
        (args.output.parent / png_name).write_bytes(png_bytes)
        image_field = png_name
    else:
        image_field = "data:image/png;base64," + base64.b64encode(png_bytes).decode("ascii")

    pack: dict[str, Any] = {
        "schema": "dcc-cua.skin.v1",
        "id": raw_id,
        "name": display_name[:48],
        "author": author,
        "version": "2.0.0" if atlas_format == "codex_v2" else "1.0.0",
        "body_shape": "sprite_atlas",
        "palette": {
            "primary": primary,
            "secondary": secondary,
            "accent": accent,
            "navy": "#0B1F45",
            "eye": "#F8FAFC",
            "pupil": "#0B1F45",
            "tab": "#3A3D42",
            "success": "#34D399",
            "warn": "#F59E0B",
            "swarm_palette": [
                primary,
                "#16B9E6",
                "#10B981",
                "#F59E0B",
                "#8B5CF6",
                "#F43F5E",
                "#38BDF8",
                "#149C9C",
            ],
        },
        "geometry": {
            "subd_idle": 0.64,
            "subd_work": 0.34,
            "zero_halo": True,
        },
        "particles": {
            "kind": "none",
            "count": 0,
            "orbit_speed": 0.0,
        },
        "swarm_split": {
            "mother_radius": 20.0,
            "sub_agent_radius": 15.0,
            "inherit_body_shape": True,
        },
        "motion": {
            "idle_animation": args.idle,
            "celebrate_animation": args.celebrate,
            "hover_amp": 0.45,
            "hop_height": 0.55,
            "gaze_strength": 1.0,
            "gaze_ticks": True,
            "spring_omega": 24.0,
            "pulse_pop_scale": 0.10,
        },
        "effects": {
            "click_burst": args.burst,
            "celebrate_count": 6,
            "done_badge": args.done_badge,
            "aura_style": args.aura,
            "show_label_pill": True,
        },
        "sprite_atlas": {
            "format": atlas_format,
            "image": image_field,
            "cols": cols,
            "rows": rows,
            "fps": args.fps,
            "scale": args.scale,
            "accent_ring": args.accent_ring,
        },
    }

    errors, warnings = validate_skin_dict(pack, base_dir=args.output.parent)
    if errors:
        print("[FAIL] Imported skin pack failed validation:", file=sys.stderr)
        for err in errors:
            print(f"  - ERROR: {err}", file=sys.stderr)
        return 1

    args.output.write_text(json.dumps(pack, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    size_kb = args.output.stat().st_size / 1024.0
    print(
        f"[OK] Imported '{display_name}' -> {args.output} "
        f"(id={raw_id}, format={atlas_format}, {cols}x{rows}, palette={primary}/{secondary}, {size_kb:.1f} KiB)"
    )
    for w in warnings:
        print(f"  - WARN: {w}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
