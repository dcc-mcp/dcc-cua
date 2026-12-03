"""Replay real DCC showcase PNG sequences from c118a821-c948-4ce0-8266-352c8c6747a5
to quantify Baseline vs PR-1..6 efficiency gains across Blender, Maya, Houdini,
3ds Max, and Chrome.
"""

from __future__ import annotations

import json
from pathlib import Path
import sys
from typing import Any, Dict, List

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "skills/cua-cli/scripts"))
sys.path.insert(0, str(ROOT / "examples"))

from lumine_vlm_sidecar_loop import frame_digest  # noqa: E402
from sash_context import RecentObservation, SashObservationContext  # noqa: E402

SHOWCASE_ROOT = Path(
    r"C:\Users\hallong\.gemini\antigravity\brain\c118a821-c948-4ce0-8266-352c8c6747a5\scratch\showcases"
)

SCENARIOS = [
    ("B1_Blender", "blender_v2/frames"),
    ("B2_Maya", "maya/frames"),
    ("B3_Houdini", "houdini_v4/frames"),
    ("B4_3dsMax", "3dsmax_v4/frames"),
    ("B5_Chrome", "browser_v4/frames"),
]


def replay_scenario(name: str, frames_dir: Path, *, stages: int = 5) -> Dict[str, Any]:
    pngs = sorted(frames_dir.glob("*.png"))
    if not pngs:
        raise FileNotFoundError(f"No PNG frames found in {frames_dir}")

    sash = SashObservationContext(max_episodic=15, max_recent=8)
    baseline_total_bytes = 0
    baseline_cumulative_ctx_bytes = 0
    sash_cumulative_ctx_bytes = 0
    mcp_pretty_bytes = 0
    mcp_compact_bytes = 0
    total_steps = 0
    skipped_dirty = 0
    last_digest = None

    # Replay `stages` verified milestones, each traversing the real captured PNGs
    # (plus 1 unchanged poll frame per stage to exercise dirty-frame skip).
    for stage in range(1, stages + 1):
        stage_frames: List[Path] = list(pngs) + [pngs[-1]]
        for frame_path in stage_frames:
            total_steps += 1
            raw = frame_path.read_bytes()
            size = len(raw)
            obs_id = f"{name}-s{stage}-step{total_steps}"

            # Baseline: every step appends full frame to unbounded context & emits pretty MCP JSON.
            baseline_total_bytes += size
            baseline_cumulative_ctx_bytes += baseline_total_bytes
            receipt = {
                "type": "action_completed",
                "status": "succeeded",
                "observation_id": obs_id,
                "target": {"app": name, "step": total_steps},
                "metrics": {"image_bytes": size, "stage": stage},
            }
            mcp_pretty_bytes += len(json.dumps(receipt, indent=2).encode("utf-8"))
            mcp_compact_bytes += len(json.dumps(receipt, separators=(",", ":")).encode("utf-8"))

            # Optimized (PR-1 + PR-4 + PR-6): dirty-frame skip + SASH sawtooth compaction.
            digest = frame_digest(raw)
            if digest == last_digest:
                skipped_dirty += 1
                sash_cumulative_ctx_bytes += sash.metrics()["active_image_bytes"]
                continue
            last_digest = digest

            sash.record_recent(
                RecentObservation(
                    step=total_steps,
                    action="drag" if "Maya" in name or "Blender" in name else "click",
                    observation_id=obs_id,
                    image_path=str(frame_path),
                    image_bytes=size,
                    verified=True,
                )
            )
            sash_cumulative_ctx_bytes += sash.metrics()["active_image_bytes"]

        # End of stage: verified milestone -> Sawtooth flush of intermediate recent frames.
        anchor = pngs[-1]
        sash.commit_milestone(
            f"{name}-m{stage}",
            batch_id=f"{name}-b{stage}",
            observation_id=f"{name}-s{stage}-step{total_steps}",
            summary=f"Verified stage {stage} in {name}",
            verified_facts={"stage": stage, "frames_processed": len(pngs)},
            anchor_image_path=str(anchor),
            anchor_image_bytes=anchor.stat().st_size,
        )

    m = sash.metrics()
    # Local input wait comparison (PR-2): baseline 300ms (180ms glide + 120ms settle)
    # vs PR-2 default 80ms (60ms glide + 20ms settle), and PR-3 6-step chunking (6x fewer round-trips).
    baseline_local_wait_ms = total_steps * 300
    pr2_local_wait_ms = (total_steps - skipped_dirty) * 80
    baseline_llm_turns = total_steps
    pr3_llm_turns = stages  # 1 chunked decision per verified stage

    return {
        "scenario": name,
        "real_pngs_per_stage": len(pngs),
        "total_steps": total_steps,
        "baseline": {
            "final_active_frames": total_steps,
            "final_active_mb": round(baseline_total_bytes / (1024 * 1024), 2),
            "cumulative_ctx_mb": round(baseline_cumulative_ctx_bytes / (1024 * 1024), 2),
            "local_input_wait_ms": baseline_local_wait_ms,
            "llm_turns": baseline_llm_turns,
            "mcp_text_bytes": mcp_pretty_bytes,
        },
        "optimized_pr1_to_pr6": {
            "final_active_frames": m["active_frame_count"],
            "final_active_mb": round(m["active_image_bytes"] / (1024 * 1024), 2),
            "cumulative_ctx_mb": round(sash_cumulative_ctx_bytes / (1024 * 1024), 2),
            "skipped_dirty_frames": skipped_dirty,
            "local_input_wait_ms": pr2_local_wait_ms,
            "llm_turns": pr3_llm_turns,
            "mcp_text_bytes": mcp_compact_bytes,
        },
        "reductions": {
            "final_ctx_image_mb_pct": round((1 - m["active_image_bytes"] / baseline_total_bytes) * 100, 1),
            "cumulative_ctx_mb_pct": round((1 - sash_cumulative_ctx_bytes / baseline_cumulative_ctx_bytes) * 100, 1),
            "local_input_wait_pct": round((1 - pr2_local_wait_ms / baseline_local_wait_ms) * 100, 1),
            "llm_turns_pct": round((1 - pr3_llm_turns / baseline_llm_turns) * 100, 1),
            "mcp_text_bytes_pct": round((1 - mcp_compact_bytes / mcp_pretty_bytes) * 100, 1),
        },
    }


def main() -> int:
    results = []
    for name, rel in SCENARIOS:
        results.append(replay_scenario(name, SHOWCASE_ROOT / rel))
    print(json.dumps(results, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
