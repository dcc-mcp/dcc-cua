#!/usr/bin/env python3
"""One-command scaffolder for open `dcc-cua.skin.v1` custom agent & companion skin packs.

Supports two zero-friction workflows:
1. Bring-Your-Own-Agent PNG mascot (`--from-image my-bot.png`):
   Automatically validates/downscales (up to 128x128 if Pillow is installed), embeds
   transparent PNG(s) as portable base64 data URIs (or keeps relative paths with
   `--relative-sprites`), configures motion/effects, and validates the generated pack.
2. Parametric companion customization (`--template voxy|orb|prism|hexie|nody`):
   Generates a clean JSON pack with custom colors, idle/celebration choreography,
   click bursts, done badges, and per-impression bindings.
"""

from __future__ import annotations

import argparse
import base64
import io
import json
import sys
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
    MAX_SPRITE_DIM,
    validate_skin_dict,
)

TEMPLATES: dict[str, dict[str, Any]] = {
    "voxy": {
        "body_shape": "voxy_subd",
        "palette": {
            "primary": "#16B9E6",
            "secondary": "#0A74DA",
            "accent": "#149C9C",
            "navy": "#0B1F45",
            "eye": "#E9F6FB",
            "pupil": "#0B1F45",
            "blush": "#5EEAD4",
            "tab": "#3A3D42",
            "success": "#34D399",
            "warn": "#F59E0B",
        },
        "geometry": {
            "subd_idle": 0.64,
            "subd_work": 0.34,
            "bevel_depth": 0.16,
            "eye_style": "voxel_square",
            "zero_halo": True,
        },
        "particles": {"kind": "voxels", "count": 2, "orbit_speed": 3.4},
    },
    "orb": {
        "body_shape": "orb_bot",
        "palette": {
            "primary": "#38BDF8",
            "secondary": "#6366F1",
            "accent": "#A5F3FC",
            "navy": "#0F172A",
            "eye": "#F0F9FF",
            "pupil": "#0F172A",
            "blush": "#818CF8",
            "tab": "#282828",
            "success": "#34D399",
            "warn": "#F59E0B",
        },
        "geometry": {"eye_style": "visor", "bevel_depth": 0.16, "breathing_amp": 0.032, "zero_halo": True},
        "particles": {"kind": "vertex_node", "count": 2, "orbit_speed": 4.0},
    },
    "prism": {
        "body_shape": "diamond_prism",
        "palette": {
            "primary": "#A855F7",
            "secondary": "#6D28D9",
            "accent": "#38BDF8",
            "navy": "#1E103C",
            "eye": "#FAF5FF",
            "pupil": "#1E103C",
            "blush": "#F472B6",
            "tab": "#1E1E1E",
            "success": "#34D399",
            "warn": "#F59E0B",
        },
        "geometry": {"eye_style": "voxel_square", "bevel_depth": 0.20, "zero_halo": True},
        "particles": {"kind": "voxels", "count": 3, "orbit_speed": 3.6},
    },
    "hexie": {
        "body_shape": "hexie_protocol",
        "palette": {
            "primary": "#0A74DA",
            "secondary": "#16B9E6",
            "accent": "#149C9C",
            "navy": "#0B1F45",
            "eye": "#E9F6FB",
            "pupil": "#0B1F45",
            "tab": "#3A3D42",
        },
        "geometry": {"eye_style": "pill", "bevel_depth": 0.14, "zero_halo": True},
        "particles": {"kind": "vertex_node", "count": 1, "orbit_speed": 3.8},
    },
    "nody": {
        "body_shape": "nody_bezier",
        "palette": {
            "primary": "#0A74DA",
            "secondary": "#0B1F45",
            "accent": "#16B9E6",
            "navy": "#0B1F45",
            "eye": "#E9F6FB",
            "pupil": "#0B1F45",
            "tab": "#3A3D42",
        },
        "geometry": {"eye_style": "visor", "bevel_depth": 0.12, "zero_halo": True},
        "particles": {"kind": "bezier_handles", "count": 2, "orbit_speed": 3.2},
    },
}


def encode_png_as_data_uri(img_path: Path, max_dim: int = 128) -> str:
    raw = img_path.read_bytes()
    try:
        from PIL import Image  # type: ignore

        with Image.open(io.BytesIO(raw)) as im:
            im = im.convert("RGBA")
            cap = min(max_dim, MAX_SPRITE_DIM)
            if im.width > cap or im.height > cap:
                im.thumbnail((cap, cap), Image.Resampling.LANCZOS)
            buf = io.BytesIO()
            im.save(buf, format="PNG", optimize=True)
            raw = buf.getvalue()
    except ImportError:
        pass
    b64 = base64.b64encode(raw).decode("ascii")
    return f"data:image/png;base64,{b64}"


