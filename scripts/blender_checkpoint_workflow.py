"""Interrupt and resume a guarded multi-lane plan against the same Blender scene."""

from contextlib import ExitStack
import json
import os
from pathlib import Path
import subprocess
import sys
from uuid import uuid4

from test_blender_workflows import NO_CONSOLE, ROOT, confirmed_sequence, guarded_blender_task, wait_scene

sys.path.insert(0, str(ROOT / "skills/cua-cli/scripts"))
from checkpoint_plan import Action, Batch, Binding, Plan, Proof, Readback, run_plan


ACTIONS = (
    Action("mesh.near", "mesh", {"key": "J"}),
    Action("light.near", "light", {"key": "K"}),
    Action("mesh.far", "mesh", {"key": "L"}),
    Action("light.far", "light", {"key": "U"}),
)
PREFIX = ACTIONS[:2]
SUFFIX = ACTIONS[2:]
INTERRUPTED = 73


def sample_scene(directory, *, fences=0):
    request = uuid4().hex
    (directory / "checkpoint-request").write_text(request, encoding="utf-8")

    def settled(state):
        checkpoint = state.get("checkpoint", {})
        return checkpoint.get("request") == request and checkpoint["fences"] >= fences

    return wait_scene(directory, settled)["checkpoint"]


def evidence(scene, binding, requested, committed, fences):
    observed = Binding(scene["pid"], binding.window_handle, scene["document"])
    expected_ids = [action.id for action in committed]
    objects = sorted([action.id, action.lane.upper()] for action in committed)
    if (observed != binding or scene["events"] != expected_ids or scene["objects"] != objects
            or scene["fences"] != fences):
        raise RuntimeError("Blender checkpoint readback diverged from the settled scene edits")
    return Readback(observed, {
        action.id: Proof("applied" if action.id in expected_ids else "not_applied",
                         {"action_id": action.id, "scene_objects": scene["objects"], "input_fences": fences})
        for action in requested
    })


def run_phase(binary, pid, window, directory, report, *, interrupt):
    progress, fences = ((), 0) if interrupt else (PREFIX, 1)
    report["calls"] = []
    with ExitStack() as task:
        _, call, snapshot = task.enter_context(guarded_blender_task(binary, pid, window, directory, report))
        scene = sample_scene(directory)
        if scene["pid"] != pid or not scene["document"]:
            raise RuntimeError("Blender checkpoint document is outside the bound target")
        binding = Binding(pid, window, scene["document"])
        plan = Plan("blender-shared-scene", binding, ("mesh", "light"), (Batch("scene-edits", ACTIONS),))

        def readback(expected, requested):
            if requested != (() if interrupt else ACTIONS):
                raise RuntimeError("checkpoint requested unexpected application history")
            result = evidence(sample_scene(directory), expected, requested, progress, fences)
            report["readback"] = {action_id: proof.status for action_id, proof in result.proofs.items()}
            return result

        def dispatch(expected, batch_id, requested):
            if requested != (ACTIONS if interrupt else SUFFIX):
                raise RuntimeError("checkpoint attempted to replay an edit or skip the pending suffix")
            delivered = PREFIX if interrupt else requested
            # The first request deliberately excludes the suffix. The final key
            # fences the app event queue after those exact edits. Combined with
            # the Host receipt, it proves the omitted IDs had no outstanding input.
            action = {"action": "key_sequence", "input_kind": "raw_input", "intent": "ordinary_edit",
                      "delivery_mode": "foreground", "keys": [item.payload["key"] for item in delivered] + ["P"]}
            receipt = call("execute_action", {"observation_id": snapshot["observation_id"],
                                               "action": action, "capture_after": False})
            report["delivery"] = confirmed_sequence(receipt, action)
            report["batch"] = batch_id
            report["dispatched"] = [item.id for item in delivered]
            state = sample_scene(directory, fences=fences + 1)
            result = evidence(state, expected, requested, progress + delivered, fences + 1)
            report["app_events"] = state["events"]
            report["app_objects"] = state["objects"]
            report["app_fences"] = state["fences"]
            if interrupt:
                # Shut down the native task while keeping Blender open. Exit
                # this process with the journal lock still held and before the
                # coordinator can commit the already observed app proofs.
                task.close()
                (directory / "checkpoint-interrupt.json").write_text(json.dumps(report), encoding="utf-8")
                os._exit(INTERRUPTED)
            return result

        return run_plan(plan, directory / "checkpoint.json", dispatch=dispatch, readback=readback)


def benchmark_checkpoint(binary, pid, window, directory, report):
    checkpoint = report["checkpoint"] = {}
    try:
        # A Windows console created for the worker can take focus from the
        # already launched fixture. Keep its attestation on the runner streams.
        subprocess_result = subprocess.run([sys.executable, "-B", str(Path(__file__).resolve()),
                                            str(binary), str(pid), str(window), str(directory)], timeout=90,
                                           creationflags=NO_CONSOLE, stdin=subprocess.DEVNULL,
                                           stdout=sys.stdout, stderr=sys.stderr)
    except subprocess.TimeoutExpired:
        raise RuntimeError("Blender checkpoint worker did not reach the interrupt boundary") from None
    interrupted = directory / "checkpoint-interrupt.json"
    if interrupted.is_file():
        checkpoint["interrupt"] = json.loads(interrupted.read_text(encoding="utf-8"))
    if subprocess_result.returncode != INTERRUPTED or "interrupt" not in checkpoint:
        raise RuntimeError(f"Blender checkpoint worker missed the controlled exit (code {subprocess_result.returncode})")
    pending = json.loads((directory / "checkpoint.json").read_text(encoding="utf-8"))["entries"]
    checkpoint["after_exit"] = {key: row["status"] for key, row in pending.items()}
    if checkpoint["after_exit"] != {action.id: "in_flight" for action in ACTIONS}:
        raise RuntimeError("coordinator had already committed the interrupted Blender batch")

    resume = checkpoint["resume"] = {}
    verified = run_phase(binary, pid, window, directory, resume, interrupt=False)["entries"]
    checkpoint["final"] = {key: row["status"] for key, row in verified.items()}
    if checkpoint["final"] != {action.id: "verified" for action in ACTIONS}:
        raise RuntimeError("checkpoint did not verify every Blender action after resume")


if __name__ == "__main__":
    binary, pid, window, folder = sys.argv[1:]
    directory = Path(folder)
    report = {}
    try:
        run_phase(Path(binary), int(pid), int(window), directory, report, interrupt=True)
        raise RuntimeError("Blender checkpoint worker completed without interrupting")
    finally:
        # The deliberate process exit writes its report before exiting. This
        # fallback keeps structured diagnostics for unexpected worker failures.
        (directory / "checkpoint-interrupt.json").write_text(json.dumps(report), encoding="utf-8")
