"""Unit tests for SASH two-timescale observation compaction and window_sequence integration."""
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "skills/cua-cli/scripts"))
from action_sequence import WindowReadback, window_sequence
from sash_context import EpisodicMilestone, RecentObservation, SashObservationContext


class SashObservationContextTests(unittest.TestCase):
    def test_sawtooth_reset_flushes_recent_frames_on_verified_milestone(self):
        ctx = SashObservationContext(max_episodic=15, max_recent=8)
        for step in range(1, 6):
            ctx.record_recent(RecentObservation(
                step=step,
                action="drag",
                observation_id=f"obs-{step}",
                image_path=f"frames/step_{step}.png",
                image_bytes=1_000_000,
                verified=True,
            ))

        self.assertEqual(len(ctx.recent_observations), 5)
        self.assertEqual(ctx.metrics()["active_frame_count"], 5)
        self.assertEqual(ctx.metrics()["active_image_bytes"], 5_000_000)

        milestone = ctx.commit_milestone(
            "m-subd",
            batch_id="batch-1",
            observation_id="obs-5",
            summary="Applied SubD level 3 and verified viewport mesh",
            verified_facts={"subd_level": 3},
            anchor_image_path="frames/step_5.png",
            anchor_image_bytes=200_000,
        )
        self.assertIsInstance(milestone, EpisodicMilestone)
        self.assertEqual(milestone.compacted_recent_count, 5)
        self.assertEqual(milestone.compacted_recent_bytes, 5_000_000)
        self.assertEqual(len(ctx.recent_observations), 0)
        self.assertEqual(len(ctx.episodic_milestones), 1)

        metrics = ctx.metrics()
        self.assertEqual(metrics["sawtooth_resets"], 1)
        self.assertEqual(metrics["active_frame_count"], 1)
        self.assertEqual(metrics["active_image_bytes"], 200_000)
        self.assertEqual(metrics["saved_frame_count"], 4)
        self.assertEqual(metrics["saved_image_bytes"], 4_800_000)
        self.assertGreaterEqual(metrics["image_byte_reduction_ratio"], 0.9)

    def test_sliding_eviction_bounds_both_recent_and_episodic_windows(self):
        ctx = SashObservationContext(max_episodic=3, max_recent=2)
        for step in range(1, 6):
            ctx.record_recent(RecentObservation(
                step=step,
                action="move",
                observation_id=f"obs-{step}",
                image_path=f"f/{step}.png",
                image_bytes=100_000,
            ))
        self.assertEqual([obs.observation_id for obs in ctx.recent_observations], ["obs-4", "obs-5"])
        self.assertEqual(ctx.metrics()["slid_recent_frames"], 3)
        self.assertEqual(ctx.metrics()["slid_recent_bytes"], 300_000)

        for idx in range(1, 6):
            ctx.record_recent(RecentObservation(
                step=10 + idx,
                action="click",
                observation_id=f"m-obs-{idx}",
                image_path=f"m/{idx}.png",
                image_bytes=100_000,
            ))
            ctx.commit_milestone(
                f"m-{idx}",
                batch_id=f"b-{idx}",
                observation_id=f"m-obs-{idx}",
                summary=f"Milestone {idx}",
                anchor_image_path=f"m/{idx}.png",
                anchor_image_bytes=50_000,
            )

        self.assertEqual([m.milestone_id for m in ctx.episodic_milestones], ["m-3", "m-4", "m-5"])
        self.assertEqual(ctx.metrics()["evicted_episodic_count"], 2)
        self.assertEqual(ctx.metrics()["evicted_episodic_bytes"], 100_000)

    def test_fail_closed_block_preserves_recent_observations_and_rejects_commit(self):
        ctx = SashObservationContext(max_episodic=5, max_recent=4)
        ctx.record_recent(RecentObservation(
            step=1,
            action="click",
            observation_id="obs-1",
            image_path="frames/1.png",
            image_bytes=500_000,
        ))
        ctx.mark_blocked("verification_failed: dialog remained open")
        self.assertEqual(len(ctx.recent_observations), 1)
        self.assertEqual(ctx.blocked_reason, "verification_failed: dialog remained open")

        with self.assertRaisesRegex(RuntimeError, "blocked"):
            ctx.commit_milestone(
                "m-bad",
                batch_id="b-bad",
                observation_id="obs-1",
                summary="Should not commit while blocked",
            )
        self.assertEqual(len(ctx.recent_observations), 1)

        ctx.clear_blocked()
        ctx.commit_milestone(
            "m-ok",
            batch_id="b-ok",
            observation_id="obs-1",
            summary="Recovered after reconciliation",
        )
        self.assertEqual(len(ctx.recent_observations), 0)

    def test_json_roundtrip_preserves_state_and_telemetry(self):
        ctx = SashObservationContext(max_episodic=10, max_recent=4)
        ctx.record_recent(RecentObservation(
            step=1, action="click", observation_id="o-1", image_path="a.png", image_bytes=250_000
        ))
        ctx.commit_milestone(
            "m-1",
            batch_id="b-1",
            observation_id="o-1",
            summary="Done",
            verified_facts={"ok": True},
            anchor_image_path="a.png",
            anchor_image_bytes=50_000,
        )
        ctx.record_recent(RecentObservation(
            step=2, action="type", observation_id="o-2", image_path="b.png", image_bytes=300_000
        ))
        restored = SashObservationContext.from_json(ctx.to_json())
        self.assertEqual(restored.render_context(), ctx.render_context())
        self.assertEqual(restored.to_dict(), ctx.to_dict())

    def test_long_dcc_workflow_compaction_reduces_active_image_budget_over_70_percent(self):
        """Simulate a 30-step (5 batches x 6 steps) DCC workflow comparing SASH vs unbounded history."""
        ctx = SashObservationContext(max_episodic=15, max_recent=8)
        step = 0
        for batch_idx in range(1, 6):
            for _ in range(6):
                step += 1
                ctx.record_recent(RecentObservation(
                    step=step,
                    action="drag",
                    observation_id=f"obs-{step}",
                    image_path=f"frames/{step:03d}.png",
                    image_bytes=1_500_000,
                    verified=True,
                ))
            ctx.commit_milestone(
                f"milestone-{batch_idx}",
                batch_id=f"batch-{batch_idx}",
                observation_id=f"obs-{step}",
                summary=f"Completed DCC stage {batch_idx}",
                anchor_image_path=f"frames/{step:03d}.png",
                anchor_image_bytes=200_000,
            )

        metrics = ctx.metrics()
        self.assertEqual(metrics["total_observations_recorded"], 30)
        self.assertEqual(metrics["active_frame_count"], 5)
        self.assertEqual(metrics["peak_active_frames"], 10)  # 4 prior anchors + 6 recent before 5th flush
        self.assertGreaterEqual(metrics["image_byte_reduction_ratio"], 0.95)


