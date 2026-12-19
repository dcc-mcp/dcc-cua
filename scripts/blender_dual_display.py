"""Reproducible Linux X11 Blender worker benchmark and fail-closed receipts."""

import argparse
import builtins
from collections import defaultdict, deque
from contextlib import ExitStack
import hashlib
import json
import os
from pathlib import Path
import re
import secrets
import select
import shutil
import subprocess
import sys
import tempfile
import time


ROOT = Path(__file__).resolve().parents[1]
WORKERS = ("alpha", "bravo")
HEIGHTS = {"alpha": 1, "bravo": 2}
SCHEDULE = ("serial", "parallel", "parallel", "serial")


def read_json(path):
    return json.loads(Path(path).read_text(encoding="utf-8"))


def write_json(path, value):
    path = Path(path)
    temporary = path.with_suffix(path.suffix + ".tmp")
    temporary.write_text(json.dumps(value, indent=2) + "\n", encoding="utf-8")
    temporary.replace(path)


def expected_inventory(worker, round_index):
    return {f"{worker[0]}{r}{p}" for r in range(round_index + 1) for p in range(3)}


def form_keys(worker, round_index, part):
    name = f"{worker[0]}{round_index}{part}"
    return ["F6", "F2", "CTRL+A", *name.upper(), "ENTER", "TAB", "A", "E",
            "ENTER", "G", "Z", str(HEIGHTS[worker]), "ENTER", "TAB", "G", "X",
            str(3 * (part + 1)), "ENTER"]


def overlap_seconds(intervals):
    return max(0, min(row["ended"] for row in intervals)
               - max(row["started"] for row in intervals)) / 1e9


def validate_binding(actual, expected):
    if actual != expected or actual.get("provider") != "dcc-cua":
        raise RuntimeError("Worker target identity changed")
    for key in ("pid", "hwnd"):
        if type(actual.get(key)) is not int or actual[key] <= 0:
            raise RuntimeError("Missing native target identity")
    if not actual.get("runtime") or not actual.get("display"):
        raise RuntimeError("Missing runtime or display identity")


def dispatch_workers(workers, bindings, mode, release, wait):
    """FIFO per display, with independent display queues admitted concurrently."""
    if mode not in ("serial", "parallel"):
        raise ValueError("Unknown scheduling mode")
    queues = defaultdict(deque)
    for worker in workers:
        desktop = bindings[worker]["display"] if mode == "parallel" else "serial"
        queues[desktop].append(worker)
    active = {}
    for desktop, queue in queues.items():
        active[desktop] = queue.popleft()
        release(active[desktop])
    while active:
        for desktop, worker in list(active.items()):
            wait(worker)
            if queues[desktop]:
                active[desktop] = queues[desktop].popleft()
                release(active[desktop])
            else:
                del active[desktop]


def validate_phase(record, bindings, round_index):
    rows = record["workers"]
    if len(rows) != 2 or {row["worker"] for row in rows} != set(WORKERS):
        raise RuntimeError("Missing worker receipt")
    if len({row["worker_pid"] for row in rows}) != 2:
        raise RuntimeError("Worker processes are not independent")
    for row in rows:
        worker = row["worker"]
        validate_binding(row["target"], bindings[worker])
        if row["worker_pid"] in {b["pid"] for b in bindings.values()}:
            raise RuntimeError("Worker reused an application process")
        if row["ended"] <= row["started"] or row.get("status") != "passed":
            raise RuntimeError("Incomplete worker action receipt")
        if round_index is not None and set(row["objects"]) != expected_inventory(worker, round_index):
            raise RuntimeError("Native inventory differs from the action plan")
    overlap = overlap_seconds(rows)
    independent = len({b["display"] for b in bindings.values()}) == 2
    should_overlap = record["mode"] == "parallel" and independent
    if should_overlap != (overlap > 0):
        raise RuntimeError("Observed execution differs from the scheduling contract")
    return overlap


