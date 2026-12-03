"""Reference Windows DCC-CUA + WSL2/Linux OpenAI-compatible VLM sidecar loop.

Demonstrates the full Lumine2-inspired architecture on top of DCC-CUA:
1. Explicit pre-flight health check against the VLM server (`GET /health`) without
   silent fallback.
2. Fast dirty-frame skip using RGB digest before calling the VLM.
3. Single-frame delta submission to an OpenAI-compatible `/v1/chat/completions`
   endpoint (Lumine2 Server, vLLM, SGLang, etc.) with constrained action-chunk
   parsing and local fail-closed validation.
4. SASH two-timescale observation context (`SashObservationContext`) with sawtooth
   compaction on verified milestones and fail-closed evidence preservation on errors.
"""

from __future__ import annotations

import base64
import hashlib
import json
from pathlib import Path
import sys
from typing import Any, Callable, Dict, Optional
import urllib.request

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "skills/cua-cli/scripts"))
from action_sequence import timed_trajectory_chunk  # noqa: E402
from sash_context import RecentObservation, SashObservationContext  # noqa: E402


def check_sidecar_health(base_url: str, *, timeout_secs: float = 5.0) -> Dict[str, Any]:
    """Explicitly verify that the WSL2/Linux VLM sidecar is healthy and warmed up."""
    url = base_url.rstrip("/") + "/health"
    req = urllib.request.Request(url, method="GET")
    with urllib.request.urlopen(req, timeout=timeout_secs) as resp:
        payload = json.loads(resp.read().decode("utf-8"))
    if payload.get("status") != "ok":
        raise RuntimeError(f"VLM sidecar is not ready: {payload!r}")
    return payload


def frame_digest(image_bytes: bytes) -> str:
    """Fast content digest used to skip unchanged frames in visual-servo loops."""
    return hashlib.blake2b(image_bytes, digest_size=16).hexdigest()


def parse_and_validate_action_chunk(raw_content: str, expected_observation_id: str) -> Dict[str, Any]:
    """Parse a VLM action chunk JSON reply and enforce DCC-CUA safety bounds."""
    data = json.loads(raw_content)
    if not isinstance(data, dict):
        raise ValueError("action chunk must be a JSON object")
    mode = data.get("mode")
    obs_id = data.get("observation_id") or expected_observation_id
    if obs_id != expected_observation_id:
        raise ValueError(f"stale observation_id in model reply: {obs_id!r} != {expected_observation_id!r}")
    if mode == "trajectory":
        return timed_trajectory_chunk(
            obs_id,
            data.get("slices", []),
            capture_final=bool(data.get("capture_final", True)),
        )
    if mode == "sequence":
        steps = data.get("steps")
        if not isinstance(steps, list) or not 1 <= len(steps) <= 16:
            raise ValueError("sequence mode requires 1..=16 steps")
        return {
            "mode": "sequence",
            "observation_id": obs_id,
            "steps": steps,
            "fence_check_before_step": True,
            "capture_final": bool(data.get("capture_final", True)),
        }
    raise ValueError(f"unsupported action chunk mode: {mode!r}")


def query_vlm_sidecar(
    base_url: str,
    *,
    system_prompt: str,
    image_bytes: bytes,
    mime_type: str = "image/png",
    max_tokens: int = 256,
    action_only: bool = False,
    timeout_secs: float = 15.0,
) -> str:
    """Send only the system prompt and current frame to an OpenAI-compatible VLM server."""
    b64 = base64.b64encode(image_bytes).decode("ascii")
    body: Dict[str, Any] = {
        "messages": [
            {"role": "system", "content": system_prompt},
            {
                "role": "user",
                "content": [
                    {"type": "image_url", "image_url": {"url": f"data:{mime_type};base64,{b64}"}}
                ],
            },
        ],
        "max_tokens": max_tokens,
        "action_only": action_only,
    }
    req = urllib.request.Request(
        base_url.rstrip("/") + "/v1/chat/completions",
        data=json.dumps(body).encode("utf-8"),
        headers={"Content-Type": "application/json"},
        method="POST",
    )
    with urllib.request.urlopen(req, timeout=timeout_secs) as resp:
        parsed = json.loads(resp.read().decode("utf-8"))
    return parsed["choices"][0]["message"]["content"]


def run_visual_servo_loop(
    *,
    capture_frame: Callable[[int], Dict[str, Any]],
    infer_action: Callable[[bytes, str], str],
    dispatch_chunk: Callable[[Dict[str, Any]], Dict[str, Any]],
    max_steps: int = 12,
    milestone_every: int = 4,
    skip_unchanged_frames: bool = True,
    sash_context: Optional[SashObservationContext] = None,
) -> Dict[str, Any]:
    """Run a bounded visual-servoing loop with dirty-frame skip and SASH compaction."""
    ctx = sash_context if sash_context is not None else SashObservationContext()
    last_digest: Optional[str] = None
    skipped_frames = 0
    dispatched_chunks = 0

    for step in range(1, max_steps + 1):
        frame = capture_frame(step)
        obs_id = frame["observation_id"]
        raw_bytes = frame["image_bytes"]
        image_path = frame.get("image_path")

        digest = frame_digest(raw_bytes)
        if skip_unchanged_frames and last_digest == digest:
            skipped_frames += 1
            continue
        last_digest = digest

        ctx.record_recent(
            RecentObservation(
                step=step,
                action="observe",
                observation_id=obs_id,
                image_path=image_path,
                image_bytes=len(raw_bytes),
                verified=False,
            )
        )
        try:
            raw_reply = infer_action(raw_bytes, obs_id)
            chunk = parse_and_validate_action_chunk(raw_reply, obs_id)
            receipt = dispatch_chunk(chunk)
            dispatched_chunks += 1
            if receipt.get("status") != "succeeded":
                raise RuntimeError(f"dispatch did not succeed: {receipt!r}")
        except Exception as exc:
            ctx.mark_blocked(str(exc) or type(exc).__name__)
            raise

        if dispatched_chunks % milestone_every == 0:
            batch_num = dispatched_chunks // milestone_every
            ctx.commit_milestone(
                f"servo-milestone-{batch_num}",
                batch_id=f"servo-batch-{batch_num}",
                observation_id=obs_id,
                summary=f"Verified visual-servo stage {batch_num}",
                verified_facts={"dispatched_chunks": dispatched_chunks, "step": step},
                anchor_image_path=image_path,
                anchor_image_bytes=len(raw_bytes),
            )

    return {
        "dispatched_chunks": dispatched_chunks,
        "skipped_unchanged_frames": skipped_frames,
        "sash_metrics": ctx.metrics(),
    }
