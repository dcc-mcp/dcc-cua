"""Independent worker connection, native actions, and application readback fences."""

from contextlib import contextmanager
import json
import os
from pathlib import Path
import sys
import time
import uuid

from blender_dual_display import (HEIGHTS, expected_inventory, form_keys, read_json,
                                 validate_binding, wait_file, write_json)
from test_owned_workflow_e2e import attest, client, structured


class NativeWorker:
    def __init__(self, mcp, binding, lane):
        self.mcp, self.binding, self.lane = mcp, binding, lane
        self.task = None
        self.shot = None
        self.trace = []
        self.counters = dict(planned_key_sequence_calls=0, actual_chord_events=0,
                             standalone_snapshots=0, post_observations_reused=0,
                             tool_internal_images=0, images_returned_to_planner=0,
                             explicit_model_observations=0)
        self.from_post = False

    def call(self, method, params):
        reply = self.mcp.call(self.task, method, params)
        self.counters["tool_internal_images"] += sum(item["type"] == "image"
                                                      for item in reply.get("content", []))
        if reply.get("isError"):
            write_json(self.lane / "last-error.json", reply)
        value = structured(reply)
        if value.get("success") is False:
            raise RuntimeError("Native call failed: " + method)
        return value

    def check_snapshot(self, shot):
        observation = shot["observation"]
        if (observation.get("process_id"), observation.get("window_handle")) != (
                self.binding["pid"], self.binding["hwnd"]):
            raise RuntimeError("Observation target changed")
        if not shot.get("observation_id") or shot.get("success") is False:
            raise RuntimeError("Native observation is missing")
        return shot

    def snapshot(self):
        self.counters["standalone_snapshots"] += 1
        self.shot = self.check_snapshot(self.call("snapshot", {}))
        self.from_post = False

    def action(self, action, *, capture=True):
        if self.from_post:
            self.counters["post_observations_reused"] += 1
        start = time.monotonic_ns()
        params = dict(observation_id=self.shot["observation_id"],
            action=dict(input_kind="raw_input", intent="ordinary_edit", delivery_mode="foreground", **action),
            capture_after=capture)
        if capture:
            params["post_snapshot_delay_ms"] = 80
        reply = self.call("execute_action", params)
        end = time.monotonic_ns()
        if reply.get("status") != "succeeded":
            raise RuntimeError("Native action did not succeed")
        delivery = reply["result"]["delivery"]
        if not delivery.get("post_dispatch_validated"):
            raise RuntimeError("Native action omitted the post-dispatch fence")
        if action["action"] == "key_sequence":
            count = delivery["key_sequence_timing"]["steps"]
            if count != len(action["keys"]):
                raise RuntimeError("Incomplete native chord sequence")
            self.counters["actual_chord_events"] += count
        self.trace.append(dict(action=action["action"], started=start, ended=end,
                               status=reply["status"]))
        if capture:
            self.shot = self.check_snapshot(reply["post_snapshot"])
            self.from_post = True
        else:
            # Save may still be repainting or holding a transient window.
            # Invalidate the input token until Blender acknowledges the F5 fence.
            self.shot = None
            self.from_post = False
        return start, end

    def sequence(self, keys, *, save=False):
        self.counters["planned_key_sequence_calls"] += 1
        token = uuid.uuid4().hex
        (self.lane / "request").write_text(token, encoding="utf-8")
        self.action(dict(action="key_sequence", keys=[*keys, "F5"], delay_ms=12), capture=not save)
        deadline = time.monotonic() + 10
        while time.monotonic() < deadline:
            path = self.lane / "scene.json"
            if path.is_file():
                state = read_json(path)
                if (state.get("request") == token and state.get("pid") == self.binding["pid"]
                        and state.get("document") == str(self.lane / "manual.blend")):
                    if save:
                        self.snapshot()
                    return state
            time.sleep(0.02)
        raise RuntimeError("The application did not confirm the input fence")


@contextmanager
def connection(binary, binding, lane, result):
    # Bindings are printed by the coordinator before a worker is launched.
    with client(str(binary), os.environ.copy(), None) as mcp:
        ui = NativeWorker(mcp, binding, lane)
        try:
            started = structured(mcp.tool("start_task", dict(
                application_label="Disposable dual-display Blender worker",
                surface="window", observation_mode="pixels_only",
                target_process_id=binding["pid"], target_window_handle=binding["hwnd"],
                allowed_methods=["snapshot", "get_window_state", "execute_action"],
                allowed_actions=[dict(action=action, input_kind="raw_input", secret_input=False,
                    authorization_category="raw_input") for action in ("key_sequence", "move", "click", "drag")],
                ttl_minutes=5)))
            ui.task = started["task_id"]
            mcp.tasks.append(ui.task)
            if attest(started) != (binding["pid"], binding["hwnd"]) or started["runtime_version"] != binding["runtime"]:
                raise RuntimeError("Connection attestation differs from the announced binding")
            deadline = time.monotonic() + 10
            while not ui.call("get_window_state", {})["state"].get("foreground"):
                if time.monotonic() >= deadline:
                    raise RuntimeError("Exact native window did not acquire focus")
                time.sleep(0.1)
            ui.snapshot()
            yield ui
        finally:
            result["counters"] = ui.counters
            result["actions"] = ui.trace
            try:
                result["metrics"] = dict(available=True, value=structured(mcp.tool("dcc_cua_metrics", {})))
            except (AssertionError, OSError, KeyError) as error:
                result["metrics"] = dict(available=False, error_type=type(error).__name__)
            if ui.task:
                mcp.stop(ui.task)