def wait_file(path, processes, timeout=90):
    deadline = time.monotonic() + timeout
    while not path.is_file():
        for process in processes:
            code = process.poll()
            if code is not None:
                raise RuntimeError(
                    f"A native worker exited with code {code} before {path.name}")
        if time.monotonic() >= deadline:
            raise RuntimeError("Timed out waiting for " + path.name)
        time.sleep(0.02)


def traceback_summary(log):
    """Export bounded frame locations and exception types, never arbitrary log text."""
    try:
        with log.open("rb") as stream:
            stream.seek(0, os.SEEK_END)
            stream.seek(max(0, stream.tell() - 16384))
            tail = stream.read(16384).decode("utf-8", errors="replace")
    except OSError:
        return {"status": "unavailable", "lines": []}
    lines = []
    # Only repository script names are public; paths, source lines, exception
    # messages, MCP responses, environment data and application logs are omitted.
    scripts = {path.name for path in (ROOT / "scripts").glob("*.py")}
    for line in tail.splitlines():
        frame = re.fullmatch(r'  File "([^"]+)", line ([0-9]+), in ([\w<>]+)', line)
        if frame:
            name = frame[1].replace("\\", "/").rsplit("/", 1)[-1]
            if name in scripts:
                lines.append(f"{name}:{frame[2]}")
        elif re.fullmatch(r"[A-Za-z_][A-Za-z_0-9]*(Error|Exception)(:.*)?", line):
            name = line.split(":", 1)[0]
            exception = getattr(builtins, name, None)
            if isinstance(exception, type) and issubclass(exception, BaseException):
                lines.append(name)
    return {"status": "available", "lines": lines[-40:]}


def phase_diagnostics(root, phase, workers, observed):
    return {"phase": phase, "workers": {
        worker: {"observed_exit_code": observed.get(worker),
                 "final_exit_code": process.poll(),
                 "log": traceback_summary(root / worker / (phase + ".log"))}
        for worker, process in workers.items()}}


def stop_owned(process):
    if process.poll() is None:
        process.terminate()
        try:
            process.wait(timeout=10)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait(timeout=5)


def owned_process(stack, command, env, log):
    stream = stack.enter_context(log.open("wb"))
    process = subprocess.Popen(command, env=env, stdout=stream, stderr=subprocess.STDOUT)
    stack.callback(stop_owned, process)
    return process


def free_display_number():
    """Skip display numbers already claimed by existing runners or Xvfb."""
    sockets = Path("/tmp/.X11-unix")
    locks = Path("/tmp")
    for number in range(0, 1000):
        if (not (sockets / f"X{number}").exists()
                and not (locks / f".X{number}-lock").exists()):
            return number
    raise RuntimeError("No free private X11 display number")


def read_displayfd_line(read_fd, expected, deadline, wait=None, read_chunk=None):
    """Read Xvfb's display line through its newline before closing the pipe."""
    # Xorg writes the number and its newline in two separate calls to
    # displayfd, then closes that descriptor. Closing the read end after only
    # the digits makes the second write fail with EPIPE and kills Xvfb.
    wait = wait or (lambda remaining: select.select([read_fd], [], [], remaining)[0])
    read_chunk = read_chunk or (lambda: os.read(read_fd, 64))
    line = bytearray()
    while True:
        remaining = deadline - time.monotonic()
        if remaining <= 0 or not wait(remaining):
            raise RuntimeError("Private Xvfb allocation timed out")
        chunk = read_chunk()
        if not chunk:
            raise RuntimeError("Private Xvfb closed displayfd before a complete line")
        line.extend(chunk)
        if len(line) > 64:
            raise RuntimeError("Private Xvfb display line exceeds its bounded length")
        if b"\n" not in line:
            continue
        number, trailing = bytes(line).split(b"\n", 1)
        if trailing:
            raise RuntimeError("Private Xvfb sent data after the display line")
        try:
            text = number.decode("ascii")
        except UnicodeDecodeError as error:
            raise RuntimeError("Private Xvfb sent a non-ASCII display line") from error
        if not text.isdecimal() or text != str(expected):
            raise RuntimeError("Private Xvfb display number differs from the allocation")
        return text


