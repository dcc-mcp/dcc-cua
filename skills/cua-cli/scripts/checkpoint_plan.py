"""Coordinate finite, application-verified plans on the caller's bound task."""

from contextlib import contextmanager, suppress
from copy import deepcopy
from dataclasses import asdict, dataclass
import errno
import hashlib
import json
import os
from pathlib import Path
from tempfile import NamedTemporaryFile
from typing import Dict, Optional, Tuple


@dataclass(frozen=True)
class Binding:
    process_id: int
    window_handle: int
    document_id: str


@dataclass(frozen=True)
class Action:
    id: str
    lane: str
    payload: dict


@dataclass(frozen=True)
class Batch:
    id: str
    actions: Tuple[Action, ...]


@dataclass(frozen=True)
class Plan:
    id: str
    binding: Binding
    lanes: Tuple[str, ...]
    batches: Tuple[Batch, ...]


@dataclass(frozen=True)
class Proof:
    status: str
    evidence: Optional[dict] = None


@dataclass(frozen=True)
class Readback:
    binding: Binding
    proofs: Dict[str, Proof]


class CheckpointError(RuntimeError):
    """The checkpoint or the application's readback could not be trusted."""


class CheckpointBusy(CheckpointError):
    """Another coordinator is holding the checkpoint lock."""


class CheckpointBlocked(CheckpointError):
    """The plan cannot proceed with the current application evidence."""


_VERSION = 1
_PROOF_STATES = ("applied", "not_applied", "unknown", "in_flight")
_ENTRY_STATES = ("verified", "not_applied", "unknown", "in_flight")


def _identifier(value):
    return isinstance(value, str) and bool(value.strip())


def _binding_valid(binding):
    return (type(binding) is Binding and _identifier(binding.document_id)
            and type(binding.process_id) is int and binding.process_id > 0
            and type(binding.window_handle) is int and binding.window_handle > 0)


def _validate_json(value):
    if isinstance(value, dict):
        for key, child in value.items():
            if not isinstance(key, str):
                raise ValueError("JSON object keys must be strings")
            _validate_json(child)
    elif isinstance(value, list):
        for child in value:
            _validate_json(child)
    elif value is not None and not isinstance(value, (bool, int, float, str)):
        raise ValueError("expected JSON-compatible values")


def _plan_header(plan):
    if not isinstance(plan, Plan) or not _identifier(plan.id) or not _binding_valid(plan.binding):
        raise ValueError("expected a plan ID and an exact target/document binding")
    if (not isinstance(plan.lanes, (tuple, list)) or not plan.lanes
            or not all(map(_identifier, plan.lanes)) or len(set(plan.lanes)) != len(plan.lanes)):
        raise ValueError("expected distinct named lanes")
    if not isinstance(plan.batches, (tuple, list)) or not plan.batches:
        raise ValueError("expected a finite, non-empty sequence of batches")

    batch_ids = set()
    action_ids = set()
    for batch in plan.batches:
        if not isinstance(batch, Batch) or not _identifier(batch.id) or batch.id in batch_ids:
            raise ValueError("expected distinct batch IDs")
        batch_ids.add(batch.id)
        if not isinstance(batch.actions, (tuple, list)) or not batch.actions:
            raise ValueError(f"expected actions in batch {batch.id!r}")
        for action in batch.actions:
            if not isinstance(action, Action) or not _identifier(action.id) or action.id in action_ids:
                raise ValueError("expected distinct stable action IDs")
            action_ids.add(action.id)
            if action.lane not in plan.lanes or not isinstance(action.payload, dict):
                raise ValueError(f"expected a declared lane and JSON payload for {action.id!r}")
            _validate_json(action.payload)

    declaration = {"version": _VERSION, "plan": asdict(plan)}
    encoded = json.dumps(declaration, sort_keys=True, separators=(",", ":"), allow_nan=False)
    return {"version": _VERSION, "plan_id": plan.id, "binding": asdict(plan.binding),
            "plan_digest": hashlib.sha256(encoded.encode("utf-8")).hexdigest()}