def modeling(ui, round_index):
    worker = ui.lane.name
    expected = expected_inventory(worker, round_index - 1)
    for part in range(3):
        state = ui.sequence(form_keys(worker, round_index, part))
        name = f"{worker[0]}{round_index}{part}"
        expected.add(name)
        if (set(state["objects"]) != expected or state["active"] != name
                or state["mode"] != "OBJECT" or state["vertices"] != 8 or state["faces"] != 6
                or abs(state["height"] - HEIGHTS[worker]) > 1e-5
                or abs(state["active_x"] - 3 * (part + 1)) > 1e-5):
            raise RuntimeError("Native extrusion or movement differs from the recipe")
    stamp = (ui.lane / "manual.blend").stat().st_mtime_ns
    state = ui.sequence(["CTRL+S"], save=True)
    if state["saved_mtime_ns"] <= stamp:
        raise RuntimeError("Native save did not update the owned scene")
    return state


def verify_events(events, kind):
    downs = [row for row in events if row["event"] == "down"]
    ups = [row for row in events if row["event"] == "up"]
    moves = [row for row in events if row["event"] == "move"]
    if kind == "move":
        valid = moves and not downs and not ups and any(not row["held"] for row in moves)
    else:
        valid = len(downs) == len(ups) == 1 and downs[0]["t_ns"] < ups[0]["t_ns"]
        if kind == "drag":
            valid = valid and any(row["held"] and downs[0]["t_ns"] < row["t_ns"] < ups[0]["t_ns"] for row in moves)
    if not valid:
        raise RuntimeError("Blender did not receive the expected native pointer events")
    return dict(action=kind, events=events,
                held_interval=({"started": downs[0]["t_ns"], "ended": ups[0]["t_ns"]} if downs else None))


def wait_pointer_events(path, offset, kind, timeout=3):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        lines = path.read_text().split("\n")[:-1] if path.is_file() else []
        events = [json.loads(line) for line in lines[offset:]]
        try:
            receipt = verify_events(events, kind)
        except RuntimeError:
            time.sleep(0.02)
        else:
            return receipt, len(lines)
    raise RuntimeError("Timed out waiting for native " + kind + " events")


def pointer(ui):
    state = ui.sequence([])
    source, center, destination = state["pointer_targets"]
    (ui.lane / "observe-pointer").touch(exist_ok=False)
    wait_file(ui.lane / "pointer-ready", [])
    event_path = ui.lane / "pointer.jsonl"
    event_count = 0
    receipts = []
    for kind, params in (("move", source), ("click", center),
                         ("drag", dict(path=[source, destination], steps=16, duration_ms=600))):
        ui.action(dict(action=kind, **params))
        receipt, event_count = wait_pointer_events(event_path, event_count, kind)
        receipts.append(receipt)
    # F4 finishes the read-only event observer and F7 clears the selection.
    ui.sequence(["F4", "F7"])
    ui.action(dict(action="key_sequence", keys=["B"], delay_ms=12))
    ui.action(dict(action="drag", path=state["selection_box"], steps=16, duration_ms=600))
    selected = ui.sequence([])["selected_objects"]
    expected = {f"{ui.lane.name[0]}{r}1" for r in range(4)}
    if set(selected) != expected:
        raise RuntimeError("Native box selection did not select the expected four meshes")
    state = ui.sequence(["SHIFT+D", "Z", "3", "ENTER"])
    if len(state["objects"]) != 16 or len(state["selected_objects"]) != 4:
        raise RuntimeError("Native duplicate and movement did not complete")
    copies = state["selected_objects"]
    stamp = (ui.lane / "manual.blend").stat().st_mtime_ns
    state = ui.sequence(["CTRL+S"], save=True)
    if state["saved_mtime_ns"] <= stamp:
        raise RuntimeError("Pointer scene was not saved")
    return state, dict(native_events=receipts, box_selected=sorted(selected), copies=copies)


def main():
    lane = Path(os.environ["DCC_CUA_DUAL_LANE"])
    phase = os.environ["DCC_CUA_PHASE"]
    binary = Path(os.environ["DCC_CUA_BINARY"])
    binding = read_json(lane / "binding.json")
    validate_binding(binding, binding)
    signal = lane.parent / f"{phase}-{lane.name}"
    result = dict(worker=lane.name, worker_pid=os.getpid(), target=binding, status="failed")
    with connection(binary, binding, lane, result) as ui:
        state = ui.sequence([])
        previous_round = 3 if phase == "pointer" else int(phase[-1]) - 1
        if state["mode"] != "OBJECT" or set(state["objects"]) != expected_inventory(lane.name, previous_round):
            raise RuntimeError("The native preflight inventory differs from the expected checkpoint")
        point = state["pointer_targets"][1]
        ui.action(dict(action="move", **point))
        signal.with_suffix(".ready").touch(exist_ok=False)
        wait_file(signal.with_suffix(".go"), [])
        ui.snapshot()
        result["started"] = time.monotonic_ns()
        if phase == "pointer":
            state, result["pointer"] = pointer(ui)
        else:
            state = modeling(ui, int(phase[-1]))
        result.update(ended=time.monotonic_ns(), objects=state["objects"], status="passed")
        write_json(signal.with_suffix(".done"), result)
    result["connection_closed"] = time.monotonic_ns()
    write_json(signal.with_suffix(".result"), result)


if __name__ == "__main__":
    main()
