"""Exercise the coordinator without a DCC connection or UI."""

from dataclasses import replace
import json
import os
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "skills/cua-cli/scripts"))
from checkpoint_plan import (Action, Batch, Binding, CheckpointBlocked, CheckpointError,
                             Plan, Proof, Readback, run_plan)


BINDING = Binding(42, 123, "app-instance-1:shared-scene-1")
KEY_IDS = ("box.create", "light.create", "box.move")
PLAN = Plan("scene-edit", BINDING, ("scene", "box", "light"), (
    Batch("prepare", (Action("prepare", "scene", {"operation": "prepare"}),)),
    Batch("keys", (
        Action("box.create", "box", {"keys": ["B"]}),
        Action("light.create", "light", {"keys": ["L"]}),
        Action("box.move", "box", {"keys": ["G"]}),
    )),
    Batch("finish", (Action("finish", "scene", {"operation": "finish"}),)),
))


def app_report(binding, actions, committed):
    return Readback(binding, {
        action.id: Proof("applied" if action.id in committed else "not_applied",
                         {"app_action_id": action.id, "committed": action.id in committed})
        for action in actions
    })


def crash_before_journal_commit(path):
    import checkpoint_plan

    app_path = path.with_suffix(".app.json")
    committed = set()
    durable_replace = checkpoint_plan._durable_replace

    def replace_or_crash(source, destination):
        staged = json.loads(source.read_text(encoding="utf-8"))
        if staged["entries"].get("light.create", {}).get("status") == "verified":
            os._exit(73)
        durable_replace(source, destination)

    def dispatch(binding, _batch, actions):
        committed.update(action.id for action in actions)
        with app_path.open("w", encoding="utf-8") as stream:
            json.dump(sorted(committed), stream)
            stream.flush()
            os.fsync(stream.fileno())
        return app_report(binding, actions, committed)

    with patch.object(checkpoint_plan, "_durable_replace", replace_or_crash):
        run_plan(PLAN, path, dispatch=dispatch,
                 readback=lambda binding, actions: app_report(binding, actions, committed))


