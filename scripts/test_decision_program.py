"""Decision-driven program recovery and package consistency."""

import json
from pathlib import Path
import subprocess
import sys
import textwrap
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
SCRIPTS = ROOT / "skills/cua-cli/scripts"
BUNDLED = ROOT / "plugins/dcc-cua-computer-use/skills/dcc-backpack-modeling/scripts"
CLI_SKILL = ROOT / "skills/cua-cli/SKILL.md"
DECISION_PROGRAMS = ROOT / "skills/cua-cli/references/decision-programs.md"
BACKPACK_NATIVE_UI = (
    ROOT
    / "plugins/dcc-cua-computer-use/skills/dcc-backpack-modeling/references/native-ui.md"
)
sys.path.insert(0, str(SCRIPTS))
from checkpoint_plan import (
    Action,
    AskPlanner,
    Batch,
    Binding,
    CheckpointBlocked,
    CheckpointError,
    ProgramBatchBudgetExhausted,
    Proof,
    Readback,
    run_program,
)
import checkpoint_plan


MIXED_BATCH_CRASH = '''
import json
import os
from pathlib import Path
import sys

sys.path.insert(0, sys.argv[1])
import checkpoint_plan
from checkpoint_plan import Action, Batch, Binding, Proof, Readback, run_program

root = Path(sys.argv[2])
binding = Binding(100, 22, "scene-one")
actions = (
    Action("left", "viewport", {"action": "key_sequence"}),
    Action("right", "viewport", {"action": "key_sequence"}),
)
effects = {"left": "applied", "right": "not_applied"}
state = {"parts": ["left"]}
durable_replace = checkpoint_plan._durable_replace


def observe(bound, requested):
    return Readback(
        bound,
        {
            action.id: Proof(
                effects[action.id], {"app_action_id": action.id}
            )
            for action in requested
        },
        state,
    )


def decide(current, completed):
    return Batch("shells", actions) if not completed else None


def dispatch(bound, batch_id, pending):
    (root / "dispatched").write_text(
        json.dumps([action.id for action in pending]), encoding="utf-8"
    )
    effects.update({action.id: "applied" for action in pending})
    return observe(bound, pending)


def state_after(current, applied):
    return dict(current, parts=sorted({*current["parts"], *(a.id for a in applied)}))


def crash_after_batch_commit(source, destination):
    journal = json.loads(source.read_text(encoding="utf-8"))
    entries = journal.get("entries", {})
    crash = destination.name == "batch-0000.json" and (
        entries.get("left", {}).get("status") == "verified"
        and entries.get("right", {}).get("status") == "in_flight"
    )
    durable_replace(source, destination)
    if crash:
        os._exit(73)


checkpoint_plan._durable_replace = crash_after_batch_commit
run_program(
    "bags", binding, ("viewport",), root,
    decide=decide, dispatch=dispatch, readback=observe, state_after=state_after,
)
'''


MIXED_BATCH_RETRY = '''
import json
from pathlib import Path
import sys

sys.path.insert(0, sys.argv[1])
from checkpoint_plan import Action, Batch, Binding, CheckpointBlocked, Proof, Readback, run_program

root = Path(sys.argv[2])
binding = Binding(100, 22, "scene-one")
actions = (
    Action("left", "viewport", {"action": "key_sequence"}),
    Action("right", "viewport", {"action": "key_sequence"}),
)
state = {"parts": ["left"]}
dispatched = []


def observe(bound, requested):
    proofs = {}
    for action in requested:
        proofs[action.id] = Proof("not_applied", {"app_action_id": action.id})
    return Readback(bound, proofs, state)


def decide(current, completed):
    return Batch("shells", actions) if not completed else None


def dispatch(bound, batch_id, pending):
    dispatched.extend(action.id for action in pending)
    return Readback(
        bound,
        {action.id: Proof("applied", {"app_action_id": action.id}) for action in pending},
        state,
    )


def state_after(current, applied):
    return dict(current, parts=sorted({*current["parts"], *(a.id for a in applied)}))


try:
    run_program(
        "bags", binding, ("viewport",), root,
        decide=decide, dispatch=dispatch, readback=observe, state_after=state_after,
    )
except CheckpointBlocked as error:
    if "verified history" not in str(error):
        raise
else:
    raise AssertionError("contradictory app proof was accepted")
if dispatched:
    raise AssertionError("verified work was replayed after contradictory readback")
print("verified proof was not replayed")
'''


