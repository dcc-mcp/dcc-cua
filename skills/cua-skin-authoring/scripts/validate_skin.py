#!/usr/bin/env python3
"""Deterministic validator for `dcc-cua.skin.v1` companion & custom-agent skin packs."""

from __future__ import annotations

import argparse
import base64
import json
import re
import struct
import sys
from pathlib import Path
from typing import Any

HEX_RE = re.compile(r"^#[0-9A-Fa-f]{6}$")
ID_RE = re.compile(r"^[a-z0-9][a-z0-9._-]{1,63}$")
ALLOWED_SHAPES = {
    "voxy_subd",
    "hexie_protocol",
    "nody_bezier",
    "orb_bot",
    "diamond_prism",
    "custom_sprite",
    "sprite_atlas",
    "goop_cat",
    "classic_pointer",
}
ALLOWED_ATLAS_FORMATS = {"codex_v1", "codex_v2", "custom_grid"}
ALLOWED_EYES = {"voxel_square", "pill", "visor"}
ALLOWED_PARTICLES = {"voxels", "vertex_node", "bezier_handles", "none"}
ALLOWED_IDLE = {"orbital_hover", "figure8_float", "bouncy_hop", "gentle_bob", "still"}
ALLOWED_CELEBRATE = {"confetti_hop", "ring_burst", "halo_spin", "sparkle_rise", "none"}
ALLOWED_BURST = {"voxels", "rings", "sparks", "stars", "none"}
ALLOWED_DONE_BADGE = {"check_orb", "star_orb", "halo_ring", "none"}
ALLOWED_AURA = {"adaptive", "ring", "corners", "none"}
MAX_SPRITE_DATA_BYTES = 262_144
MAX_SPRITE_DIM = 256
MAX_ATLAS_DATA_BYTES = 4_194_304
MAX_ATLAS_DIM = 4096
PNG_SIG = b"\x89PNG\r\n\x1a\n"


def hex_to_srgb(h: str) -> tuple[float, float, float]:
    return (int(h[1:3], 16) / 255.0, int(h[3:5], 16) / 255.0, int(h[5:7], 16) / 255.0)


def rel_luminance(h: str) -> float:
    def lin(c: float) -> float:
        return c / 12.92 if c <= 0.03928 else ((c + 0.055) / 1.055) ** 2.4

    r, g, b = hex_to_srgb(h)
    return 0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b)


def contrast_ratio(a: str, b: str) -> float:
    la, lb = rel_luminance(a), rel_luminance(b)
    hi, lo = max(la, lb), min(la, lb)
    return (hi + 0.05) / (lo + 0.05)


def _check_png_bytes(raw: bytes, label: str, errors: list[str]) -> None:
    if len(raw) < 24 or not raw.startswith(PNG_SIG) or raw[12:16] != b"IHDR":
        errors.append(f"{label} is not a valid PNG image")
        return
    width, height = struct.unpack(">II", raw[16:24])
    if width == 0 or height == 0 or width > MAX_SPRITE_DIM or height > MAX_SPRITE_DIM:
        errors.append(
            f"{label} dimensions {width}x{height} exceed limit {MAX_SPRITE_DIM}x{MAX_SPRITE_DIM}"
        )