class CheckpointPlanTests(unittest.TestCase):
    def setUp(self):
        directory = TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.path = Path(directory.name) / "checkpoint.json"
        self.committed = set()
        self.dispatched = []
        self.observed = []

    def readback(self, binding, actions):
        self.assertEqual(binding, BINDING)
        self.observed.append(tuple(action.id for action in actions))
        return app_report(binding, actions, self.committed)

    def dispatch(self, binding, batch, actions):
        self.assertEqual(binding, BINDING)
        ids = tuple(action.id for action in actions)
        journal = self.journal()
        self.assertTrue(all(journal["entries"][action_id]["status"] == "in_flight" for action_id in ids))
        self.assertFalse(self.committed.intersection(ids), "a committed action was dispatched again")
        self.dispatched.append((batch, ids))
        self.committed.update(ids)
        return app_report(binding, actions, self.committed)

    def journal(self):
        return json.loads(self.path.read_text(encoding="utf-8"))

    def run_checkpoint(self, *, dispatch=None, readback=None, plan=PLAN):
        return run_plan(plan, self.path, dispatch=dispatch or self.dispatch,
                        readback=readback or self.readback)

    def child(self, code):
        return subprocess.run([sys.executable, "-B", "-c", code, str(self.path)],
                              cwd=ROOT, capture_output=True, text=True, timeout=15)

    def test_coalesces_lanes_and_rechecks_verified_history_without_dispatch(self):
        journal = self.run_checkpoint()
        self.assertEqual(self.dispatched, [("prepare", ("prepare",)), ("keys", KEY_IDS), ("finish", ("finish",))])
        self.assertEqual(journal, self.journal())
        self.assertEqual(journal["entries"]["light.create"], {
            "status": "verified", "evidence": {"app_action_id": "light.create", "committed": True},
        })
        self.dispatched.clear()
        self.assertEqual(self.run_checkpoint(), journal)
        self.assertEqual(self.dispatched, [])
        all_ids = ("prepare", *KEY_IDS, "finish")
        self.assertEqual(self.observed, [(), all_ids, all_ids])

    def test_process_crash_after_app_commit_recovers_without_replaying(self):
        child = self.child("""
from scripts.test_checkpoint_plan import crash_before_journal_commit
from pathlib import Path
import sys
crash_before_journal_commit(Path(sys.argv[1]))
""")
        self.assertEqual(child.returncode, 73, child.stderr)
        entries = self.journal()["entries"]
        self.assertEqual(entries["prepare"]["status"], "verified")
        self.assertEqual([entries[action_id]["status"] for action_id in KEY_IDS], ["in_flight"] * 3)
        self.committed = set(json.loads(self.path.with_suffix(".app.json").read_text(encoding="utf-8")))
        self.assertEqual(self.committed, {"prepare", *KEY_IDS})
        self.run_checkpoint()
        self.assertEqual(self.dispatched, [("finish", ("finish",))])
        self.assertEqual(self.observed, [("prepare", *KEY_IDS), ("prepare", *KEY_IDS, "finish")])

    def test_partial_dispatch_stops_and_retries_only_proven_absent_members(self):
        def partial(binding, batch, actions):
            if batch != "keys":
                return self.dispatch(binding, batch, actions)
            self.committed.add("box.create")
            report = app_report(binding, actions, self.committed)
            report.proofs["light.create"] = Proof("unknown")
            return report

        def still_delivering(binding, actions):
            report = self.readback(binding, actions)
            report.proofs["light.create"] = Proof("in_flight")
            return report

        with self.assertRaisesRegex(CheckpointBlocked, "did not verify"):
            self.run_checkpoint(dispatch=partial)
        self.assertEqual(self.dispatched, [("prepare", ("prepare",))])
        entries = self.journal()["entries"]
        self.assertEqual([entries[action_id]["status"] for action_id in KEY_IDS],
                         ["verified", "unknown", "not_applied"])
        with self.assertRaisesRegex(CheckpointBlocked, "unresolved app effects"):
            self.run_checkpoint(readback=still_delivering)
        self.assertEqual(self.dispatched, [("prepare", ("prepare",))])
        self.run_checkpoint()
        self.assertEqual(self.dispatched[1:], [("keys", ("light.create", "box.move")), ("finish", ("finish",))])

    def test_dispatch_exception_leaves_all_attempted_members_in_flight(self):
        def interrupted(binding, batch, actions):
            if batch == "keys":
                self.committed.add("box.create")
                raise TimeoutError("delivery completion lost")
            return self.dispatch(binding, batch, actions)

        with self.assertRaisesRegex(TimeoutError, "delivery completion lost"):
            self.run_checkpoint(dispatch=interrupted)
        self.assertEqual(set(self.journal()["entries"]), {"prepare", *KEY_IDS})
        self.assertEqual([self.journal()["entries"][action_id]["status"] for action_id in KEY_IDS],
                         ["in_flight"] * 3)
        self.run_checkpoint()
        self.assertEqual(self.dispatched[1:], [("keys", ("light.create", "box.move")), ("finish", ("finish",))])

    def test_unresolved_attempt_blocks_the_batch_and_later_work(self):
        with self.assertRaises(TimeoutError):
            self.run_checkpoint(dispatch=self.timeout)

        for status in ("unknown", "in_flight"):
            with self.subTest(status=status):
                with self.assertRaisesRegex(CheckpointBlocked, "unresolved app effects"):
                    self.run_checkpoint(readback=lambda binding, actions: Readback(
                        binding, {action.id: Proof(status) for action in actions}))
                self.assertEqual(self.dispatched, [])
                self.assertEqual(self.journal()["entries"]["prepare"]["status"], status)

    def test_retry_cannot_reorder_a_lane(self):
        def out_of_order(binding, batch, actions):
            if batch == "keys":
                self.committed.add("box.move")
                return app_report(binding, actions, self.committed)
            return self.dispatch(binding, batch, actions)

        with self.assertRaisesRegex(CheckpointBlocked, "did not verify"):
            self.run_checkpoint(dispatch=out_of_order)
        with self.assertRaisesRegex(CheckpointBlocked, "reorder lane 'box'"):
            self.run_checkpoint()
        self.assertEqual(self.dispatched, [("prepare", ("prepare",))])

    def test_verified_history_must_still_have_positive_proof(self):
        original = self.run_checkpoint()
        self.committed.remove("light.create")
        self.dispatched.clear()
        with self.assertRaisesRegex(CheckpointBlocked, "verified history.*light.create"):
            self.run_checkpoint()
        self.assertEqual(self.journal(), original)
        self.assertEqual(self.dispatched, [])

    def test_final_readback_detects_a_later_batch_invalidating_history(self):
        def invalidate_earlier_effect(binding, batch, actions):
            report = self.dispatch(binding, batch, actions)
            if batch == "finish":
                self.committed.remove("prepare")
            return report

        with self.assertRaisesRegex(CheckpointBlocked, "verified history.*prepare"):
            self.run_checkpoint(dispatch=invalidate_earlier_effect)
        self.assertEqual(self.observed[-1], ("prepare", *KEY_IDS, "finish"))
        self.dispatched.clear()
        with self.assertRaisesRegex(CheckpointBlocked, "verified history.*prepare"):
            self.run_checkpoint()
        self.assertEqual(self.dispatched, [])

    def test_rejects_wrong_plan_target_and_document_before_callbacks(self):
        original = self.run_checkpoint()
        changed_action = replace(PLAN.batches[0].actions[0], payload={"operation": "other"})
        changed_batch = replace(PLAN.batches[0], actions=(changed_action,))
        for plan in (
            replace(PLAN, batches=(changed_batch, *PLAN.batches[1:])),
            replace(PLAN, batches=tuple(reversed(PLAN.batches))),
            replace(PLAN, binding=replace(BINDING, process_id=999)),
            replace(PLAN, binding=replace(BINDING, document_id="other-scene")),
        ):
            with self.subTest(plan=plan):
                with self.assertRaisesRegex(CheckpointError, "different plan, target or document"):
                    self.run_checkpoint(plan=plan, dispatch=self.unexpected, readback=self.unexpected)
        self.assertEqual(self.journal(), original)

    def test_rejects_live_binding_mismatch_before_dispatch_or_verification(self):
        changed = replace(BINDING, document_id="other-scene")
        with self.assertRaisesRegex(CheckpointBlocked, "target or document changed"):
            self.run_checkpoint(readback=lambda *_: Readback(changed, {}))
        self.assertFalse(self.path.exists())

        def wrong_target(binding, batch, actions):
            report = self.dispatch(binding, batch, actions)
            return replace(report, binding=replace(binding, window_handle=999))

        with self.assertRaisesRegex(CheckpointBlocked, "target or document changed"):
            self.run_checkpoint(dispatch=wrong_target)
        self.assertEqual(self.journal()["entries"]["prepare"]["status"], "in_flight")
        with self.assertRaisesRegex(CheckpointBlocked, "target or document changed"):
            self.run_checkpoint(readback=lambda *_: Readback(changed, {}))
        self.assertEqual(self.dispatched, [("prepare", ("prepare",))])

    def test_resume_rejects_missing_readback_and_unsupported_positive_proof(self):
        with self.assertRaises(TimeoutError):
            self.run_checkpoint(dispatch=self.timeout)
        for proofs in ({}, {"prepare": Proof("not_applied", {})}):
            with self.subTest(proofs=proofs):
                with self.assertRaises(CheckpointBlocked):
                    self.run_checkpoint(readback=lambda binding, _: Readback(binding, proofs))
        self.assertEqual(self.journal()["entries"]["prepare"]["status"], "in_flight")
        self.assertEqual(self.dispatched, [])

    def test_conflicting_writer_is_rejected_before_readback(self):
        def check_other_writer(binding, batch, actions):
            if batch == "prepare":
                child = self.child("""
from scripts.test_checkpoint_plan import PLAN
from checkpoint_plan import CheckpointBusy, run_plan
import sys

def unexpected(*_):
    raise AssertionError("competing coordinator reached app callbacks")

try:
    run_plan(PLAN, sys.argv[1], dispatch=unexpected, readback=unexpected)
except CheckpointBusy:
    sys.exit(0)
sys.exit(1)
""")
                self.assertEqual(child.returncode, 0, child.stderr)
            return self.dispatch(binding, batch, actions)

        self.run_checkpoint(dispatch=check_other_writer)
        self.assertEqual(self.dispatched, [("prepare", ("prepare",)), ("keys", KEY_IDS), ("finish", ("finish",))])

    def test_failed_checkpoint_write_prevents_dispatch(self):
        with patch("checkpoint_plan._durable_replace", side_effect=OSError("disk unavailable")):
            with self.assertRaisesRegex(OSError, "disk unavailable"):
                self.run_checkpoint(dispatch=self.unexpected)
        self.assertFalse(self.path.exists())

    def test_checkpoint_cannot_replace_another_coordinators_lock(self):
        for name in ("checkpoint.json.lock", "checkpoint.json.LOCK"):
            with self.subTest(name=name):
                path = self.path.with_name(name)
                with self.assertRaisesRegex(ValueError, "reserved for coordinator locks"):
                    run_plan(PLAN, path, dispatch=self.unexpected, readback=self.unexpected)
                self.assertFalse(path.exists())

    def test_invalid_history_cannot_skip_batch_members(self):
        journal = self.run_checkpoint()
        del journal["entries"]["light.create"]
        self.path.write_text(json.dumps(journal), encoding="utf-8")
        with self.assertRaisesRegex(CheckpointError, "inconsistent checkpoint history"):
            self.run_checkpoint(dispatch=self.unexpected, readback=self.unexpected)

    @staticmethod
    def timeout(*_):
        raise TimeoutError("delivery completion lost")

    def unexpected(self, *_):
        self.fail("coordinator invoked an unexpected app callback")