def launch_desktop(stack, lane):
    authority = lane / "private.xauth"
    authority.touch(mode=0o600)
    cookie = secrets.token_hex(16)
    subprocess.run(["xauth", "-f", str(authority), "add", ":0", ".", cookie],
                   check=True, capture_output=True, timeout=10)
    read_fd, write_fd = os.pipe()
    try:
        log = stack.enter_context((lane / "xvfb.log").open("wb"))
        allocated = free_display_number()
        deadline = time.monotonic() + 20
        server = subprocess.Popen(
            ["Xvfb", f":{allocated}", "-displayfd", str(write_fd), "-screen", "0", "1600x1100x24",
             "-nolisten", "tcp", "-noreset", "-auth", str(authority)],
            pass_fds=(write_fd,), stdout=log, stderr=subprocess.STDOUT)
        stack.callback(stop_owned, server)
        os.close(write_fd)
        write_fd = None
        number = read_displayfd_line(read_fd, allocated, deadline)
        if server.poll() is not None:
            raise RuntimeError("Private Xvfb allocation failed")
    finally:
        os.close(read_fd)
        if write_fd is not None:
            os.close(write_fd)
    display = ":" + number
    subprocess.run(["xauth", "-f", str(authority), "add", display, ".", cookie],
                   check=True, capture_output=True, timeout=10)
    env = dict(os.environ, DISPLAY=display, XAUTHORITY=str(authority), XDG_SESSION_TYPE="x11")
    env.pop("WAYLAND_DISPLAY", None)
    env.pop("SESSION_MANAGER", None)
    env.pop("DBUS_SESSION_BUS_ADDRESS", None)
    manager = owned_process(stack, ["openbox", "--sm-disable"], env, lane / "openbox.log")
    deadline = time.monotonic() + 20
    while time.monotonic() < deadline:
        if manager.poll() is not None or server.poll() is not None:
            print(f"private_desktop_exit xvfb={server.poll()} openbox={manager.poll()}", flush=True)
            for log_name in ("xvfb.log", "openbox.log"):
                print(log_name + "\n" + (lane / log_name).read_text(errors="replace")[-2000:], flush=True)
            raise RuntimeError("Private X11 desktop exited")
        if subprocess.run(["wmctrl", "-m"], env=env, capture_output=True, timeout=5).returncode == 0:
            return env
        time.sleep(0.05)
    raise RuntimeError("Private window manager did not become ready")


def launch_blender(stack, lane, env, blender, version):
    env = dict(env, BLENDER_USER_CONFIG=str(lane / "config"), DCC_CUA_DUAL_LANE=str(lane))
    process = owned_process(stack, [str(blender), "--factory-startup", "-noaudio",
        "--window-geometry", "95", "65", "1260", "790", "--python-exit-code", "1",
        "--python", str(ROOT / "scripts/fixtures/blender_dual_display_fixture.py")],
        env, lane / "blender.log")
    wait_file(lane / "ready", [process])
    pid = int((lane / "pid").read_text())
    if pid != process.pid:
        raise RuntimeError("Blender fixture PID differs from its owned process")
    deadline = time.monotonic() + 20
    while time.monotonic() < deadline:
        rows = subprocess.check_output(["wmctrl", "-lp"], env=env, text=True, timeout=5).splitlines()
        windows = [int(parts[0], 16) for row in rows
                   if len(parts := row.split()) >= 3 and parts[2] == str(pid)]
        if len(windows) == 1:
            binding = dict(provider="dcc-cua", runtime=version, pid=pid,
                           hwnd=windows[0], display=env["DISPLAY"], worker=lane.name)
            print(" ".join(f"{key}={value}" for key, value in binding.items()), flush=True)
            write_json(lane / "binding.json", binding)
            write_json(lane / "environment.json", {k: env[k] for k in
                       ("DISPLAY", "XAUTHORITY", "XDG_SESSION_TYPE")})
            return binding
        time.sleep(0.05)
    raise RuntimeError("Blender has no unique native window")