def _validate_sprite_source(
    src: Any,
    label: str,
    base_dir: Path | None,
    errors: list[str],
    warnings: list[str],
) -> None:
    if not isinstance(src, str) or not src.strip():
        errors.append(f"{label} must be a non-empty PNG data URI or relative .png path")
        return
    trimmed = src.strip()
    if len(trimmed) > MAX_SPRITE_DATA_BYTES:
        errors.append(f"{label} exceeds {MAX_SPRITE_DATA_BYTES} byte limit ({len(trimmed)} bytes)")
        return
    if trimmed.startswith("data:image/png;base64,"):
        b64 = trimmed[len("data:image/png;base64,") :]
        try:
            raw = base64.b64decode(b64, validate=True)
        except Exception as exc:
            errors.append(f"{label} has invalid base64 payload ({exc})")
            return
        _check_png_bytes(raw, label, errors)
        return
    if trimmed.startswith("data:image/webp;base64,"):
        warnings.append(
            f"{label} uses WebP (supported in Chrome overlay; use PNG for native desktop + browser parity)"
        )
        return
    if "://" in trimmed or trimmed.startswith("data:") or ".." in trimmed or trimmed.startswith(("/", "\\")) or ":" in trimmed:
        errors.append(f"{label} must not be a remote URL, absolute path, or parent-traversal path")
        return
    if not trimmed.lower().endswith(".png"):
        errors.append(f"{label} relative sprite file must end with .png")
        return
    if base_dir is not None:
        full = base_dir / trimmed
        if not full.is_file():
            errors.append(f"{label} references missing relative file '{trimmed}'")
        else:
            raw = full.read_bytes()
            if len(raw) > 192 * 1024:
                errors.append(f"{label} file exceeds 192 KiB raw limit")
            else:
                _check_png_bytes(raw, label, errors)


