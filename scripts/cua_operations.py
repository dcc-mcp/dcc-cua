"""Project one explicitly authorized two-target operations report into a new CUA1 snapshot."""
from __future__ import annotations

import hashlib
import json
import os
import re
import stat
import tempfile
from contextlib import closing
from datetime import datetime
from decimal import Decimal, DecimalException, Inexact, localcontext
from pathlib import Path

APPLICATION_ID = 0x43554131
SCHEMA_VERSION = 1
HISTORY_STEPS = {"native-two-target-v1": 12, "native-two-target-204-v1": 204}
HISTORY_METRICS = ("prepare_ms", "action_ms", "verification_ms", "verified_ms")
ABBA = ("refresh", "reuse", "reuse", "refresh")
FAILURE_STAGES = {"start", "initial_read", "stagecut", "extra_read", "action", "verification"}
RUN_TIMES = ("startup_ms", "initial_read_ms", "sequence_ms")
VERSION = r"(?:0|[1-9][0-9]{0,3})(?:\.(?:0|[1-9][0-9]{0,3})){2}"
MAX_BYTES = 128 * 1024
MAX_MICROS = 3_600_000_000

SCHEMA = f"""
    PRAGMA application_id={APPLICATION_ID};
    PRAGMA user_version={SCHEMA_VERSION};
    CREATE TABLE runs(
        source TEXT PRIMARY KEY, scenario TEXT NOT NULL, utc TEXT NOT NULL, version TEXT NOT NULL,
        fingerprint TEXT NOT NULL, complete INTEGER, closed INTEGER, recording_ok INTEGER, stage TEXT,
        startup_us INTEGER, initial_us INTEGER, sequence_us INTEGER, host TEXT,
        native_actions INTEGER, observations INTEGER, readbacks INTEGER, errors INTEGER,
        capture_preparation_us INTEGER, recorded INTEGER, state TEXT, UNIQUE(scenario,utc,fingerprint)
    ) STRICT;
    CREATE TABLE samples(
        source TEXT REFERENCES runs(source) ON DELETE CASCADE, step INTEGER, confirmed INTEGER,
        prepare_us INTEGER, action_us INTEGER, verification_us INTEGER, verified_us INTEGER,
        PRIMARY KEY(source,step)
    ) STRICT;
    CREATE INDEX run_dates ON runs(utc,version);
"""


class HistoryError(ValueError):
    """Fixed diagnostics only. Never embed database values or filenames."""


def _check(condition, message="invalid benchmark report"):
    if not condition:
        raise HistoryError(message)


def _unique(pairs):
    obj = dict(pairs)
    _check(len(obj) == len(pairs), "duplicate JSON field")
    return obj


def _metadata(path):
    info = path.lstat()
    attrs = getattr(info, "st_file_attributes", 0)
    _check(not stat.S_ISLNK(info.st_mode) and not (attrs & stat.FILE_ATTRIBUTE_REPARSE_POINT),
           "linked evidence is not supported")
    return info


def _regular(path):
    info = _metadata(path)
    _check(stat.S_ISREG(info.st_mode), "expected a regular file")
    return info


def _read(path):
    info = _regular(path)
    _check(info.st_size <= MAX_BYTES, "oversized report")
    with path.open("rb") as stream:
        _check(os.path.samestat(info, os.fstat(stream.fileno())), "report changed")
        raw = stream.read(MAX_BYTES + 1)
    after = _regular(path)
    _check(os.path.samestat(info, after) and len(raw) == info.st_size == after.st_size
           and after.st_mtime_ns == info.st_mtime_ns, "report changed")
    try:
        return json.loads(raw.decode("utf-8-sig"), object_pairs_hook=_unique, parse_float=Decimal)
    except (DecimalException, RecursionError, ValueError):
        raise HistoryError("invalid or duplicate JSON data") from None


def _fields(data, required, optional=()):
    _check(type(data) is dict and required <= data.keys() <= required.union(optional),
           "unknown or missing report fields")