def main() -> int:
    parser = argparse.ArgumentParser(
        description="Scaffold a validated dcc-cua.skin.v1 skin pack or custom PNG agent."
    )
    parser.add_argument("--id", required=True, help="Machine ID (e.g. studio.my-agent)")
    parser.add_argument("--name", required=True, help="Display name (e.g. 'My Studio Bot')")
    parser.add_argument("--author", default="Community", help="Author or studio name")
    parser.add_argument(
        "--template",
        choices=sorted(TEMPLATES.keys()),
        default="voxy",
        help="Parametric template when not using --from-image",
    )
    parser.add_argument("--from-image", type=Path, help="Transparent PNG for custom_sprite idle/default agent")
    parser.add_argument("--work-image", type=Path, help="Optional PNG for work mood")
    parser.add_argument("--look-image", type=Path, help="Optional PNG for look mood")
    parser.add_argument("--happy-image", type=Path, help="Optional PNG for happy/done mood")
    parser.add_argument("--warn-image", type=Path, help="Optional PNG for warn mood")
    parser.add_argument("--sprite-max-dim", type=int, default=128, help="Max width/height when embedding PNG (<=256)")
    parser.add_argument("--sprite-scale", type=float, default=1.18, help="Sprite size scale (0.5..2.0)")
    parser.add_argument("--no-flip-gaze", action="store_true", help="Disable horizontal gaze flip on custom sprites")
    parser.add_argument("--no-accent-ring", action="store_true", help="Disable colored accent ring behind custom sprite")
    parser.add_argument("--primary", help="Override palette.primary (#RRGGBB)")
    parser.add_argument("--secondary", help="Override palette.secondary (#RRGGBB)")
    parser.add_argument("--accent", help="Override palette.accent (#RRGGBB)")
    parser.add_argument("--idle", choices=sorted(ALLOWED_IDLE), default="orbital_hover")
    parser.add_argument("--celebrate", choices=sorted(ALLOWED_CELEBRATE), default="confetti_hop")
    parser.add_argument("--burst", choices=sorted(ALLOWED_BURST), default="voxels")
    parser.add_argument("--done-badge", choices=sorted(ALLOWED_DONE_BADGE), default="check_orb")
    parser.add_argument("--aura", choices=sorted(ALLOWED_AURA), default="adaptive")
    parser.add_argument("--spring-omega", type=float, default=24.0, help="Spring stiffness 8..48")
    parser.add_argument("--output", "-o", type=Path, required=True, help="Output .skin.json or .dcc-mcp/cua-skin.json path")
    args = parser.parse_args()

    base = json.loads(json.dumps(TEMPLATES[args.template]))
    palette = base["palette"]
    palette.setdefault(
        "swarm_palette",
        ["#0A74DA", "#16B9E6", "#149C9C", "#38BDF8", "#6366F1", "#10B981", "#F43F5E", "#F59E0B"],
    )
    if args.primary:
        palette["primary"] = args.primary
    if args.secondary:
        palette["secondary"] = args.secondary
    if args.accent:
        palette["accent"] = args.accent

    pack: dict[str, Any] = {
        "schema": "dcc-cua.skin.v1",
        "id": args.id,
        "name": args.name,
        "author": args.author,
        "version": "1.0.0",
        "body_shape": "custom_sprite" if args.from_image else base["body_shape"],
        "palette": palette,
        "geometry": base["geometry"],
        "particles": base["particles"],
        "swarm_split": {
            "mother_radius": 24.0,
            "sub_agent_radius": 18.5,
            "inherit_body_shape": True,
        },
        "motion": {
            "idle_animation": args.idle,
            "celebrate_animation": args.celebrate,
            "hover_amp": 1.0,
            "hop_height": 1.0,
            "gaze_strength": 1.0,
            "gaze_ticks": True,
            "eye_catchlight": True,
            "focused_brows": True,
            "blink_interval_secs": 3.6,
            "spring_omega": args.spring_omega,
            "pulse_pop_scale": 0.11,
        },
        "effects": {
            "click_burst": args.burst,
            "celebrate_count": 6,
            "done_badge": args.done_badge,
            "aura_style": args.aura,
            "show_label_pill": True,
        },
    }

    if args.from_image:
        sprites: dict[str, Any] = {
            "idle": encode_png_as_data_uri(args.from_image, args.sprite_max_dim),
            "flip_with_gaze": not args.no_flip_gaze,
            "accent_ring": not args.no_accent_ring,
            "scale": args.sprite_scale,
        }
        for slot, opt_path in (
            ("work", args.work_image),
            ("look", args.look_image),
            ("happy", args.happy_image),
            ("warn", args.warn_image),
        ):
            if opt_path is not None:
                sprites[slot] = encode_png_as_data_uri(opt_path, args.sprite_max_dim)
        pack["sprites"] = sprites
        pack["particles"] = {"kind": "none", "count": 0, "orbit_speed": 0.0}

    errors, warnings = validate_skin_dict(pack, base_dir=args.output.parent)
    if errors:
        print("[FAIL] Generated skin failed validation:", file=sys.stderr)
        for err in errors:
            print(f"  - ERROR: {err}", file=sys.stderr)
        return 1

    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(json.dumps(pack, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    print(f"[OK] Wrote {args.output} (id={pack['id']}, shape={pack['body_shape']})")
    for w in warnings:
        print(f"  - WARN: {w}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
