"""Decision-driven program recovery and package consistency."""

import json
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
import unittest

ROOT = Path(__file__).resolve().parents[1]
SCRIPTS = ROOT / "skills/cua-cli/scripts"
BUNDLED = ROOT / "plugins/dcc-cua-computer-use/skills/dcc-backpack-modeling/scripts"
sys.path.insert(0, str(SCRIPTS))
from checkpoint_plan import (
    Action,
    AskPlanner,
    Batch,
    Binding,
    CheckpointBlocked,
    CheckpointError,
    Proof,
    Readback,
    run_program,
)
import checkpoint_plan


class ProgramTests(unittest.TestCase):
    def setUp(self):
        directory = TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        self.binding = Binding(100, 22, "scene-one")
        self.effects = {}
        self.calls = []
        self.decisions = []

    def observe(self, binding, actions):
        proofs = {
            a.id: Proof(
                self.effects.get(a.id, "not_applied"), {"document": binding.document_id}
            )
            for a in actions
        }
        return Readback(
            binding,
            proofs,
            {"parts": sorted(k for k, v in self.effects.items() if v == "applied")},
        )

    def dispatch(self, binding, batch_id, actions):
        self.calls.extend(a.id for a in actions)
        self.effects.update({a.id: "applied" for a in actions})
        return self.observe(binding, actions)

    def decide(self, state, completed):
        self.decisions.append(completed)
        if not completed:
            return Batch(
                "shells",
                tuple(
                    Action(k, "viewport", {"action": "key_sequence", "keys": ["E"]})
                    for k in ("left", "right")
                ),
            )
        if state["parts"] == ["left", "right"]:
            return Batch(
                "label",
                (Action("renamed", "viewport", {"action": "type", "text": "背包"}),),
            )
        return None

    def execute(self, decide=None, **changes):
        def state_after(state, applied):
            state["parts"] = sorted(
                set(state["parts"]) | {action.id for action in applied}
            )
            return state

        kwargs = dict(
            decide=decide or self.decide,
            dispatch=self.dispatch,
            readback=self.observe,
            state_after=state_after,
        )
        kwargs.update(changes)
        return run_program("bags", self.binding, ("viewport",), self.root, **kwargs)

    def test_code_selects_next_batch_from_fresh_state(self):
        result = self.execute()
        self.assertEqual(
            result, {"status": "completed", "completed_batches": ["shells", "label"]}
        )
        self.assertEqual(self.calls, ["left", "right", "renamed"])

    def test_interruption_keeps_generated_branch_and_skips_applied_edit(self):
        def partial(binding, batch_id, actions):
            self.dispatch(binding, batch_id, actions[:1])
            raise OSError("process stopped before delivery receipt")

        with self.assertRaises(OSError):
            self.execute(dispatch=partial)
        planned = (self.root / "program.json").read_bytes()
        self.effects["right"] = "in_flight"
        with self.assertRaises(CheckpointBlocked):
            self.execute()
        self.assertEqual(planned, (self.root / "program.json").read_bytes())
        self.assertEqual(self.calls, ["left"])
        self.effects.pop("right")
        self.assertEqual(self.execute()["status"], "completed")
        self.assertEqual(self.decisions, [(), ("shells",), ("shells", "label")])
        self.assertEqual(self.calls, ["left", "right", "renamed"])

    def test_pause_has_no_side_effect_and_returns_observed_state(self):
        result = self.execute(
            lambda state, completed: AskPlanner("Choose the visible numeric control")
        )
        self.assertEqual(
            (result["status"], result["state"]), ("decision_required", {"parts": []})
        )
        self.assertEqual(self.calls, [])
        self.assertEqual(self.execute()["status"], "completed")

    def test_missing_completed_checkpoint_and_wrong_binding_stop(self):
        self.execute()
        self.binding = Binding(101, 22, "scene-one")
        with self.assertRaises(CheckpointError):
            self.execute()
        self.binding = Binding(100, 22, "scene-one")
        (self.root / "batch-0000.json").unlink()
        with self.assertRaises(CheckpointError):
            self.execute()
        self.assertEqual(self.calls, ["left", "right", "renamed"])

    def test_does_not_dispatch_already_applied_first_step(self):
        self.effects["left"] = "applied"
        self.execute()
        self.assertEqual(self.calls, ["right", "renamed"])

    def test_budget_and_duplicate_ids_stop_before_new_dispatch(self):
        with self.assertRaises(CheckpointBlocked):
            self.execute(max_batches=1)
        first = tuple(self.calls)
        with self.assertRaises(ValueError):
            self.execute(
                lambda state, done: Batch("repeated", (Action("left", "viewport", {}),))
            )
        self.assertEqual(first, tuple(self.calls))

    def test_wrong_observation_binding_and_unknown_effect_stop(self):
        def wrong(binding, actions):
            return Readback(Binding(100, 22, "another-document"), {}, {})

        with self.assertRaises(CheckpointBlocked):
            self.execute(readback=wrong)
        self.effects["left"] = "unknown"
        with self.assertRaises(CheckpointBlocked):
            self.execute()
        self.assertEqual(self.calls, [])

    def test_installed_copy_matches_the_cli_skill(self):
        self.assertEqual(
            (SCRIPTS / "checkpoint_plan.py").read_bytes(),
            (BUNDLED / "checkpoint_plan.py").read_bytes(),
        )

    def test_reuses_post_batch_facts_for_next_decision(self):
        reads = []

        def inspect(binding, actions):
            reads.append(tuple(action.id for action in actions))
            return self.observe(binding, actions)

        self.execute(readback=inspect)
        self.assertEqual(
            reads,
            [
                (),
                ("left", "right"),
                ("left", "right"),
                ("left", "right"),
                ("left", "right", "renamed"),
                ("left", "right", "renamed"),
                ("left", "right", "renamed"),
            ],
        )

    def test_loss_of_confirmed_history_before_next_dispatch_stops_input(self):
        def change_scene(state, completed):
            choice = self.decide(state, completed)
            if completed:
                self.effects.pop("left")
            return choice

        with self.assertRaises(CheckpointBlocked):
            self.execute(decide=change_scene)
        self.assertEqual(self.calls, ["left", "right"])

    def test_orphan_checkpoint_stops_before_a_new_decision(self):
        self.execute()
        path = self.root / "program.json"
        program = json.loads(path.read_text(encoding="utf-8"))
        program.update(cursor=0, batches=[])
        path.write_text(json.dumps(program), encoding="utf-8")
        with self.assertRaises(CheckpointError):
            self.execute()
        self.assertEqual(self.calls, ["left", "right", "renamed"])

    def test_string_is_not_a_lane_sequence(self):
        with self.assertRaises(ValueError):
            run_program(
                "bags",
                self.binding,
                "one",
                self.root,
                decide=self.decide,
                dispatch=self.dispatch,
                readback=self.observe,
            )

    def test_changed_selection_blocks_first_dispatch_and_frozen_resume(self):
        selection = ["shell-one"]

        def readback(binding, actions):
            result = self.observe(binding, actions)
            return Readback(
                binding, result.proofs, dict(result.state, selection=selection[0])
            )

        def select_another(state, completed):
            selection[0] = "shell-two"
            return self.decide(state, completed)

        with self.assertRaisesRegex(CheckpointBlocked, "frozen decision"):
            self.execute(decide=select_another, readback=readback)
        with self.assertRaisesRegex(CheckpointBlocked, "frozen decision"):
            self.execute(readback=readback)
        self.assertEqual(self.calls, [])
        selection[0] = "shell-one"
        self.assertEqual(self.execute(readback=readback)["status"], "completed")

    def test_state_change_during_journaling_blocks_dispatch(self):
        reads = [0]
        changed = [False]

        def readback(binding, actions):
            reads[0] += 1
            result = self.observe(binding, actions)
            state = dict(result.state)
            if changed[0]:
                state["selection"] = "shell-two"
            return Readback(binding, result.proofs, state)

        original_save = checkpoint_plan._save
        saved = [False]

        def save_after_journaling(path, journal):
            original_save(path, journal)
            if path.name.startswith("batch-") and not saved[0]:
                saved[0] = True
                changed[0] = True

        self.addCleanup(setattr, checkpoint_plan, "_save", original_save)
        checkpoint_plan._save = save_after_journaling

        with self.assertRaisesRegex(CheckpointBlocked, "frozen decision|after journaling"):
            self.execute(readback=readback)
        self.assertEqual(self.calls, [])

    def test_post_dispatch_readback_replaces_applied_pre_dispatch_proof(self):
        self.effects["left"] = "applied"

        def lose_left(binding, batch_id, actions):
            report = self.dispatch(binding, batch_id, actions)
            del self.effects["left"]
            return report

        with self.assertRaises(CheckpointBlocked):
            self.execute(dispatch=lose_left)
        entries = json.loads((self.root / "batch-0000.json").read_text())["entries"]
        self.assertEqual(entries["left"]["status"], "not_applied")
        self.assertEqual(entries["right"]["status"], "verified")

    def test_unexplained_state_change_after_partial_delivery_blocks_suffix(self):
        def crash(binding, batch_id, actions):
            self.dispatch(binding, batch_id, actions[:1])
            raise OSError("interrupted")

        with self.assertRaises(OSError):
            self.execute(dispatch=crash)
        self.effects["unrelated-edit"] = "applied"
        with self.assertRaisesRegex(CheckpointBlocked, "frozen decision"):
            self.execute()
        self.assertEqual(self.calls, ["left"])

    def test_lost_confirmed_delivery_remains_blocked_on_resume(self):
        def lose_delivered_edit(binding, batch_id, actions):
            report = self.dispatch(binding, batch_id, actions)
            self.effects.pop("right")
            return report

        with self.assertRaises(CheckpointBlocked):
            self.execute(dispatch=lose_delivered_edit)
        entries = json.loads((self.root / "batch-0000.json").read_text())["entries"]
        self.assertEqual(entries["right"]["status"], "verified")
        with self.assertRaises(CheckpointBlocked):
            self.execute()
        self.assertEqual(self.calls, ["left", "right"])

    def test_creates_nested_checkpoint_before_dispatch(self):
        self.root = self.root / "task" / "document"

        def inspect_files(binding, batch_id, actions):
            self.assertTrue((self.root / "program.json").is_file())
            self.assertTrue((self.root / "batch-0000.json").is_file())
            return self.dispatch(binding, batch_id, actions)

        self.assertEqual(self.execute(dispatch=inspect_files)["status"], "completed")