MIXED_BATCH_RETRY_SUCCESS = '''
import json
from pathlib import Path
import sys

sys.path.insert(0, sys.argv[1])
from checkpoint_plan import Action, Batch, Binding, Proof, Readback, run_program

root = Path(sys.argv[2])
binding = Binding(100, 22, "scene-one")
actions = (
    Action("left", "viewport", {"action": "key_sequence"}),
    Action("right", "viewport", {"action": "key_sequence"}),
)
state = {"parts": ["left"]}
dispatched = []


def observe(bound, requested):
    return Readback(
        bound,
        {
            action.id: Proof(
                "applied" if action.id in {"left", *dispatched} else "not_applied",
                {"app_action_id": action.id},
            )
            for action in requested
        },
        state,
    )


def decide(current, completed):
    return Batch("shells", actions) if not completed else None


def dispatch(bound, batch_id, pending):
    dispatched.extend(action.id for action in pending)
    state["parts"] = sorted({*state["parts"], *dispatched})
    return Readback(
        bound,
        {action.id: Proof("applied", {"app_action_id": action.id}) for action in pending},
        state,
    )


def state_after(current, applied):
    return dict(current, parts=sorted({*current["parts"], *(a.id for a in applied)}))


result = run_program(
    "bags", binding, ("viewport",), root,
    decide=decide, dispatch=dispatch, readback=observe, state_after=state_after,
)
if result["status"] != "completed" or dispatched != ["right"]:
    raise AssertionError(f"resume did not dispatch only the pending suffix: {dispatched}")
print("resume dispatched only the pending suffix")
'''


