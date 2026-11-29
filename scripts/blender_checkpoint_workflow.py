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
from checkpoint_plan import Action, AskPlanner, Batch, Binding, Proof, Readback, run_program


ACTIONS = (
    Action("mesh.near", "mesh", {"key": "J"}),
    Action("light.near", "light", {"key": "K"}),
    Action("mesh.far", "mesh", {"key": "L"}),
    Action("light.far", "light", {"key": "U"}),
)
PREFIX = ACTIONS[:2]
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
    }, state={"objects": scene["objects"], "events": scene["events"]})


def scene_binding(directory, pid, window):
    scene = sample_scene(directory)
    if scene["pid"] != pid or not scene["document"]:
        raise RuntimeError("Blender checkpoint document is outside the bound target")
    return Binding(pid, window, scene["document"])


def decide(state, completed):
    if not completed and not state["objects"]:
        return Batch("scene-edits", ACTIONS[:3])
    if completed == ("scene-edits",) and state["events"] == [a.id for a in ACTIONS[:3]]:
        return Batch("far-light", (ACTIONS[3],))
    if completed == ("scene-edits", "far-light") and state["events"] == [a.id for a in ACTIONS]:
        return None
    return AskPlanner("unexpected Blender scene inventory")


def program(directory, binding, dispatch, readback):
    def state_after(state, applied):
        state["events"].extend(action.id for action in applied if action.id not in state["events"])
        objects = {tuple(item) for item in state["objects"]}
        objects.update((action.id, action.lane.upper()) for action in applied)
        state["objects"] = sorted(list(item) for item in objects)
        return state

    return run_program("blender-shared-scene", binding, ("mesh", "light"), directory / "program",
                       decide=decide, dispatch=dispatch, readback=readback, state_after=state_after, max_batches=2)


def apply_edits(call, snapshot, directory, report, binding, requested, delivered, committed, fences,
                *, capture_after=False):
    # The first request excludes the suffix. The final key fences the Blender
    # event queue after those exact edits. The Host receipt and app fence prove
    # the omitted IDs had no outstanding input.
    action = {"action": "key_sequence", "input_kind": "raw_input", "intent": "ordinary_edit",
              "delivery_mode": "foreground", "keys": [item.payload["key"] for item in delivered] + ["P"]}
    receipt = call("execute_action", {"observation_id": snapshot["observation_id"],
                                       "action": action, "capture_after": capture_after})
    report["delivery"] = confirmed_sequence(receipt, action)
    report.setdefault("dispatched", []).extend(item.id for item in delivered)
    state = sample_scene(directory, fences=fences)
    result = evidence(state, binding, requested, committed, fences)
    report["app_events"] = state["events"]
    report["app_objects"] = state["objects"]
    report["app_fences"] = state["fences"]
    if capture_after:
        post = receipt["post_snapshot"]
        if post.get("success") is False:
            raise RuntimeError(f"Blender delivered {report['dispatched']!r} but post-capture failed: {post.get('code')}")
        actual = post["observation"]
        if (actual["process_id"], actual["window_handle"]) != (binding.process_id, binding.window_handle):
            raise RuntimeError("post-observation belongs to a different Blender window")
        snapshot.clear()
        snapshot.update(post)
    return result


def interrupt_coordinator(directory, binding):
    """Hold the journal lock across the runner's confirmed Blender delivery."""
    def readback(expected, requested):
        return evidence(sample_scene(directory), expected, requested, (), 0)

    def dispatch(expected, batch_id, requested):
        if batch_id != "scene-edits" or requested != ACTIONS[:3]:
            raise RuntimeError("interrupt worker received an unexpected action batch")
        # Entry into dispatch proves the journal write and sync returned.
        (directory / "checkpoint-dispatch-ready").touch(exist_ok=False)
        if sys.stdin.readline() != "settled\n":
            raise RuntimeError("runner did not confirm the guarded Blender prefix")
        evidence(sample_scene(directory, fences=1), expected, requested, PREFIX, 1)
        # Release the actual process lock by exiting before run_plan can commit.
        os._exit(INTERRUPTED)

    program(directory, binding, dispatch, readback)
    raise RuntimeError("Blender checkpoint worker completed without interrupting")


def pending_status(directory):
    journal = json.loads((directory / "program/batch-0000.json").read_text(encoding="utf-8"))
    statuses = {key: row["status"] for key, row in journal["entries"].items()}
    if statuses != {action.id: "in_flight" for action in ACTIONS[:3]}:
        raise RuntimeError("expected the entire Blender batch to be journaled in flight")
    return statuses


def dispatch_and_interrupt(binary, pid, window, directory, report, *, entry="mcp-server",
                           response_projection=None):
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
                result = apply_edits(call, snapshot, directory, report, binding, ACTIONS[:3], PREFIX, PREFIX, 1)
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


def resume_plan(binary, pid, window, directory, report, *, entry="mcp-server",
                response_projection=None):
    report["calls"] = []
    with guarded_blender_task(binary, pid, window, directory, report,
                              entry=entry, response_projection=response_projection) as (mcp, call, snapshot):
        binding = scene_binding(directory, pid, window)

        def readback(expected, requested):
            fences = report.get("app_fences", 1)
            committed = {1: PREFIX, 2: ACTIONS[:3], 3: ACTIONS}[fences]
            result = evidence(sample_scene(directory), expected, requested, committed, fences)
            report["final_readback" if requested == ACTIONS else "readback"] = {
                action_id: proof.status for action_id, proof in result.proofs.items()
            }
            return result

        def dispatch(expected, batch_id, requested):
            if batch_id == "scene-edits" and requested == ACTIONS[2:3]:
                return apply_edits(call, snapshot, directory, report, expected, requested, requested,
                                   ACTIONS[:3], 2, capture_after=True)
            if batch_id == "far-light" and requested == ACTIONS[3:]:
                return apply_edits(call, snapshot, directory, report, expected, requested, requested, ACTIONS, 3)
            raise RuntimeError("checkpoint attempted to replay an edit or skip a decision")

        outcome = program(directory, binding, dispatch, readback)
        record_connection_metrics(mcp, report)
        return outcome


def benchmark_checkpoint(binary, pid, window, directory, report, *, entry="mcp-server",
                         response_projection=None):
    report.update(entry=entry, response_projection=response_projection or "full")
    checkpoint = report["checkpoint"] = {}
    interrupted = checkpoint["interrupt"] = {}
    dispatch_and_interrupt(binary, pid, window, directory, interrupted,
                           entry=entry, response_projection=response_projection)
    checkpoint["after_exit"] = pending_status(directory)
    resume = checkpoint["resume"] = {}
    outcome = resume_plan(binary, pid, window, directory, resume,
                          entry=entry, response_projection=response_projection)
    checkpoint["program"] = outcome
    if outcome != {"status": "completed", "completed_batches": ["scene-edits", "far-light"]}:
        raise RuntimeError("application-driven program failed to finish both batches")
    checkpoint["final"] = {key: "verified" for key, value in resume["final_readback"].items() if value == "applied"}
    if checkpoint["final"] != {action.id: "verified" for action in ACTIONS}:
        raise RuntimeError("checkpoint did not verify every Blender action after resume")


def checkpoint_worker(arguments):
    folder, pid, window, document_id = arguments
    interrupt_coordinator(Path(folder), Binding(int(pid), int(window), document_id))


if __name__ == "__main__":
    checkpoint_worker(sys.argv[1:])
