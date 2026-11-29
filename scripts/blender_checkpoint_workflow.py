"""Interrupt and resume a guarded multi-lane plan against the same Blender scene."""

import json
import os
from pathlib import Path
import subprocess
import sys
import time
from uuid import uuid4

from test_blender_workflows import (NO_CONSOLE, ROOT, confirmed_sequence, guarded_blender_task,
                                   initial_snapshot, record_connection_metrics, wait_scene)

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


def scene_binding(directory, pid, window):
    scene = sample_scene(directory)
    if scene["pid"] != pid or not scene["document"]:
        raise RuntimeError("Blender checkpoint document is outside the bound target")
    return Binding(pid, window, scene["document"])


def scene_plan(binding):
    return Plan("blender-shared-scene", binding, ("mesh", "light"), (Batch("scene-edits", ACTIONS),))


def apply_edits(call, snapshot, directory, report, binding, requested, delivered, committed, fences):
    # The first request excludes the suffix. The final key fences the Blender
    # event queue after those exact edits. The Host receipt and app fence prove
    # the omitted IDs had no outstanding input.
    action = {"action": "key_sequence", "input_kind": "raw_input", "intent": "ordinary_edit",
              "delivery_mode": "foreground", "keys": [item.payload["key"] for item in delivered] + ["P"]}
    receipt = call("execute_action", {"observation_id": snapshot["observation_id"],
                                       "action": action, "capture_after": False})
    report["delivery"] = confirmed_sequence(receipt, action)
    report["dispatched"] = [item.id for item in delivered]
    state = sample_scene(directory, fences=fences)
    result = evidence(state, binding, requested, committed, fences)
    report["app_events"] = state["events"]
    report["app_objects"] = state["objects"]
    report["app_fences"] = state["fences"]
    return result


def interrupt_coordinator(directory, binding):
    """Hold the journal lock across the runner's confirmed Blender delivery."""
    def readback(expected, requested):
        if requested:
            raise RuntimeError("interrupt worker requires a new checkpoint")
        return evidence(sample_scene(directory), expected, requested, (), 0)

    def dispatch(expected, batch_id, requested):
        if batch_id != "scene-edits" or requested != ACTIONS:
            raise RuntimeError("interrupt worker received an unexpected action batch")
        # Entry into dispatch proves the journal write and sync returned.
        (directory / "checkpoint-dispatch-ready").touch(exist_ok=False)
        if sys.stdin.readline() != "settled\n":
            raise RuntimeError("runner did not confirm the guarded Blender prefix")
        evidence(sample_scene(directory, fences=1), expected, requested, PREFIX, 1)
        # Release the actual process lock by exiting before run_plan can commit.
        os._exit(INTERRUPTED)

    run_plan(scene_plan(binding), directory / "checkpoint.json", dispatch=dispatch, readback=readback)
    raise RuntimeError("Blender checkpoint worker completed without interrupting")


def pending_status(directory):
    journal = json.loads((directory / "checkpoint.json").read_text(encoding="utf-8"))
    statuses = {key: row["status"] for key, row in journal["entries"].items()}
    if statuses != {action.id: "in_flight" for action in ACTIONS}:
        raise RuntimeError("expected the entire Blender batch to be journaled in flight")
    return statuses


def dispatch_and_interrupt(binary, pid, window, directory, report, *, entry="mcp-server", response_projection=None):
    report["calls"] = []
    with guarded_blender_task(binary, pid, window, directory, report,
                              entry=entry, response_projection=response_projection) as (mcp, call, _):
        binding = scene_binding(directory, pid, window)
        # Keep the native task and the activation policy with the same runner
        # that launched Blender. The worker only owns the durable journal.
        command = [sys.executable, "-B", str(Path(__file__).resolve()), str(directory),
                   str(pid), str(window), binding.document_id]
        with subprocess.Popen(command, creationflags=NO_CONSOLE, stdin=subprocess.PIPE,
                              stdout=sys.stdout, stderr=sys.stderr, text=True) as worker:
            try:
                deadline = time.monotonic() + 15
                while not (directory / "checkpoint-dispatch-ready").is_file():
                    if worker.poll() is not None or time.monotonic() >= deadline:
                        raise RuntimeError("Blender checkpoint worker did not prepare the batch")
                    time.sleep(0.03)
                if worker.poll() is not None:
                    raise RuntimeError("Blender checkpoint worker exited before the guarded prefix")
                pending_status(directory)
                snapshot = initial_snapshot(call, pid, window, report)
                target = snapshot["observation"]
                if (target["process_id"], target["window_handle"]) != (pid, window):
                    raise RuntimeError("Blender observation target changed before the checkpoint prefix")
                result = apply_edits(call, snapshot, directory, report, binding, ACTIONS, PREFIX, PREFIX, 1)
                report["readback"] = {action_id: proof.status for action_id, proof in result.proofs.items()}
                try:
                    worker.communicate("settled\n", timeout=15)
                except subprocess.TimeoutExpired:
                    raise RuntimeError("Blender checkpoint worker did not exit after verifying the prefix") from None
                if worker.returncode != INTERRUPTED:
                    raise RuntimeError(f"Blender checkpoint worker missed the controlled exit (code {worker.returncode})")
            finally:
                if worker.poll() is None:
                    worker.kill()
                    worker.wait(timeout=5)
        record_connection_metrics(mcp, report)


def resume_plan(binary, pid, window, directory, report, *, entry="mcp-server", response_projection=None):
    report["calls"] = []
    with guarded_blender_task(binary, pid, window, directory, report,
                              entry=entry, response_projection=response_projection) as (mcp, call, snapshot):
        binding = scene_binding(directory, pid, window)

        def readback(expected, requested):
            if requested != ACTIONS:
                raise RuntimeError("checkpoint requested unexpected application history")
            final = report.get("app_fences") == 2
            committed, fences = (ACTIONS, 2) if final else (PREFIX, 1)
            result = evidence(sample_scene(directory), expected, requested, committed, fences)
            report["final_readback" if final else "readback"] = {
                action_id: proof.status for action_id, proof in result.proofs.items()
            }
            return result

        def dispatch(expected, batch_id, requested):
            if batch_id != "scene-edits" or requested != SUFFIX:
                raise RuntimeError("checkpoint attempted to replay an edit or skip the pending suffix")
            return apply_edits(call, snapshot, directory, report, expected, requested, requested, ACTIONS, 2)

        result = run_plan(scene_plan(binding), directory / "checkpoint.json", dispatch=dispatch, readback=readback)
        record_connection_metrics(mcp, report)
        return result


def benchmark_checkpoint(binary, pid, window, directory, report, *, entry="mcp-server", response_projection=None):
    report.update(entry=entry, response_projection=response_projection or "full")
    checkpoint = report["checkpoint"] = {}
    interrupted = checkpoint["interrupt"] = {}
    dispatch_and_interrupt(binary, pid, window, directory, interrupted,
                           entry=entry, response_projection=response_projection)
    checkpoint["after_exit"] = pending_status(directory)
    resume = checkpoint["resume"] = {}
    verified = resume_plan(binary, pid, window, directory, resume,
                           entry=entry, response_projection=response_projection)["entries"]
    checkpoint["final"] = {key: row["status"] for key, row in verified.items()}
    if checkpoint["final"] != {action.id: "verified" for action in ACTIONS}:
        raise RuntimeError("checkpoint did not verify every Blender action after resume")


def checkpoint_worker(arguments):
    folder, pid, window, document_id = arguments
    interrupt_coordinator(Path(folder), Binding(int(pid), int(window), document_id))


if __name__ == "__main__":
    checkpoint_worker(sys.argv[1:])