class SkillContractTests(unittest.TestCase):
    def test_existing_window_continuity_contract(self):
        def normalized(path):
            return " ".join(path.read_text(encoding="utf-8").split())

        skill = normalized(CLI_SKILL).lower()
        reference = normalized(DECISION_PROGRAMS).lower()
        for requirement in (
            "local task journal",
            "instance/process launch identity",
            "renew the task lease",
            "session registry reports zero matching sessions",
            "runtime-owned instance",
            "task ids and observation ids cannot cross connections",
            "same live document",
            "explicit isolation is a separate decision",
        ):
            with self.subTest(requirement=requirement):
                self.assertIn(requirement, skill)

        for requirement in (
            "renew the lease",
            "requested task explicitly authorizes that separate decision",
            "task ids and observation ids cannot cross connections",
        ):
            with self.subTest(reference_requirement=requirement):
                self.assertIn(requirement, reference)

    def test_duplication_example_freezes_selection_for_dispatch(self):
        reference = " ".join(
            DECISION_PROGRAMS.read_text(encoding="utf-8").lower().split()
        )
        for requirement in (
            '"expected_selection": list(state["selected_meshes"])',
            "immediately before sending the keys",
            "changed selection is refused",
        ):
            with self.subTest(requirement=requirement):
                self.assertIn(requirement, reference)

    def test_task_jsonl_fixture_is_not_production_resume(self):
        reference = " ".join(BACKPACK_NATIVE_UI.read_text(encoding="utf-8").split())
        reference = reference.lower()
        for requirement in (
            "independent acceptance fixture",
            "launches new blender documents",
            "not production continuation guidance",
            "do not run `task_jsonl_modeling.py`, `run.py`, or another modeling test launcher",
            "existing application pid/hwnd and original document",
            "same `task-jsonl` or `mcp-server` connection",
            "`start_task`, then `get_window_state`",
            "execute the bounded plan",
            "new document is a separate decision",
        ):
            with self.subTest(requirement=requirement):
                self.assertIn(requirement, reference)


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
        with self.assertRaises(ProgramBatchBudgetExhausted) as blocked:
            self.execute(max_batches=1)
        self.assertEqual(str(blocked.exception), "program reached its declared batch budget")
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
        entries = json.loads((self.root / "batch-0000.json").read_text())["entries"]
        self.assertEqual(entries["left"]["status"], "unknown")
        self.assertEqual(entries["right"]["status"], "not_applied")

    def test_installed_copy_matches_the_cli_skill(self):
        self.assertEqual(
            (SCRIPTS / "checkpoint_plan.py").read_bytes(),
            (BUNDLED / "checkpoint_plan.py").read_bytes(),
        )

    def test_mixed_batch_crash_and_retry_use_both_packaged_copies(self):
        for scripts_directory in (SCRIPTS, BUNDLED):
            with self.subTest(scripts_directory=scripts_directory):
                with TemporaryDirectory() as directory:
                    child = subprocess.run(
                        [
                            sys.executable,
                            "-B",
                            "-c",
                            textwrap.dedent(MIXED_BATCH_CRASH),
                            str(scripts_directory),
                            directory,
                        ],
                        capture_output=True,
                        text=True,
                        timeout=15,
                    )
                    self.assertEqual(child.returncode, 73, child.stderr)
                    journal = json.loads(
                        (Path(directory) / "batch-0000.json").read_text(encoding="utf-8")
                    )
                    entries = journal["entries"]
                    self.assertEqual(entries["left"]["status"], "verified")
                    self.assertEqual(entries["left"]["evidence"], {"app_action_id": "left"})
                    self.assertEqual(entries["right"]["status"], "in_flight")
                    self.assertEqual(entries["right"]["evidence"], {})
                    self.assertFalse(
                        (Path(directory) / "dispatched").exists(),
                        "the crash must happen before the pending suffix is dispatched",
                    )

                    retry = subprocess.run(
                        [
                            sys.executable,
                            "-B",
                            "-c",
                            textwrap.dedent(MIXED_BATCH_RETRY),
                            str(scripts_directory),
                            directory,
                        ],
                        capture_output=True,
                        text=True,
                        timeout=15,
                    )
                    self.assertEqual(retry.returncode, 0, retry.stderr)
                    self.assertIn("verified proof was not replayed", retry.stdout)

                    successful = subprocess.run(
                        [
                            sys.executable,
                            "-B",
                            "-c",
                            textwrap.dedent(MIXED_BATCH_RETRY_SUCCESS),
                            str(scripts_directory),
                            directory,
                        ],
                        capture_output=True,
                        text=True,
                        timeout=15,
                    )
                    self.assertEqual(successful.returncode, 0, successful.stderr)
                    self.assertIn(
                        "resume dispatched only the pending suffix", successful.stdout
                    )

    def test_existing_checkpoint_directory_syncs_its_parent_after_interrupted_creation(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)
            synced = []

            def record(path):
                synced.append(path)

            with (patch.object(checkpoint_plan, "_sync_directory", record),
                  patch.object(checkpoint_plan.os, "name", "posix")):
                checkpoint_plan._create_checkpoint_directory(root)
                self.assertEqual(synced, [root.parent])

                synced.clear()
                (root / "program.json").touch()
                checkpoint_plan._create_checkpoint_directory(root)
                self.assertEqual(synced, [])

    def test_existing_checkpoint_directory_does_not_sync_parent_on_windows(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)
            synced = []

            def record(path):
                synced.append(path)

            with (patch.object(checkpoint_plan, "_sync_directory", record),
                  patch.object(checkpoint_plan.os, "name", "nt")):
                checkpoint_plan._create_checkpoint_directory(root)
                self.assertEqual(synced, [])

    def test_refreshes_post_batch_facts_before_next_decision(self):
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
                ("left", "right"),
                ("left", "right", "renamed"),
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
        entries = json.loads((self.root / "batch-0000.json").read_text())["entries"]
        self.assertEqual(entries["left"]["status"], "not_applied")
        self.assertEqual(entries["right"]["status"], "not_applied")

    def test_pending_change_after_journaling_preserves_applied_proof(self):
        reads = [0]

        def readback(binding, actions):
            reads[0] += 1
            result = self.observe(binding, actions)
            if reads[0] == 3 and actions and actions[0].id == "left":
                proofs = dict(result.proofs)
                proofs["left"] = Proof("applied", {"app_action_id": "left"})
                self.effects["left"] = "applied"
                return Readback(binding, proofs, result.state)
            return result

        with self.assertRaisesRegex(CheckpointBlocked, "after journaling"):
            self.execute(readback=readback)
        self.assertEqual(self.calls, [])
        entries = json.loads((self.root / "batch-0000.json").read_text())["entries"]
        self.assertEqual(entries["left"]["status"], "verified")
        self.assertEqual(entries["right"]["status"], "not_applied")

    def test_contradictory_readback_preserves_applied_proof(self):
        self.effects["left"] = "applied"

        def lose_left(binding, batch_id, actions):
            report = self.dispatch(binding, batch_id, actions)
            del self.effects["left"]
            return report

        with self.assertRaises(CheckpointBlocked):
            self.execute(dispatch=lose_left)
        entries = json.loads((self.root / "batch-0000.json").read_text())["entries"]
        self.assertEqual(entries["left"]["status"], "verified")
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
        entries = json.loads((self.root / "batch-0000.json").read_text())["entries"]
        self.assertEqual(entries["left"]["status"], "verified")
        self.assertEqual(entries["right"]["status"], "not_applied")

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
