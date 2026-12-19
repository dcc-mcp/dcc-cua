"""Run an approved application on a private Linux X11 display and record its window."""
import argparse
from contextlib import ExitStack, contextmanager
import json
import math
import os
from pathlib import Path
import secrets
import shutil
import signal
import subprocess
import sys
import tempfile
import time

from cua_window_task import Refusal, WindowTask, require
from private_x11 import owned_process, start_server, stop_owned


def isolated_environment(home):
    # Do not inherit the caller's X11/Wayland, D-Bus, accessibility, resident
    # host or desktop session. Never change process-wide DISPLAY in a worker.
    return dict(PATH=os.environ["PATH"], LANG="C.UTF-8", HOME=str(home),
                XDG_RUNTIME_DIR=str(home), GDK_BACKEND="x11", QT_QPA_PLATFORM="xcb",
                DCC_MCP_CLI_NO_UPDATE_MAINTENANCE="true", DCC_CUA_NO_UPDATE_CHECK="1",
                DCC_BUDDY_DISABLE="1")


def parse_plan(data):
    require(type(data) is list and 1 <= len(data) <= 64, "invalid_step_count")
    fields = {"click": {"x", "y"}, "move": {"x", "y"}, "drag": {"path", "duration_ms"},
              "key_sequence": {"keys", "delay_ms"}}
    for step in data:
        require(isinstance(step, dict) and isinstance(step.get("action"), str)
                and step["action"] in fields, "unsupported_private_action")
        allowed = fields[step["action"]]
        require(step.keys() <= allowed | {"action"}, "unexpected_action_field")
        require(allowed - {"duration_ms", "delay_ms"} <= step.keys(), "missing_action_field")
        if step["action"] == "key_sequence":
            keys = step["keys"]
            require(type(keys) is list and 1 <= len(keys) <= 64
                    and all(type(k) is str and 0 < len(k) <= 64 and k.isprintable()
                            for k in keys), "invalid_chords")
        elif step["action"] == "drag":
            path = step["path"]
            require(type(path) is list and 2 <= len(path) <= 256
                    and all(type(p) is dict and p.keys() == {"x", "y"} and valid_point(p)
                            for p in path), "invalid_path")
        else:
            require(valid_point(step), "invalid_point")
        for name in ("duration_ms", "delay_ms"):
            if name in step:
                require(type(step[name]) is int and 0 <= step[name] <= 10000, "invalid_timing")
    return data


def valid_point(point):
    return all(type(n) in (int, float) and 0 <= n <= 65535 and math.isfinite(n)
               for n in (point["x"], point["y"]))


def check_live(processes):
    for name, process in processes.items():
        require(process.poll() is None, name + "_exited")


def discover(env, processes):
    pid = processes["application"].pid
    deadline = time.monotonic() + 30
    while time.monotonic() < deadline:
        check_live(processes)
        raw = subprocess.check_output(
            ["dccmcp", "--no-auto-gateway", "--no-update-maintenance", "cua", "--",
             "list", "--via", "local", "--pid", str(pid), "--on-screen"],
            env=env, timeout=10, stderr=subprocess.DEVNULL)
        matches = [item for item in json.loads(raw) if item.get("pid") == pid
                   and item.get("is_on_screen") is True]
        require(len(matches) <= 1, "ambiguous_application_windows")
        if matches:
            xid = matches[0]["window_id"]
            require(type(xid) is int and xid > 0, "invalid_window_id")
            return xid
        time.sleep(0.2)
    raise Refusal("application_window_timeout")


def await_binding(output, binding, processes):
    # A fresh challenge distinguishes identical PIDs and XIDs in two containers.
    challenge = secrets.token_hex(16)
    with (output / "binding.json").open("x") as file:
        json.dump(dict(binding, challenge=challenge), file)
    print(json.dumps(dict(binding, challenge=challenge)), flush=True)
    ack = output / "continue"
    deadline = time.monotonic() + 300
    while not ack.exists():
        check_live(processes)
        require(time.monotonic() < deadline, "binding_ack_timeout")
        time.sleep(0.1)
    require(ack.is_file() and not ack.is_symlink() and ack.stat().st_size <= 64
            and ack.read_text().strip() == challenge, "binding_ack_mismatch")


def verify_recording(capture, xid):
    source = capture["source"]
    require(capture["backend"] == "x11" and source["kind"] == "window"
            and str(source["id"]) == str(xid), "unexpected_recording_source")
    require(capture["stop_reason"] == "interrupted" and capture["frames"] > 1
            and capture["observed_frames"] > 1 and capture["audio_streams"] == 0,
            "incomplete_recording")