def validate_skin_dict(data: Any, base_dir: Path | None = None) -> tuple[list[str], list[str]]:
    errors: list[str] = []
    warnings: list[str] = []
    if not isinstance(data, dict):
        return ["Root JSON value must be an object"], []

    if data.get("schema") != "dcc-cua.skin.v1":
        errors.append(f"schema must be 'dcc-cua.skin.v1', got {data.get('schema')!r}")

    sid = data.get("id")
    if not isinstance(sid, str) or not ID_RE.match(sid):
        errors.append("id must match ^[a-z0-9][a-z0-9._-]{1,63}$")

    name = data.get("name")
    if not isinstance(name, str) or not (1 <= len(name.strip()) <= 48):
        errors.append("name must be a non-empty string up to 48 chars")

    shape = data.get("body_shape", "voxy_subd")
    if shape not in ALLOWED_SHAPES:
        errors.append(f"body_shape must be one of {sorted(ALLOWED_SHAPES)}, got {shape!r}")

    pal = data.get("palette")
    if not isinstance(pal, dict):
        errors.append("palette object is required")
        return errors, warnings

    for req_key in ("primary", "secondary", "eye"):
        val = pal.get(req_key)
        if not isinstance(val, str) or not HEX_RE.match(val):
            errors.append(f"palette.{req_key} must be #RRGGBB, got {val!r}")

    for opt_key in ("accent", "navy", "pupil", "blush", "tab", "success", "warn"):
        if opt_key in pal:
            val = pal[opt_key]
            if not isinstance(val, str) or not HEX_RE.match(val):
                errors.append(f"palette.{opt_key} must be #RRGGBB, got {val!r}")

    if "swarm_palette" in pal:
        sp = pal["swarm_palette"]
        if not isinstance(sp, list) or not (1 <= len(sp) <= 16):
            errors.append("palette.swarm_palette must contain 1..16 hex colors")
        else:
            for idx, c in enumerate(sp):
                if not isinstance(c, str) or not HEX_RE.match(c):
                    errors.append(f"palette.swarm_palette[{idx}] must be #RRGGBB")
            if len(sp) < 4:
                warnings.append("palette.swarm_palette has fewer than 4 distinct swarm colors")

    if "role_colors" in pal:
        rc = pal["role_colors"]
        if not isinstance(rc, dict):
            errors.append("palette.role_colors must be an object mapping role -> #RRGGBB")
        else:
            for rk, rv in rc.items():
                if not isinstance(rv, str) or not HEX_RE.match(rv):
                    errors.append(f"palette.role_colors[{rk!r}] must be #RRGGBB")

    geom = data.get("geometry", {})
    if not isinstance(geom, dict):
        errors.append("geometry must be an object")
    else:
        eye_style = geom.get("eye_style", "voxel_square")
        if eye_style not in ALLOWED_EYES:
            errors.append(f"geometry.eye_style must be one of {sorted(ALLOWED_EYES)}")
        subd_idle = float(geom.get("subd_idle", 0.64))
        subd_work = float(geom.get("subd_work", 0.34))
        if not (0.08 <= subd_idle <= 0.92):
            errors.append("geometry.subd_idle must be in [0.08, 0.92]")
        if not (0.08 <= subd_work <= 0.92):
            errors.append("geometry.subd_work must be in [0.08, 0.92]")
        if shape == "voxy_subd" and abs(subd_idle - subd_work) < 0.12:
            warnings.append("voxy_subd works best when |subd_idle - subd_work| >= 0.15 for clear SubD morph feel")
        if geom.get("zero_halo") is False:
            warnings.append("zero_halo=false may introduce dark fringes over bright or grey DCC toolbars")

        # Contrast audit for parametric eye readability
        if not errors and shape not in ("custom_sprite", "sprite_atlas"):
            if eye_style == "voxel_square":
                pupil = pal.get("pupil", "#0B1F45")
                cr = contrast_ratio(pal["eye"], pupil)
                if cr < 3.0:
                    errors.append(f"eye/pupil contrast ratio {cr:.2f}:1 is below minimum 3.0:1")
            else:
                bg = pal.get("navy", "#0B1F45") if eye_style == "visor" else pal["primary"]
                cr = contrast_ratio(pal["eye"], bg)
                if cr < 2.2:
                    warnings.append(f"eye/body contrast ratio {cr:.2f}:1 is low; consider brighter eye or deeper primary")

    particles = data.get("particles", {})
    if isinstance(particles, dict):
        pk = particles.get("kind", "voxels")
        if pk not in ALLOWED_PARTICLES:
            errors.append(f"particles.kind must be one of {sorted(ALLOWED_PARTICLES)}")
        cnt = particles.get("count", 2)
        if not isinstance(cnt, int) or not (0 <= cnt <= 4):
            errors.append("particles.count must be integer in 0..4")

    # Declarative motion block
    if "motion" in data:
        motion = data["motion"]
        if not isinstance(motion, dict):
            errors.append("motion must be an object")
        else:
            idle_a = motion.get("idle_animation", "orbital_hover")
            if idle_a not in ALLOWED_IDLE:
                errors.append(f"motion.idle_animation must be one of {sorted(ALLOWED_IDLE)}")
            cel_a = motion.get("celebrate_animation", "confetti_hop")
            if cel_a not in ALLOWED_CELEBRATE:
                errors.append(f"motion.celebrate_animation must be one of {sorted(ALLOWED_CELEBRATE)}")
            for k, lo, hi in (
                ("hover_amp", 0.0, 2.5),
                ("hop_height", 0.0, 2.5),
                ("gaze_strength", 0.0, 2.0),
                ("blink_interval_secs", 0.0, 12.0),
                ("spring_omega", 8.0, 48.0),
                ("pulse_pop_scale", 0.0, 0.35),
            ):
                if k in motion:
                    v = motion[k]
                    if not isinstance(v, (int, float)) or not (lo <= float(v) <= hi):
                        errors.append(f"motion.{k} must be in [{lo}, {hi}]")

    # Declarative effects block
    if "effects" in data:
        eff = data["effects"]
        if not isinstance(eff, dict):
            errors.append("effects must be an object")
        else:
            cb = eff.get("click_burst", "voxels")
            if cb not in ALLOWED_BURST:
                errors.append(f"effects.click_burst must be one of {sorted(ALLOWED_BURST)}")
            db = eff.get("done_badge", "check_orb")
            if db not in ALLOWED_DONE_BADGE:
                errors.append(f"effects.done_badge must be one of {sorted(ALLOWED_DONE_BADGE)}")
            au = eff.get("aura_style", "adaptive")
            if au not in ALLOWED_AURA:
                errors.append(f"effects.aura_style must be one of {sorted(ALLOWED_AURA)}")
            if "celebrate_count" in eff:
                cc = eff["celebrate_count"]
                if not isinstance(cc, int) or not (0 <= cc <= 12):
                    errors.append("effects.celebrate_count must be integer in 0..12")
            if "celebrate_colors" in eff:
                ccols = eff["celebrate_colors"]
                if not isinstance(ccols, list) or len(ccols) > 8:
                    errors.append("effects.celebrate_colors must be a list of at most 8 #RRGGBB colors")
                else:
                    for idx, c in enumerate(ccols):
                        if not isinstance(c, str) or not HEX_RE.match(c):
                            errors.append(f"effects.celebrate_colors[{idx}] must be #RRGGBB")
            for k in ("pill_bg", "pill_text"):
                if k in eff and (not isinstance(eff[k], str) or not HEX_RE.match(eff[k])):
                    errors.append(f"effects.{k} must be #RRGGBB")
            if "impression_overrides" in eff:
                imp_map = eff["impression_overrides"]
                if not isinstance(imp_map, dict) or len(imp_map) > 32:
                    errors.append("effects.impression_overrides must be an object with at most 32 entries")
                else:
                    for ik, iv in imp_map.items():
                        if not isinstance(iv, dict):
                            errors.append(f"effects.impression_overrides[{ik!r}] must be an object")
                            continue
                        if "color" in iv and (not isinstance(iv["color"], str) or not HEX_RE.match(iv["color"])):
                            errors.append(f"effects.impression_overrides[{ik!r}].color must be #RRGGBB")
                        if "badge" in iv and (not isinstance(iv["badge"], str) or not (1 <= len(iv["badge"]) <= 20)):
                            errors.append(f"effects.impression_overrides[{ik!r}].badge must be 1..20 chars")
                        if "radius_scale" in iv:
                            rs = iv["radius_scale"]
                            if not isinstance(rs, (int, float)) or not (0.5 <= float(rs) <= 2.0):
                                errors.append(f"effects.impression_overrides[{ik!r}].radius_scale must be in [0.5, 2.0]")

    # Custom sprite pack block
    if shape == "custom_sprite" and "sprites" not in data:
        errors.append("body_shape='custom_sprite' requires a 'sprites' object with at least one PNG sprite")
    if "sprites" in data:
        sprites = data["sprites"]
        if not isinstance(sprites, dict):
            errors.append("sprites must be an object")
        else:
            has_any = False
            for slot in ("idle", "work", "look", "happy", "warn"):
                if slot in sprites and sprites[slot] is not None:
                    has_any = True
                    _validate_sprite_source(sprites[slot], f"sprites.{slot}", base_dir, errors, warnings)
            if shape == "custom_sprite" and not has_any:
                errors.append("sprites must specify at least 'idle' (or another mood sprite) for custom_sprite")
            if "scale" in sprites:
                sc = sprites["scale"]
                if not isinstance(sc, (int, float)) or not (0.5 <= float(sc) <= 2.0):
                    errors.append("sprites.scale must be in [0.5, 2.0]")

    # Multi-frame sprite atlas block (Codex Pet v1/v2 & custom grids)
    if shape == "sprite_atlas" and "sprite_atlas" not in data:
        errors.append("body_shape='sprite_atlas' requires a 'sprite_atlas' object")
    if "sprite_atlas" in data:
        atlas = data["sprite_atlas"]
        if not isinstance(atlas, dict):
            errors.append("sprite_atlas must be an object")
        else:
            fmt = atlas.get("format", "codex_v1")
            if fmt not in ALLOWED_ATLAS_FORMATS:
                errors.append(f"sprite_atlas.format must be one of {sorted(ALLOWED_ATLAS_FORMATS)}")
            img = atlas.get("image")
            if not isinstance(img, str) or not img.strip():
                errors.append("sprite_atlas.image is required")
            else:
                trimmed = img.strip()
                if len(trimmed) > MAX_ATLAS_DATA_BYTES:
                    errors.append(f"sprite_atlas.image exceeds {MAX_ATLAS_DATA_BYTES} byte limit")
                elif trimmed.startswith("data:image/png;base64,"):
                    try:
                        raw = base64.b64decode(trimmed[len("data:image/png;base64,") :], validate=True)
                        if len(raw) < 24 or not raw.startswith(PNG_SIG) or raw[12:16] != b"IHDR":
                            errors.append("sprite_atlas.image is not a valid PNG")
                        else:
                            w, h = struct.unpack(">II", raw[16:24])
                            if w == 0 or h == 0 or w > MAX_ATLAS_DIM or h > MAX_ATLAS_DIM:
                                errors.append(f"sprite_atlas.image dimensions {w}x{h} exceed {MAX_ATLAS_DIM}x{MAX_ATLAS_DIM}")
                    except Exception as exc:
                        errors.append(f"sprite_atlas.image has invalid base64 ({exc})")
                elif trimmed.startswith("data:image/webp;base64,"):
                    pass
                elif "://" in trimmed or trimmed.startswith("data:") or ".." in trimmed or trimmed.startswith(("/", "\\")) or ":" in trimmed:
                    errors.append("sprite_atlas.image must not be a remote URL, absolute path, or parent-traversal path")
                elif not trimmed.lower().endswith((".png", ".webp")):
                    errors.append("sprite_atlas.image relative file must end with .png or .webp")
                elif base_dir is not None and not (base_dir / trimmed).is_file():
                    errors.append(f"sprite_atlas.image references missing file '{trimmed}'")
            for k, lo, hi in (("cols", 1, 32), ("rows", 1, 32)):
                if k in atlas and (not isinstance(atlas[k], int) or not (lo <= atlas[k] <= hi)):
                    errors.append(f"sprite_atlas.{k} must be integer in {lo}..{hi}")
            if "fps" in atlas and (not isinstance(atlas["fps"], (int, float)) or not (1.0 <= float(atlas["fps"]) <= 30.0)):
                errors.append("sprite_atlas.fps must be in [1.0, 30.0]")
            if "scale" in atlas and (not isinstance(atlas["scale"], (int, float)) or not (0.5 <= float(atlas["scale"]) <= 2.5)):
                errors.append("sprite_atlas.scale must be in [0.5, 2.5]")
            if "states" in atlas:
                st = atlas["states"]
                if not isinstance(st, dict) or len(st) > 24:
                    errors.append("sprite_atlas.states must be an object with at most 24 entries")
                else:
                    for sk, sv in st.items():
                        if not isinstance(sv, dict) or not isinstance(sv.get("row"), int) or not isinstance(sv.get("frames"), int):
                            errors.append(f"sprite_atlas.states[{sk!r}] must have integer 'row' and 'frames'")

    return errors, warnings


def main() -> int:
    parser = argparse.ArgumentParser(description="Validate dcc-cua.skin.v1 JSON skin packs.")
    parser.add_argument("files", nargs="+", type=Path, help="Skin JSON file(s) to validate")
    args = parser.parse_args()

    failed = False
    for path in args.files:
        try:
            data = json.loads(path.read_text(encoding="utf-8"))
        except Exception as exc:
            print(f"[FAIL] {path}: invalid JSON ({exc})", file=sys.stderr)
            failed = True
            continue
        errors, warnings = validate_skin_dict(data, base_dir=path.parent)
        if errors:
            failed = True
            print(f"[FAIL] {path}:")
            for e in errors:
                print(f"  - ERROR: {e}")
        else:
            print(f"[PASS] {path} (id={data.get('id')}, shape={data.get('body_shape', 'voxy_subd')})")
        for w in warnings:
            print(f"  - WARN:  {w}")
    return 1 if failed else 0


if __name__ == "__main__":
    raise SystemExit(main())