def run_phase(root, binary, bindings, phase, mode, round_index, diagnostics=None):
    workers, observed = {}, {}
    try:
        with ExitStack() as stack:
            try:
                return execute_phase(stack, root, binary, bindings, phase, mode,
                                     round_index, workers)
            finally:
                # Snapshot before ExitStack terminates still-running peers.
                observed.update((worker, process.poll())
                                for worker, process in workers.items())
    finally:
        if diagnostics is not None:
            diagnostics.mkdir(parents=True, exist_ok=True)
            write_json(diagnostics / (phase + ".json"),
                       phase_diagnostics(root, phase, workers, observed))


def execute_phase(stack, root, binary, bindings, phase, mode, round_index, workers):
    started = time.monotonic_ns()
    for worker in WORKERS:
        lane = root / worker
        env = dict(os.environ, **read_json(lane / "environment.json"),
                   DCC_CUA_DUAL_LANE=str(lane), DCC_CUA_BINARY=str(binary),
                   DCC_CUA_PHASE=phase)
        env.pop("WAYLAND_DISPLAY", None)
        workers[worker] = owned_process(stack,
            [sys.executable, "-B", str(ROOT / "scripts/blender_dual_display_worker.py")],
            env, lane / (phase + ".log"))
    for worker in WORKERS:
        wait_file(root / f"{phase}-{worker}.ready", list(workers.values()))
    ready = time.monotonic_ns()
    dispatch_workers(WORKERS, bindings, mode,
        lambda worker: (root / f"{phase}-{worker}.go").touch(exist_ok=False),
        lambda worker: wait_file(root / f"{phase}-{worker}.done", [workers[worker]]))
    for worker in WORKERS:
        wait_file(root / f"{phase}-{worker}.result", [workers[worker]])
    for process in workers.values():
        if process.wait(timeout=30) != 0:
            raise RuntimeError("Worker connection cleanup failed")
    closed = time.monotonic_ns()
    rows = [read_json(root / f"{phase}-{worker}.result") for worker in WORKERS]
    action_start = min(row["started"] for row in rows)
    action_end = max(row["ended"] for row in rows)
    record = dict(phase=phase, mode=mode, workers=rows,
                  connection_setup_seconds=(ready - started) / 1e9,
                  post_barrier_preparation_seconds=(action_start - ready) / 1e9,
                  action_window_seconds=(action_end - action_start) / 1e9,
                  connection_cleanup_seconds=(closed - action_end) / 1e9)
    record["overlap_seconds"] = validate_phase(record, bindings, round_index)
    print(json.dumps({key: value for key, value in record.items() if key != "workers"}), flush=True)
    return record


def independent_reopen(blender, lane):
    started = time.monotonic_ns()
    report = lane / "reopened.json"
    with (lane / "reopen.log").open("wb") as log:
        result = subprocess.run([str(blender), "--background", "--factory-startup",
            "--disable-autoexec", "--python-exit-code", "1", "--python",
            str(ROOT / "scripts/fixtures/blender_dual_display_reopen.py"), "--", str(lane)],
            stdout=log, stderr=subprocess.STDOUT, timeout=90)
    if result.returncode != 0 or not report.is_file():
        raise RuntimeError("Independent Blender reopen failed for " + lane.name)
    value = read_json(report)
    if value.get("passed") is not True or value.get("worker") != lane.name:
        raise RuntimeError("Incomplete independent native geometry report")
    value.update(exit_code=result.returncode, elapsed_seconds=(time.monotonic_ns() - started) / 1e9)
    return value


