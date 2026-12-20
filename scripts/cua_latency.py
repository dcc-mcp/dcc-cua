"""Measure owned MCP protocol processes or analyze existing native traces and benchmark history.

No tool calls, target discovery, screenshots, or input are performed by this runner.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import math
import platform
import queue
import re
import subprocess
import sys
import threading
import time
import uuid
from collections import Counter, defaultdict
from contextlib import closing
from pathlib import Path
from statistics import median

if __package__:
    from . import cua_operations
elif sys.flags.isolated:
    # Direct script execution with -I omits even the trusted sibling module.
    sys.path.insert(0, str(Path(__file__).resolve().parent))
    try:
        import cua_operations
    finally:
        sys.path.pop(0)
else:
    import cua_operations

SCHEMA = "dcc-cua.latency.v1"
MIN_TAIL_SAMPLES = 100
STAGES = ("startup", "queue", "capture", "uia", "action", "verification", "end_to_end", "cleanup")


def percentile(values, quantile):
    """Nearest rank: keep the original observations, including tail outliers."""
    ordered = sorted(values)
    return ordered[max(0, math.ceil(len(ordered) * quantile) - 1)]


def summarize(report):
    if report.get("schema") != SCHEMA:
        raise ValueError("unsupported latency schema")
    boundary = report.get("boundary")
    if boundary not in ("mcp_protocol", "native_task"):
        raise ValueError("boundary must be mcp_protocol or native_task")
    groups = defaultdict(list)
    for sample in report["samples"]:
        phase, stage, outcome = (sample.get(key) for key in ("phase", "stage", "outcome"))
        if phase not in ("cold", "warm") or stage not in STAGES:
            raise ValueError("invalid phase or stage")
        if outcome not in ("success", "error", "timeout"):
            raise ValueError("invalid outcome")
        duration = sample.get("duration_ms")
        if isinstance(duration, bool) or not isinstance(duration, (int, float)) or not math.isfinite(duration) or duration < 0:
            raise ValueError("duration_ms must be finite and nonnegative")
        if boundary == "native_task":
            binding = sample.get("binding", {})
            if not isinstance(binding, dict):
                raise ValueError("binding must be an object")
            if not isinstance(sample.get("scenario"), str) or not sample["scenario"].strip():
                raise ValueError("native sample requires a scenario")
            if not isinstance(sample.get("trial_id"), str) or not sample["trial_id"].strip():
                raise ValueError("native sample requires a trial_id")
            for key in ("runtime", "pid", "process_birth", "hwnd", "observation_mode", "width", "height"):
                if key not in binding or binding[key] is None:
                    raise ValueError(f"native sample requires binding.{key}")
            if binding.get("provider") != "dcc-cua":
                raise ValueError("native sample requires provider=dcc-cua")
            for key in ("pid", "hwnd", "width", "height"):
                if type(binding[key]) is not int or binding[key] <= 0:
                    raise ValueError(f"native binding.{key} must be a positive integer")
            for key in ("runtime", "process_birth", "observation_mode"):
                if not isinstance(binding[key], str) or not binding[key].strip():
                    raise ValueError(f"native binding.{key} must be nonempty")
            for key, length in (("source_revision", 40), ("binary_sha256", 64)):
                if not re.fullmatch(f"[0-9a-f]{{{length}}}", str(binding.get(key, ""))):
                    raise ValueError(f"native binding.{key} requires a full lowercase hash")
        else:
            binding = {}
            if stage not in ("startup", "end_to_end", "cleanup"):
                raise ValueError("protocol probe cannot measure native stages")
        # Never pool different targets, dimensions, runtime versions or modes.
        key = (phase, stage, sample.get("scenario", "protocol"), json.dumps(binding, sort_keys=True))
        groups[key].append(sample)
    result = []
    for (phase, stage, scenario, binding), samples in sorted(groups.items()):
        successes = [s["duration_ms"] for s in samples if s["outcome"] == "success"]
        result.append({
            "phase": phase, "stage": stage, "scenario": scenario, "binding": json.loads(binding),
            "attempts": len(samples), "successes": len(successes),
            "errors": sum(s["outcome"] == "error" for s in samples),
            "timeouts": sum(s["outcome"] == "timeout" for s in samples),
            "p50_ms": percentile(successes, .50) if successes else None,
            "p95_ms": percentile(successes, .95) if successes else None,
            "max_ms": max(successes) if successes else None,
            "tail_sample_warning": len(successes) < MIN_TAIL_SAMPLES,
        })
    return {
        "schema": SCHEMA, "boundary": boundary, "percentile_method": "nearest_rank",
        "groups": result,
        "unmeasured_stages": [stage for stage in STAGES if not any(s["stage"] == stage for s in report["samples"])],
        "notes": ["Percentiles include successful attempts only; inspect errors and timeouts separately.",
                  "Stage percentiles must not be summed or subtracted to infer end-to-end percentiles.",
                  "Cold means a fresh process/task, not a cold OS file cache.",
                  "Fewer than 100 successes provides sparse tail evidence."],
    }


HISTORY_STEPS = cua_operations.HISTORY_STEPS
HISTORY_METRICS = cua_operations.HISTORY_METRICS
HistoryError = cua_operations.HistoryError


def _snapshot_identity(path):
    # immutable=1 deliberately ignores journals. Never use it on a live ledger.
    if not path.is_file() or any(Path(str(path) + suffix).exists()
                                 for suffix in ("-wal", "-shm", "-journal")):
        raise HistoryError("expected a closed snapshot")
    info = path.stat()
    return info.st_ino, info.st_size, info.st_mtime_ns


def _valid_times(values):
    return all(type(value) is int and 0 <= value <= cua_operations.MAX_MICROS for value in values)


def _eligible_history_run(run, samples, steps):
    # Recheck the stored evidence rather than trusting a success label alone.
    return (
        run["state"] == "ok" and run["stage"] is None
        and all(run[k] == 1 for k in ("complete", "closed", "recording_ok", "recorded"))
        and run["host"] == "matched" and run["errors"] == 0
        and run["native_actions"] == run["readbacks"] == steps
        and run["observations"] == cua_operations.expected_observations(steps)
        and _valid_times(run[k] for k in ("startup_us", "initial_us", "sequence_us"))
        and len(samples) == steps
        # The three measured intervals are rounded independently to microseconds.
        and all(row["confirmed"] == 1 and _valid_times(row[2:])
                and row["verified_us"] + 2 >= sum(row[2:5]) for row in samples)
        and sum(row["verified_us"] for row in samples) <= run["sequence_us"] + steps
    )


def _paired_history(db, scenario, metric, binary):
    steps = HISTORY_STEPS[scenario]
    column = metric.removesuffix("_ms") + "_us"
    failure_stages, native_history = Counter(), Counter()
    states, attempted, unconfirmed = Counter(), Counter(), Counter()
    times = {"refresh": [], "reuse": []}
    builds = set()
    # Start with runs so startup failures without any samples stay visible.
    runs = db.execute("""
        SELECT source, version, fingerprint, state, stage, complete, closed, recording_ok, recorded,
               host, native_actions, observations, readbacks, errors, startup_us, initial_us, sequence_us
        FROM runs WHERE scenario = ? AND (? IS NULL OR fingerprint = ?)
    """, (scenario, binary, binary))
    for run in runs:
        if (run["state"] not in ("ok", "failed", "pending", "no_video")
                or not re.fullmatch(r"[0-9]{1,4}(?:\.[0-9]{1,4}){2}", run["version"])
                or not all(re.fullmatch(r"[0-9a-f]{64}", run[k]) for k in ("source", "fingerprint"))):
            raise HistoryError("unsupported run")
        builds.add((run["version"], run["fingerprint"]))
        if len(builds) > 1:
            raise HistoryError("mixed runtime versions or binaries, select one build with --binary-sha256")
        host = run["host"]
        native_history[host if host in ("matched", "absent", "not_verified") else "unknown"] += 1
        stage = run["stage"]
        if stage is not None:
            failure_stages[stage if stage in cua_operations.FAILURE_STAGES else "unknown"] += 1
        samples = db.execute("""
            SELECT step, confirmed, prepare_us, action_us, verification_us, verified_us
            FROM samples WHERE source = ? ORDER BY step LIMIT ?
        """, (run["source"], steps + 1)).fetchall()
        ok = _eligible_history_run(run, samples, steps)
        state = run["state"]
        states["inconsistent" if state == "ok" and not ok else state] += 1
        for index, row in enumerate(samples):
            if row["step"] != index or index >= steps or row["confirmed"] not in (0, 1):
                raise HistoryError("invalid step sequence")
            lane = cua_operations.ABBA[index % 4]
            attempted[lane] += 1
            unconfirmed[lane] += 1 - row["confirmed"]
            if ok:
                times[lane].append(row[column])

    total = sum(states.values())
    eligible = states["ok"]
    if not total:
        raise HistoryError("no matching runs")
    result = dict(scenario=scenario, metric=metric, runs=total, eligible_runs=eligible,
                  states=dict(states), failure_stages=dict(failure_stages), native_history=dict(native_history),
                  percentile_method="median_p50_nearest_rank_p95", change_ms=None)
    for lane, values in times.items():
        result[lane] = dict(attempted=attempted[lane], confirmed=attempted[lane] - unconfirmed[lane],
                            unconfirmed=unconfirmed[lane],
                            not_attempted=total * steps // 2 - attempted[lane], samples=len(values),
                            p50_ms=median(values) / 1000 if values else None,
                            p95_ms=percentile(values, .95) / 1000 if values else None)
    if total != eligible:
        result["verdict"] = "blocked_by_incomplete_evidence"
    elif min(map(len, times.values())) < MIN_TAIL_SAMPLES:
        result["verdict"] = "insufficient_samples"
    else:
        result["verdict"] = "descriptive_only"
        result["change_ms"] = {
            p: round(result["reuse"][p + "_ms"] - result["refresh"][p + "_ms"], 4)
            for p in ("p50", "p95")
        }
    return result


def compare_history(path, scenario, metric="verified_ms", binary=None):
    """Compare both routes of the same runs. Never scan a diagnostics directory."""
    import sqlite3

    if scenario not in HISTORY_STEPS or metric not in HISTORY_METRICS:
        raise HistoryError("unknown scenario or metric")
    if binary is not None and not re.fullmatch(r"[0-9a-f]{64}", binary):
        raise HistoryError("invalid binary selector")
    path = path.resolve(strict=True)
    identity = _snapshot_identity(path)
    with closing(sqlite3.connect(path.as_uri() + "?mode=ro&immutable=1", uri=True)) as db:
        db.row_factory = sqlite3.Row
        db.execute("PRAGMA query_only=ON")
        db.execute("PRAGMA trusted_schema=OFF")
        db.execute("PRAGMA temp_store=MEMORY")
        if (db.execute("PRAGMA application_id").fetchone()[0] != cua_operations.APPLICATION_ID
                or db.execute("PRAGMA user_version").fetchone()[0] != cua_operations.SCHEMA_VERSION):
            raise HistoryError("unsupported history format")
        result = _paired_history(db, scenario, metric, binary)
    if _snapshot_identity(path) != identity:
        raise HistoryError("snapshot changed")
    return result


class ProtocolProcess:
    """One owned child; EOF first, bounded fallback only for this exact child."""

    def __init__(self, command, timeout, *, env=None, max_response_bytes=1024 * 1024):
        self.timeout = timeout
        self.max_response_bytes = max_response_bytes
        self.reap_timeout = None
        self.responses = queue.Queue()
        self._reader_closed = False
        self._reader_close_error = None
        self.reader = threading.Thread(target=self._read, daemon=True)
        self.request_id = 0
        self.process = subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                        stderr=subprocess.DEVNULL, env=env, bufsize=64 * 1024)

    def start_reader(self):
        self.reader.start()

    def _read(self):
        try:
            while line := self.process.stdout.readline(self.max_response_bytes + 1):
                if len(line) > self.max_response_bytes:
                    self.responses.put(ValueError("oversized protocol response"))
                    return
                self.responses.put(json.loads(line))
        except (OSError, ValueError):
            self.responses.put(ValueError("invalid protocol response"))
        finally:
            # A slow child or inherited pipe can outlive close()'s bounded
            # join. The reader owns its stream and releases it on late EOF.
            try:
                self.process.stdout.close()
                self._reader_closed = True
            except OSError as error:
                self._reader_close_error = type(error).__name__
            self.responses.put(EOFError("protocol output closed"))

    def request(self, method, params=None):
        self.request_id += 1
        message = {"jsonrpc": "2.0", "id": self.request_id, "method": method}
        if params is not None:
            message["params"] = params
        self.process.stdin.write((json.dumps(message) + "\n").encode())
        self.process.stdin.flush()
        try:
            response = self.responses.get(timeout=self.timeout)
        except queue.Empty:
            raise TimeoutError("protocol response timed out") from None
        if isinstance(response, Exception):
            raise response
        if not isinstance(response, dict) or response.get("jsonrpc") != "2.0" or response.get("id") != self.request_id or "error" in response or "result" not in response:
            raise ValueError("uncorrelated or failed protocol response")
        return response["result"]

    def initialized(self):
        self.process.stdin.write(b'{"jsonrpc":"2.0","method":"notifications/initialized"}\n')
        self.process.stdin.flush()

    def close(self):
        started = time.perf_counter_ns()
        errors = []
        eof_exit = True
        exit_confirmed = False
        try:
            self.process.stdin.close()
        except OSError as error:
            errors.append(type(error).__name__)
        try:
            self.process.wait(timeout=self.timeout)
            exit_confirmed = True
        except subprocess.TimeoutExpired:
            eof_exit = False
            try:
                # Only the exact child owned by this trial may be terminated.
                self.process.kill()
                # Termination is asynchronous on Windows. The EOF deadline
                # already failed. Give this exact process its own bounded
                # teardown budget without counting the exit as graceful.
                self.process.wait(timeout=getattr(self, "reap_timeout", None) or self.timeout)
                exit_confirmed = True
            except (OSError, subprocess.TimeoutExpired) as error:
                errors.append(type(error).__name__)
        except OSError as error:
            errors.append(type(error).__name__)
        # Do not close a stream underneath an unresolved reader or block on its lock.
        if self.reader.ident is not None:
            # A confirmed child exit leaves only a buffered tail to drain.
            # A grandchild retaining the pipe must not consume an entire RPC
            # timeout or be treated as a clean close.
            budget = min(self.timeout, 1.0) if exit_confirmed else self.timeout
            if not eof_exit and exit_confirmed and getattr(self, "reap_timeout", None):
                # Forced termination can finish before the redirected pipe
                # reports EOF on Windows. Never extend a successful shutdown.
                budget = min(self.reap_timeout, 15.0)
            self.reader.join(timeout=budget)
        if self.reader.is_alive():
            errors.append("ReaderUnresolved")
        elif getattr(self, "_reader_close_error", None):
            errors.append(self._reader_close_error)
        elif not getattr(self, "_reader_closed", False):
            try:
                self.process.stdout.close()
            except OSError as error:
                errors.append(type(error).__name__)
        clean = eof_exit and exit_confirmed and self.process.returncode == 0 and not errors
        return clean, (time.perf_counter_ns() - started) / 1e6, errors, exit_confirmed


def probe(command, trials, warm_samples, timeout, expected_version, *,
          startup_timeout=None, cleanup_timeout=None):
    """Separate slow interpreter initialization and EOF from warm RPC limits."""
    startup = timeout if startup_timeout is None else startup_timeout
    cleanup = timeout if cleanup_timeout is None else cleanup_timeout
    if any(type(t) not in (int, float) or not 0 < t < float("inf")
           for t in (startup, timeout, cleanup)):
        raise ValueError("expected positive finite protocol timeouts")
    samples, children = [], []
    aborted = False
    for trial in range(trials):
        started = time.perf_counter_ns()
        trial_id = str(uuid.uuid4())
        child = None

        def record(phase, stage, began, outcome="success", reason=None, *, current_trial=trial_id):
            samples.append({"trial_id": current_trial, "phase": phase, "stage": stage,
                            "duration_ms": (time.perf_counter_ns() - began) / 1e6,
                            "outcome": outcome, "reason": reason})

        phase, stage = "cold", "startup"
        try:
            child = ProtocolProcess(command, startup)
            children.append({"trial_id": trial_id, "pid": child.process.pid})
            child.start_reader()
            result = child.request("initialize", {"protocolVersion": "2024-11-05", "capabilities": {},
                                                 "clientInfo": {"name": "dcc-cua-latency", "version": "1"}})
            info = result.get("serverInfo") if isinstance(result, dict) else None
            if not isinstance(info, dict) or info.get("version") != expected_version:
                raise ValueError("runtime version mismatch")
            child.initialized()
            child.timeout = timeout
            record(phase, stage, started)
            for _ in range(warm_samples):
                phase, stage = "warm", "end_to_end"
                started = time.perf_counter_ns()
                if child.request("ping") != {}:
                    raise ValueError("unexpected ping result")
                record(phase, stage, started)
        except (EOFError, ValueError, OSError, TimeoutError, RuntimeError) as error:
            record(phase, stage, started, "timeout" if isinstance(error, TimeoutError) else "error", type(error).__name__)
            if child is None:
                aborted = True
        finally:
            if child is not None:
                cleanup_started = time.perf_counter_ns()
                try:
                    child.timeout = cleanup
                    child.reap_timeout = max(startup, cleanup)
                    clean, elapsed, errors, exit_confirmed = child.close()
                except (OSError, subprocess.TimeoutExpired) as error:
                    clean, exit_confirmed = False, False
                    elapsed = (time.perf_counter_ns() - cleanup_started) / 1e6
                    errors = [type(error).__name__]
                children[-1].update(eof_exit=clean, exit_confirmed=exit_confirmed)
                samples.append({"trial_id": trial_id, "phase": "cold", "stage": "cleanup",
                                "duration_ms": elapsed, "outcome": "success" if clean else "error",
                                "errors": errors, "exit_confirmed": exit_confirmed})
                if not exit_confirmed or errors:
                    aborted = True
        if aborted:
            break
    return {"schema": SCHEMA, "boundary": "mcp_protocol", "samples": samples, "children": children,
            "runtime_version": expected_version, "host": platform.platform(),
            "trials": trials, "run_aborted": aborted,
            "timeout_seconds": {"startup": startup, "request": timeout, "cleanup": cleanup,
                                "reap": max(startup, cleanup)},
            "warm_samples_per_process": warm_samples,
            "measurement": "spawn-to-initialize response; warm ping round trip; EOF-to-exit",
            "excludes": ["model", "Agent Host", "native Host startup", "queue", "capture", "uia", "action", "verification"]}


def positive_int(value):
    number = int(value)
    if number < 1:
        raise argparse.ArgumentTypeError("must be positive")
    return number


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    measure = commands.add_parser("protocol")
    measure.add_argument("--binary", type=Path, required=True)
    measure.add_argument("--expected-sha256", required=True)
    measure.add_argument("--expected-version", required=True)
    measure.add_argument("--trials", type=positive_int, default=30)
    measure.add_argument("--warm-samples", type=positive_int, default=10)
    measure.add_argument("--timeout", type=positive_int, default=10)
    measure.add_argument("--startup-timeout", type=positive_int, help="initialize response budget, defaults to --timeout")
    measure.add_argument("--cleanup-timeout", type=positive_int, help="EOF exit budget, defaults to --timeout")
    measure.add_argument("--output", type=Path, required=True)
    analyze = commands.add_parser("summarize")
    analyze.add_argument("input", type=Path)
    project = commands.add_parser("import-history", allow_abbrev=False,
                                  help="project one authorized operations report")
    project.add_argument("input", type=Path)
    project.add_argument("--output", required=True, type=Path, help="unused SQLite snapshot path")
    project.add_argument("--decisions", type=Path, help="explicit same-run benchmark decisions file")
    project.add_argument("--recording", type=Path, help="explicit same-run response.mp4 (metadata only)")
    history = commands.add_parser("compare-history", help="compare paired ABBA routes in a closed CUA1 snapshot")
    history.add_argument("input", type=Path)
    history.add_argument("--scenario", required=True, help=" | ".join(HISTORY_STEPS))
    history.add_argument("--metric", default="verified_ms", choices=HISTORY_METRICS)
    history.add_argument("--binary-sha256", help="select one runtime build by its full lowercase digest")
    args = parser.parse_args()
    if args.command in ("import-history", "compare-history"):
        import sqlite3

        try:
            if args.command == "import-history":
                result = cua_operations.import_snapshot(args.input, args.output,
                                                        decisions=args.decisions, recording=args.recording)
            else:
                result = compare_history(args.input, args.scenario, args.metric, args.binary_sha256)
        except KeyboardInterrupt:
            print("Interrupted. Check for a published snapshot before retrying.", file=sys.stderr)
            return 130
        except HistoryError as error:
            print(error, file=sys.stderr)
            return 2
        except (OSError, sqlite3.Error, ValueError, TypeError, RuntimeError, OverflowError):
            # Paths, identifiers and database-provided diagnostics stay private.
            print("Invalid benchmark input or unavailable snapshot storage.", file=sys.stderr)
            return 2
        print(json.dumps(result, indent=2, allow_nan=False))
        return 0
    if args.command == "summarize":
        print(json.dumps(summarize(json.loads(args.input.read_text(encoding="utf-8"))), indent=2))
        return 0
    binary = args.binary.resolve(strict=True)
    digest = hashlib.sha256(binary.read_bytes()).hexdigest()
    if digest != args.expected_sha256.lower():
        parser.error("binary SHA256 mismatch")
    # Reserve before launching any process; never overwrite another run's evidence.
    with args.output.open("x", encoding="utf-8") as output:
        # Connection diagnostics must not prune or overwrite other owners' records.
        diagnostics = args.output.with_name(args.output.name + ".connections")
        diagnostics.mkdir(mode=0o700, exist_ok=False)
        report = probe([str(binary), "mcp-server", "--diagnostics-dir", str(diagnostics.resolve())],
                       args.trials, args.warm_samples, args.timeout, args.expected_version,
                       startup_timeout=args.startup_timeout, cleanup_timeout=args.cleanup_timeout)
        report["binary_sha256"] = digest
        report["runner_sha256"] = hashlib.sha256(Path(__file__).read_bytes()).hexdigest()
        report["binary_unchanged"] = hashlib.sha256(binary.read_bytes()).hexdigest() == digest
        report["summary"] = summarize(report)
        json.dump(report, output, indent=2, allow_nan=False)
    print(json.dumps(report["summary"], indent=2))
    return 0 if report["binary_unchanged"] and all(s["outcome"] == "success" for s in report["samples"]) else 1


if __name__ == "__main__":
    raise SystemExit(main())