def _micros(data, key):
    if key not in data:
        return None
    value = data[key]
    _check(type(value) in (int, Decimal) and 0 <= value <= MAX_MICROS // 1000, "invalid duration")
    # Preserve integer microseconds. Do not round a malformed input into range.
    try:
        with localcontext() as ctx:
            ctx.traps[Inexact] = True
            return int((Decimal(value) * 1000).to_integral_exact())
    except DecimalException:
        raise HistoryError("invalid duration precision") from None


def _sample(row, index):
    _fields(row, {"n", "route", "confirmed"}, HISTORY_METRICS)
    _check(type(row["n"]) is int and row["n"] == index + 1 and row["route"] == ABBA[index % 4],
           "invalid step order or route")
    _check(type(row["confirmed"]) is bool)
    times = tuple(_micros(row, field) for field in HISTORY_METRICS)
    if None in times:
        _check(not row["confirmed"] and all(v is None for v in times[times.index(None):]),
               "incomplete timing prefix")
    else:
        _check(times[3] + 2 >= sum(times[:3]), "inconsistent verified duration")
    return (int(row["confirmed"]), *times)


def _uint_fields(data, keys, bits):
    _check(all(type(data[k]) is int and 0 <= data[k] < 2**bits for k in keys.split()),
           "invalid native counters")


def expected_observations(steps):
    # Initial read, one extra read on each refresh, and every post-action readback.
    return 1 + steps // 2 + steps


def _native(path, directory, version, steps):
    if path is None:
        return ("absent", None, None, None, None)
    folder = directory / "history" / "decisions"
    _check(path.absolute().parent == folder and path.match("mcp-connection-*.json"),
           "expected the same run's decisions file")
    _metadata(folder.parent)
    _metadata(folder)
    doc = _read(path)
    _fields(doc, set("schema version revision updated_ms discarded model images output_bytes rows".split()))
    _check(doc["schema"] == "dcc-cua.decisions.v1" and re.fullmatch(VERSION, doc["version"]))
    _check(doc["revision"] is None or re.fullmatch(r"[0-9a-f]{40}", doc["revision"]))
    _check(doc["model"] is None and type(doc["rows"]) is list and len(doc["rows"]) == 1)
    row = doc["rows"][0]
    _fields(row, set(("origin hint route session parent traffic ended_ms elapsed_ms exclusive "
                      "contended queue_us actions batches observations readbacks continuations "
                      "errors planned_steps confirmed_steps status").split()))
    _check(row["traffic"] == "benchmark" and row["origin"] == "task_jsonl"
           and row["planned_steps"] is row["confirmed_steps"] is None
           and type(row["exclusive"]) is bool and type(row["contended"]) is bool)
    _check(row["hint"] in (None, "program") and row["route"] in (
        "no_action", "single", "program_with_readback", "unattributed_multi"))
    _check(row["status"] in ("closed", "interrupted", "start_failed", "disconnected", "cleanup_failed",
                             "failed", "no_readback", "queue_timeout", "same_connection",
                             "previous_stopped", "queue_unavailable"))
    for field in ("session", "parent"):
        _check(row[field] is None or re.fullmatch(r"[0-9a-f]{20}", row[field]))
    _uint_fields(doc, "updated_ms discarded images output_bytes", 64)
    _uint_fields(row, "ended_ms elapsed_ms queue_us", 64)
    _uint_fields(row, "actions batches observations readbacks continuations errors", 32)
    counts = tuple(row[k] for k in ("actions", "observations", "readbacks", "errors"))
    program = row["hint"] == "program" and row["route"] == "program_with_readback"
    legacy = steps == 12 and row["hint"] is None and row["route"] == "unattributed_multi"
    matched = (doc["version"] == version and not doc["discarded"] and row["status"] == "closed"
               and (program or legacy) and row["continuations"] == steps - 1 and not row["batches"]
               and counts == (steps, expected_observations(steps), steps, 0))
    return ("matched" if matched else "not_verified", *counts)


def _operations(path):
    data = _read(path)
    _fields(data, {"provider", "scenario", "utc", "version", "runtime_sha256", "recording",
                   "attempts", "complete"}, {"closed", "recording_ok", "failure_stage",
                                             "capture_preparation_ms", *RUN_TIMES})
    _check(data["provider"] == "dcc-cua" and data["recording"] == "stagecut-window"
           and data["scenario"] in HISTORY_STEPS and re.fullmatch(VERSION, data["version"])
           and re.fullmatch(r"[0-9a-f]{64}", data["runtime_sha256"]))
    _check(re.fullmatch(r"[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}"
                        r"(?:\.[0-9]{1,6})?(?:Z|\+00:00)", data["utc"]))
    utc = datetime.fromisoformat(data["utc"].replace("Z", "+00:00"))
    identity = (data["scenario"], utc.isoformat(timespec="microseconds").replace("+00:00", "Z"),
                data["version"], data["runtime_sha256"])
    _check(all(type(data[k]) is bool for k in ("complete", "closed", "recording_ok") if k in data))
    _check("failure_stage" not in data or data["failure_stage"] in FAILURE_STAGES)
    flags = (data["complete"], data.get("closed"), data.get("recording_ok"), data.get("failure_stage"))
    steps = HISTORY_STEPS[data["scenario"]]
    attempts = data["attempts"]
    _check(type(attempts) is list and len(attempts) <= steps)
    samples = [_sample(row, index) for index, row in enumerate(attempts)]
    _check(all(s[0] for s in samples[:-1]), "attempt after an unconfirmed step")
    times = tuple(_micros(data, k) for k in RUN_TIMES)
    preparation = _micros(data, "capture_preparation_ms")
    if times[-1] is not None:
        _check(sum(s[-1] or 0 for s in samples) <= times[-1] + len(samples), "inconsistent sequence")
    return identity, flags, times, preparation, samples


def _project(path, decisions, recording):
    identity, flags, times, preparation, samples = _operations(path)
    scenario, _, version, _ = identity
    complete, closed, recording_ok, stage = flags
    # The CUA1 digest excludes file names, the evidence bundle and JSON formatting.
    canonical = json.dumps([identity, flags, times, preparation, samples], separators=(",", ":"))
    source = hashlib.sha256(canonical.encode()).hexdigest()
    folder = path.absolute().parent
    steps = HISTORY_STEPS[scenario]
    host = _native(decisions, folder, version, steps)
    recorded = False
    if recording is not None:
        _check(recording.absolute() == folder / "response.mp4", "expected the same run's recording")
        recorded = _regular(recording).st_size > 0 and recording_ok is True
    # Legacy short reports without either companion used no_video. Neither
    # scenario can become eligible without matching native evidence.
    missing_short = steps == 12 and host[0] == "absent" and not recorded
    if not complete and closed is recording_ok is stage is None:
        state = "pending"
    elif (not complete or not closed or stage or None in times or len(samples) != steps
          or not all(s[0] for s in samples) or (host[0] != "matched" and not missing_short)):
        state = "failed"
    else:
        state = "ok" if recorded else "no_video"
    run = (source, *identity, *flags, *times, *host, preparation, int(recorded), state)
    receipt = dict(scenario=scenario, state=state, recorded=recorded, native_history=host[0],
                   attempts=len(samples), confirmed=sum(s[0] for s in samples))
    return run, [(source, i, *row) for i, row in enumerate(samples)], receipt


def import_snapshot(path: Path, output: Path, *, decisions=None, recording=None):
    """Build a complete private file, then publish atomically without replacing any destination."""
    import sqlite3

    run, samples, receipt = _project(path, decisions, recording)
    _check(not any(os.path.lexists(str(output) + s) for s in ("", "-wal", "-shm", "-journal")),
           "choose an unused snapshot path")
    with tempfile.TemporaryDirectory(dir=output.parent) as tmp:
        staged = Path(tmp) / "snapshot.sqlite3"
        staged.touch(mode=0o600, exist_ok=False)
        with closing(sqlite3.connect(staged)) as db, db:
            db.execute("PRAGMA foreign_keys=ON")
            db.executescript(SCHEMA)
            db.execute("INSERT INTO runs VALUES (" + ",".join("?" for _ in run) + ")", run)
            db.executemany("INSERT INTO samples VALUES (?, ?, ?, ?, ?, ?, ?)", samples)
        # Same filesystem. A racing creator wins safely, even after our initial check.
        os.link(staged, output)
    return receipt