def file_hash(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--blender", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--keep-root", action="store_true")
    parser.add_argument("--confirmation-file", type=Path,
                        help="Wait after publishing both bindings, before any UI access")
    args = parser.parse_args()
    if not sys.platform.startswith("linux"):
        raise RuntimeError("This native benchmark requires Linux X11")
    for name in ("Xvfb", "xauth", "openbox", "wmctrl"):
        if not shutil.which(name):
            raise RuntimeError("Missing Linux dependency " + name)
    binary, blender = args.binary.resolve(strict=True), args.blender.resolve(strict=True)
    manifest = json.loads(subprocess.check_output([str(binary), "manifest"], text=True, timeout=15))
    version = manifest["version"]
    root = Path(tempfile.mkdtemp(prefix="dcc-cua-dual-display-"))
    args.output.parent.mkdir(parents=True, exist_ok=True)
    if args.output.exists() or (args.confirmation_file and args.confirmation_file.exists()):
        root.rmdir()
        raise RuntimeError("Use fresh output and confirmation paths for each attempt")
    summary = dict(schema="dcc-cua.dual-display-blender.v1", status="failed",
                   platform="linux-x11", provider="dcc-cua", runtime=version,
                   runtime_sha256=file_hash(binary), phases=[], host_model_usage=None)
    summary["blender"] = subprocess.check_output([str(blender), "--version"], text=True, timeout=15).splitlines()[0]
    started = time.monotonic_ns()
    try:
        with ExitStack() as stack:
            bindings = {}
            for worker in WORKERS:
                lane = root / worker
                lane.mkdir()
                env = launch_desktop(stack, lane)
                bindings[worker] = launch_blender(stack, lane, env, blender, version)
            if len({b["display"] for b in bindings.values()}) != 2:
                raise RuntimeError("The native benchmark requires two separate displays")
            summary["bindings"] = bindings
            summary["application_startup_seconds"] = (time.monotonic_ns() - started) / 1e9
            print("bindings_ready", flush=True)
            confirmation_start = time.monotonic_ns()
            if args.confirmation_file:
                wait_file(args.confirmation_file, [], timeout=180)
            summary["confirmation_wait_seconds"] = (time.monotonic_ns() - confirmation_start) / 1e9
            for index, mode in enumerate(SCHEDULE):
                summary["phases"].append(run_phase(
                    root, binary, bindings, mode + str(index), mode, index,
                    args.output.with_suffix(".diagnostics")))
                write_json(args.output, summary)
            for worker in WORKERS:
                shutil.copy2(root / worker / "manual.blend", root / worker / "baseline.blend")
            summary["pointer"] = run_phase(
                root, binary, bindings, "pointer", "parallel", None,
                args.output.with_suffix(".diagnostics"))
            holds = []
            for row in summary["pointer"]["workers"]:
                drag = next(event for event in row["pointer"]["native_events"] if event["action"] == "drag")
                if any(event["pid"] != row["target"]["pid"] for event in drag["events"]):
                    raise RuntimeError("Native pointer events changed their target process")
                holds.append(drag["held_interval"])
            summary["pointer"]["native_held_overlap_seconds"] = overlap_seconds(holds)
            if summary["pointer"]["native_held_overlap_seconds"] <= 0:
                raise RuntimeError("Native held pointer intervals did not overlap")
            summary["reopened"] = {worker: independent_reopen(blender, root / worker) for worker in WORKERS}
            summary["status"] = "passed"
            summary["timing_scope"] = "Action round trips include native post-observations and readback fences"
            summary["same_display_native_run"] = False
    except BaseException as error:
        summary["error_type"] = type(error).__name__
        raise
    finally:
        summary["total_seconds"] = (time.monotonic_ns() - started) / 1e9
        write_json(args.output, summary)
        if args.keep_root:
            print("private_diagnostics=" + str(root), flush=True)
        else:
            shutil.rmtree(root)


if __name__ == "__main__":
    main()
