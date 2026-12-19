"""Bounded performance trace for a preflighted local dcc-cua Windows window."""

import argparse
import contextlib
import json
import subprocess
import time
from pathlib import Path


def bound_target(binding, receipt):
    """Require the identical task and a native process instance from its successful snapshot."""
    data = receipt["data"]
    ctx = data["task_context"]
    target = binding["target"]
    obs = data["observation"]
    if (
        binding["provider"] != "dcc-cua"
        or ctx["provider"] != "dcc-cua"
        or binding["status"] != "started"
        or receipt["method"] != "snapshot"
        or not binding.get("task_id")
        or binding["task_id"] != ctx["task_id"]
        or not obs.get("observation_id")
    ):
        raise ValueError("A current, successful window snapshot is required")
    for key in ("process_id", "window_handle"):
        if (
            not target[key]
            or target[key] != ctx["target"][key]
            or target[key] != obs[key]
        ):
            raise ValueError("Window binding changed")
    native = obs["capture_provenance"]["native_instance"]
    return (
        target["process_id"],
        target["window_handle"],
        native["process_creation_time_100ns"],
        native["window_thread_id"],
    )


@contextlib.contextmanager
def trace(executable, target, output, seconds=130, *, compositor_pid=None):
    pid, hwnd, born, tid = target
    output = Path(output).resolve()
    stop = output.with_suffix(".stop")
    log = output.with_suffix(".log")
    for path in (stop, log, output, Path(str(output) + ".cpu.csv")):
        if path.exists():
            raise FileExistsError(path)
    with log.open("x", encoding="utf-8") as sink:
        child = subprocess.Popen(
            [
                str(Path(executable).resolve(strict=True)),
                str(pid),
                str(hwnd),
                str(born),
                str(seconds),
                str(output),
                str(stop),
                str(tid),
                *([str(compositor_pid)] if compositor_pid else []),
            ],
            stdin=subprocess.DEVNULL,
            stdout=sink,
            stderr=subprocess.STDOUT,
            creationflags=subprocess.CREATE_NO_WINDOW,
        )
        try:
            deadline = time.monotonic() + 12
            while not any(
                line.startswith("ready ") for line in log.read_text().splitlines()
            ):
                if child.poll() is not None or time.monotonic() >= deadline:
                    raise RuntimeError("ETW trace not ready: " + log.read_text()[-300:])
                time.sleep(0.05)
            yield child
        finally:
            stop.touch()
            # The native helper always owns and stops only its private logger.
            code = child.wait(timeout=15)
            if code != 0:
                raise RuntimeError(
                    f"Trace helper exited {code}: {log.read_text()[-300:]}"
                )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("executable", type=Path)
    parser.add_argument("binding", type=Path)
    parser.add_argument("snapshot", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument(
        "--seconds", type=int, default=90, choices=range(1, 181), metavar="1..180"
    )
    parser.add_argument(
        "--compositor-pid",
        type=int,
        help="Enable anonymous app paths and timing for the verified same-session DWM",
    )
    args = parser.parse_args()
    target = bound_target(
        *(
            json.loads(p.read_text(encoding="utf-8-sig"))
            for p in (args.binding, args.snapshot)
        )
    )
    with trace(
        args.executable,
        target,
        args.output,
        args.seconds,
        compositor_pid=args.compositor_pid,
    ) as child:
        child.wait(timeout=args.seconds + 15)


if __name__ == "__main__":
    main()