@contextmanager
def _exclusive_lock(path):
    # The sidecar keeps the same file identity across journal replacements. The
    # OS releases its lock on close or process exit, including forced termination.
    with path.with_name(path.name + ".lock").open("a+b") as lock:
        try:
            if os.name == "nt":
                import msvcrt
                lock.seek(0)
                msvcrt.locking(lock.fileno(), msvcrt.LK_NBLCK, 1)
            else:
                import fcntl
                fcntl.flock(lock.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
        except OSError as error:
            if error.errno in (errno.EACCES, errno.EAGAIN, errno.EDEADLK):
                raise CheckpointBusy(f"checkpoint already locked: {path}") from error
            raise
        yield


def _durable_replace(source, destination):
    if os.name == "nt":
        # MoveFileExW is also used for os.replace. Request write-through on the
        # same volume and omit COPY_ALLOWED so there is no copy/delete fallback.
        import ctypes
        from ctypes import wintypes

        replace = ctypes.WinDLL("kernel32", use_last_error=True).MoveFileExW
        replace.argtypes = (wintypes.LPCWSTR, wintypes.LPCWSTR, wintypes.DWORD)
        replace.restype = wintypes.BOOL
        replace_existing, write_through = 0x1, 0x8
        if not replace(str(source), str(destination), replace_existing | write_through):
            raise ctypes.WinError(ctypes.get_last_error())
    else:
        os.replace(source, destination)
        directory = os.open(destination.parent, os.O_RDONLY)
        try:
            os.fsync(directory)
        finally:
            os.close(directory)


def _save(path, journal):
    temporary = None
    try:
        with NamedTemporaryFile(mode="w", encoding="utf-8", dir=path.parent,
                                prefix=f".{path.name}.", suffix=".tmp", delete=False) as stream:
            temporary = Path(stream.name)
            json.dump(journal, stream, indent=2, sort_keys=True, allow_nan=False)
            stream.write("\n")
            stream.flush()
            os.fsync(stream.fileno())
        _durable_replace(temporary, path)
    finally:
        if temporary is not None:
            with suppress(FileNotFoundError):
                temporary.unlink()


def _evidence_valid(evidence, required):
    if not isinstance(evidence, dict) or (required and not evidence):
        return False
    try:
        _validate_json(evidence)
        json.dumps(evidence, allow_nan=False)
    except (TypeError, ValueError, RecursionError):
        return False
    return True


def _load(path, header, plan):
    try:
        journal = json.loads(path.read_text(encoding="utf-8"))
    except FileNotFoundError:
        return dict(header, entries={})
    except (ValueError, RecursionError) as error:
        raise CheckpointError("invalid checkpoint JSON") from error

    if not isinstance(journal, dict) or journal.keys() != header.keys() | {"entries"}:
        raise CheckpointError("invalid checkpoint structure")
    actual_header = {key: journal[key] for key in header}
    if json.dumps(actual_header, sort_keys=True) != json.dumps(header, sort_keys=True):
        raise CheckpointError("checkpoint belongs to a different plan, target or document, or uses another version")

    entries = journal["entries"]
    action_ids = {action.id for batch in plan.batches for action in batch.actions}
    if not isinstance(entries, dict) or entries.keys() - action_ids:
        raise CheckpointError("checkpoint contains invalid action IDs")
    for action_id, entry in entries.items():
        if (not isinstance(entry, dict) or entry.keys() != {"status", "evidence"}
                or entry["status"] not in _ENTRY_STATES
                or not _evidence_valid(entry["evidence"], entry["status"] in ("verified", "not_applied"))):
            raise CheckpointError(f"invalid checkpoint entry for {action_id!r}")

    # An attempt always journals the entire batch before its first dispatch.
    # Only the last entered batch may still have unverified actions.
    incomplete = False
    for batch in plan.batches:
        present = [entries[action.id] for action in batch.actions if action.id in entries]
        if present and (incomplete or len(present) != len(batch.actions)):
            raise CheckpointError(f"inconsistent checkpoint history at batch {batch.id!r}")
        incomplete = not present or any(row["status"] != "verified" for row in present)
    return journal


def _proofs(report, binding, actions):
    if not isinstance(report, Readback) or not _binding_valid(report.binding) or report.binding != binding:
        raise CheckpointBlocked("readback target or document changed")
    if not isinstance(report.proofs, dict) or report.proofs.keys() != {action.id for action in actions}:
        raise CheckpointBlocked("readback must account for each requested action ID")
    for action_id, proof in report.proofs.items():
        if not isinstance(proof, Proof) or proof.status not in _PROOF_STATES:
            raise CheckpointBlocked(f"invalid app readback for {action_id!r}")
        if proof.evidence is None and proof.status in ("unknown", "in_flight"):
            continue
        if not _evidence_valid(proof.evidence, proof.status in ("applied", "not_applied")):
            raise CheckpointBlocked(f"invalid app evidence for {action_id!r}")
    return report.proofs


def _record(path, journal, actions, proofs):
    for action in actions:
        proof = proofs[action.id]
        status = "verified" if proof.status == "applied" else proof.status
        journal["entries"][action.id] = {"status": status, "evidence": deepcopy(proof.evidence) or {}}
    _save(path, journal)


def _check_retry_order(batch, pending):
    pending_ids = {action.id for action in pending}
    pending_lanes = set()
    for action in batch.actions:
        if action.id in pending_ids:
            pending_lanes.add(action.lane)
        elif action.lane in pending_lanes:
            raise CheckpointBlocked(f"retry would reorder lane {action.lane!r} at {action.id!r}")


def _require_applied(actions, proofs):
    for action in actions:
        if proofs[action.id].status != "applied":
            raise CheckpointBlocked(f"verified history cannot be confirmed for {action.id!r}")


def run_plan(plan: Plan, checkpoint_path, *, dispatch, readback) -> dict:
    """Return the completed journal or raise at the first blocked batch.

    dispatch(binding, batch_id, actions) makes one guarded attempt for the
    supplied ordered tuple and returns app Readback. readback(binding, actions)
    does a fresh, read-only check of the named IDs, including verified history.
    For a new journal it receives an empty tuple and still attests the binding.
    After any dispatch, a final readback must confirm all plan IDs together.
    Both callbacks return the observed binding and evidence for every given ID.
    Callback exceptions stop the run and propagate unchanged.
    """
    plan = deepcopy(plan)
    header = _plan_header(plan)
    path = Path(checkpoint_path).resolve()
    if path.name.rstrip(" .").casefold().endswith(".lock"):
        raise ValueError("checkpoint paths ending in .lock are reserved for coordinator locks")
    binding = plan.binding
    actions = tuple(action for batch in plan.batches for action in batch.actions)

    with _exclusive_lock(path):
        journal = _load(path, header, plan)
        entries = journal["entries"]
        remembered = tuple(action for action in actions if action.id in entries)
        proofs = _proofs(readback(binding, deepcopy(remembered)), binding, remembered)
        _require_applied((action for action in remembered if entries[action.id]["status"] == "verified"), proofs)
        unverified = [action for action in remembered if entries[action.id]["status"] != "verified"]
        if unverified:
            _record(path, journal, unverified, proofs)

        dispatched = False
        for batch in plan.batches:
            pending = tuple(action for action in batch.actions
                            if entries.get(action.id, {}).get("status") != "verified")
            if not pending:
                continue
            blocked = [action.id for action in pending
                       if action.id in entries and entries[action.id]["status"] != "not_applied"]
            if blocked:
                raise CheckpointBlocked(f"unresolved app effects in batch {batch.id!r}: {blocked!r}")
            _check_retry_order(batch, pending)
            for action in pending:
                entries[action.id] = {"status": "in_flight", "evidence": {}}
            _save(path, journal)

            report = dispatch(binding, batch.id, deepcopy(pending))
            dispatched = True
            proofs = _proofs(report, binding, pending)
            _record(path, journal, pending, proofs)
            incomplete = [action.id for action in pending if entries[action.id]["status"] != "verified"]
            if incomplete:
                raise CheckpointBlocked(f"batch {batch.id!r} did not verify: {incomplete!r}")

        if dispatched:
            final_proofs = _proofs(readback(binding, deepcopy(actions)), binding, actions)
            _require_applied(actions, final_proofs)
        return journal