class WindowSequenceSashIntegrationTests(unittest.TestCase):
    def _snap(self, obs_id, img_bytes=1_000_000):
        return {
            "observation_id": obs_id,
            "image_path": f"frames/{obs_id}.png",
            "image_bytes": img_bytes,
            "observation": {"process_id": 100, "window_handle": 200},
        }

    def test_window_sequence_records_recent_and_commits_milestone_on_success(self):
        ctx = SashObservationContext(max_episodic=15, max_recent=8)
        counter = [0]

        def call(method, params):
            self.assertEqual(method, "execute_action")
            counter[0] += 1
            return {"status": "succeeded", "post_snapshot": self._snap(f"obs-{counter[0]}")}

        journal = []
        final = window_sequence(
            call,
            (100, 200),
            self._snap("obs-0"),
            [{"action": "click"}, {"action": "drag"}, {"action": "click"}],
            journal,
            verify=lambda step, receipt: WindowReadback("ok", receipt["post_snapshot"]),
            capture_final=True,
            sash_context=ctx,
            milestone_id="m-blender-bevel",
            milestone_summary="Applied bevel modifier in Blender",
        )
        self.assertEqual(final["observation_id"], "obs-3")
        self.assertEqual(len(ctx.recent_observations), 0)
        self.assertEqual(len(ctx.episodic_milestones), 1)
        self.assertEqual(ctx.episodic_milestones[0].milestone_id, "m-blender-bevel")
        self.assertEqual(ctx.episodic_milestones[0].compacted_recent_count, 3)

    def test_window_sequence_preserves_recent_observations_when_step_fails(self):
        ctx = SashObservationContext(max_episodic=15, max_recent=8)
        calls = [0]

        def call(method, params):
            calls[0] += 1
            if calls[0] == 1:
                return {"status": "succeeded", "post_snapshot": self._snap("obs-1")}
            raise RuntimeError("foreground_activation_refused")

        journal = []
        with self.assertRaisesRegex(RuntimeError, "foreground_activation_refused"):
            window_sequence(
                call,
                (100, 200),
                self._snap("obs-0"),
                [{"action": "click"}, {"action": "drag"}],
                journal,
                capture_final=True,
                sash_context=ctx,
                milestone_id="m-should-not-commit",
            )
        self.assertEqual(len(ctx.episodic_milestones), 0)
        self.assertEqual(len(ctx.recent_observations), 1)
        self.assertEqual(ctx.recent_observations[0].observation_id, "obs-1")
        self.assertIn("foreground_activation_refused", ctx.blocked_reason)


if __name__ == "__main__":
    unittest.main()
