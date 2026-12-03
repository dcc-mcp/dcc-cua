"""Unit tests for the Windows DCC-CUA + WSL2/Linux VLM sidecar loop PoC."""
import json
from pathlib import Path
import sys
import unittest

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "examples"))
sys.path.insert(0, str(ROOT / "skills/cua-cli/scripts"))

from lumine_vlm_sidecar_loop import (
    parse_and_validate_action_chunk,
    run_visual_servo_loop,
)
from sash_context import SashObservationContext


class LumineSidecarLoopTests(unittest.TestCase):
    def test_dirty_frame_skip_and_sash_compaction_in_visual_servo_loop(self):
        # Steps 2 and 5 repeat the previous frame bytes and should be skipped cleanly.
        frames = [
            b"frame-1",
            b"frame-1",  # unchanged -> skip
            b"frame-2",
            b"frame-3",
            b"frame-3",  # unchanged -> skip
            b"frame-4",
        ]

        def capture(step):
            return {
                "observation_id": f"obs-{step}",
                "image_path": f"frames/{step}.png",
                "image_bytes": frames[step - 1],
            }

        def infer(_raw, obs_id):
            return json.dumps({
                "mode": "trajectory",
                "observation_id": obs_id,
                "slices": [{"duration_ms": 33, "dx": 10, "dy": 0, "held_keys": ["ALT"], "mouse_buttons": ["middle"]}] * 6,
            })

        dispatched = []

        def dispatch(chunk):
            dispatched.append(chunk)
            return {"status": "succeeded"}

        ctx = SashObservationContext(max_episodic=10, max_recent=8)
        result = run_visual_servo_loop(
            capture_frame=capture,
            infer_action=infer,
            dispatch_chunk=dispatch,
            max_steps=6,
            milestone_every=2,
            sash_context=ctx,
        )
        self.assertEqual(result["dispatched_chunks"], 4)
        self.assertEqual(result["skipped_unchanged_frames"], 2)
        self.assertEqual(len(dispatched), 4)
        self.assertEqual(ctx.metrics()["sawtooth_resets"], 2)
        self.assertEqual(ctx.metrics()["recent_count"], 0)
        self.assertEqual(ctx.metrics()["episodic_count"], 2)

    def test_stale_observation_id_from_vlm_is_rejected_fail_closed(self):
        with self.assertRaisesRegex(ValueError, "stale observation_id"):
            parse_and_validate_action_chunk(
                json.dumps({"mode": "sequence", "observation_id": "old-obs", "steps": [{"action": "click"}]}),
                expected_observation_id="fresh-obs",
            )


if __name__ == "__main__":
    unittest.main()