@contextmanager
def recording(env, output, xid, processes):
    path = output / "window.mp4"
    with ExitStack() as stack:
        log = stack.enter_context((output / "stagecut.log").open("xb"))
        recorder = subprocess.Popen([
            "stagecut", "record", "--window", str(xid), "--cursor", "hidden",
            "--duration-ms", "180000", "--fps", "20", "--output", str(path), "--json",
        ], env=env, stdout=log, stderr=subprocess.STDOUT)
        stack.callback(stop_owned, recorder)
        active = dict(processes, stagecut=recorder)
        try:
            # StageCut creates its temp file before the first frame. Wait for
            # encoded bytes; a running process or empty file is insufficient.
            deadline = time.monotonic() + 15
            while not any(f.stat().st_size > 0 for f in output.glob(".stagecut-*.mp4")):
                check_live(active)
                require(time.monotonic() < deadline, "stagecut_first_frame_timeout")
                time.sleep(0.05)
            check_live(active)
            yield active
        finally:
            if recorder.poll() is None:
                recorder.send_signal(signal.SIGINT)
                recorder.wait(timeout=25)
        require(recorder.returncode == 0 and path.is_file(), "stagecut_finalization_failed")
        verify_recording(json.loads(path.with_suffix(".json").read_text())["capture"], xid)


def execute(task, plan, active, receipt):
    def ready():
        check_live(active)
        task.require_foreground()
        check_live(active)

    ready()
    previous, _ = task.frame()
    require(previous["backend"] == "x11-get-image-exact", "unexpected_pixel_backend")
    width, height = task.shape
    for step in plan:
        for point in step.get("path", [step] if "x" in step else []):
            require(point["x"] < width and point["y"] < height, "outside_bound_window")
    for step in plan:
        time.sleep(0.7)
        ready()
        action = dict(step, input_kind="raw_input", intent="navigate", delivery_mode="foreground")
        current, _ = task.frame(action)
        require(current["backend"] == previous["backend"], "pixel_backend_changed")
        receipt.append(dict(action=step["action"], delivered=True, frame_changed=(
            current["rgb_sha256"] != previous["rgb_sha256"])))
        previous = current
    time.sleep(1)
    check_live(active)


def run(command, plan, output):
    require(sys.platform == "linux", "isolated_x11_requires_linux")
    require(command and Path(command[0]).is_absolute(), "absolute_application_path_required")
    binary = shutil.which("dcc-cua")
    require(binary and shutil.which("dccmcp") and shutil.which("stagecut"), "runtime_missing")
    plan = parse_plan(plan)
    output = output.resolve()
    output.mkdir(mode=0o700)
    receipt = {"status": "failed", "steps": []}
    try:
        with ExitStack() as stack:
            home = Path(stack.enter_context(tempfile.TemporaryDirectory(prefix="dcc-cua-x11-")))
            env, server = start_server(stack, home, environment=isolated_environment(home))
            env["DCC_MCP_CUA_BINARY"] = str(Path(binary).resolve(strict=True))
            version = json.loads(subprocess.check_output(
                ["dccmcp", "--no-auto-gateway", "--no-update-maintenance", "cua", "--", "manifest"],
                env=env, timeout=15))["version"]
            # StageCut's X11 source list requires a directly visible client.
            # A reparenting window manager would expose a frame with a different XID.
            manager = owned_process(stack, ["dwm"], env, home / "manager.log")
            app = owned_process(stack, command, env, home / "application.log")
            processes = dict(xvfb=server, manager=manager, application=app)
            xid = discover(env, processes)
            binding = dict(provider="dcc-cua", runtime=version, pid=app.pid, hwnd=xid,
                           display=env["DISPLAY"])
            receipt["binding"] = binding
            await_binding(output, binding, processes)
            require(discover(env, processes) == xid, "window_replaced")
            scopes = [dict(action=name, input_kind="raw_input", secret_input=False,
                           authorization_category="raw_input")
                      for name in sorted({step["action"] for step in plan})]
            with WindowTask(binary, version, app.pid, xid, "Private X11 application",
                            methods=("get_window_state", "execute_action"),
                            actions=scopes, local_environment=env) as task:
                check_live(processes)
                task.require_foreground()
                first, _ = task.frame()
                require(first["backend"] == "x11-get-image-exact", "unexpected_pixel_backend")
                with recording(env, output, xid, processes) as active:
                    execute(task, plan, active, receipt["steps"])
            receipt["cleanup"] = task.cleanup
        receipt["status"] = "completed"
    finally:
        with (output / "receipt.json").open("x") as file:
            json.dump(receipt, file, indent=2)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--plan", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("command", nargs=argparse.REMAINDER)
    args = parser.parse_args()
    require(args.command[:1] == ["--"], "expected_application_after_separator")
    run(args.command[1:], json.loads(args.plan.read_text()), args.output)
