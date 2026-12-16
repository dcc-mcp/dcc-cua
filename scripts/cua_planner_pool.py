"""Small in-process pool of *live* advisory threads for an Agent Host.

The caller owns its SDK and closes evicted threads. A worker gets a compact
public state delta, never a grant. A reopened thread is not a live worker.
SDK model/turn/usage evidence must be supplied out of band, never by a model.
"""

from __future__ import annotations

import secrets
import threading
import time
from dataclasses import dataclass, field

from cua_agent_plan import Model, digest, encode, require, text_id
from cua_usage import checked_deltas, cumulative_deltas


@dataclass(frozen=True)
class Scope:
    owner: str
    workspace: str
    workflow: str
    policy: str
    model: Model

    def __post_init__(self):
        require(
            isinstance(self.model, Model)
            and all(
                text_id(x)
                for x in (self.owner, self.workspace, self.workflow, self.policy)
            ),
            "invalid worker scope",
        )


@dataclass(frozen=True)
class Request:
    key: str
    nonce: str
    worker: str | None
    message: str = field(repr=False)


@dataclass
class _Slot:
    model: Model
    expires: float
    worker: str | None = None
    nonce: str | None = None
    submission: str | None = None
    turns: set = field(default_factory=set)
    baseline: dict | None = None


class PlannerPool:
    """Reserve -> bind -> finish. A failed or cancelled turn retires its worker."""

    def __init__(
        self, *, capacity=8, ttl_seconds=120, max_turns=8, clock=time.monotonic
    ):
        require(
            all(
                type(v) is int and 1 <= v <= bound
                for v, bound in ((capacity, 64), (ttl_seconds, 3600), (max_turns, 64))
            ),
            "invalid worker budget",
        )
        self._capacity, self._ttl, self._limit = capacity, ttl_seconds, max_turns
        self._clock = clock
        self._slots = {}
        self._retired = set()
        self._lock = threading.Lock()

    def _retire(self, key):
        slot = self._slots.pop(key)
        if slot.worker is not None:
            self._retired.add(slot.worker)

    def _expire(self):
        now = self._clock()
        for key, slot in list(self._slots.items()):
            if now >= slot.expires:
                self._retire(key)

    def reserve(self, scope: Scope, instruction: str, public_state: dict):
        """The protocol text is part of the isolation key. Do not send UI state."""
        require(
            isinstance(scope, Scope)
            and isinstance(instruction, str)
            and 0 < len(instruction.strip()) <= 4096,
            "invalid planner contract",
        )
        require(isinstance(public_state, dict) and public_state, "missing state delta")
        delta = encode(public_state)
        require(len(delta) <= 4096, "oversized state delta")
        key = digest(
            [
                scope.owner,
                scope.workspace,
                scope.workflow,
                scope.policy,
                scope.model.provider,
                scope.model.model,
                scope.model.effort,
                instruction,
            ]
        )
        with self._lock:
            self._expire()
            slot = self._slots.get(key)
            if slot is None:
                require(len(self._slots) < self._capacity, "planner pool full")
                slot = self._slots[key] = _Slot(scope.model, 0)
            require(slot.nonce is None, "planner busy")
            slot.nonce = secrets.token_hex(16)
            slot.expires = self._clock() + self._ttl
            prefix = instruction if slot.worker is None else ""
            return Request(key, slot.nonce, slot.worker, prefix + delta.decode("utf8"))

    def _pending(self, req):
        self._expire()
        slot = self._slots.get(req.key)
        require(
            slot and slot.nonce is not None and slot.nonce == req.nonce,
            "expired or consumed request",
        )
        return slot

    def bind(self, req, worker, submission=None):
        """Use the SDK's newly created thread ID or acknowledged send_input ID."""
        with self._lock:
            slot = self._pending(req)
            require(
                text_id(worker) and worker not in self._retired,
                "unknown or retired worker",
            )
            require(slot.submission is None, "duplicate dispatch")
            if slot.worker is None:
                require(
                    submission is None
                    and all(s.worker != worker for s in self._slots.values()),
                    "expected a new worker",
                )
                slot.worker = worker
                slot.submission = ""  # first turn is identified by its fresh thread
            else:
                require(
                    slot.worker == worker
                    and text_id(submission)
                    and submission not in slot.turns,
                    "wrong worker or repeated turn",
                )
                slot.submission = submission

    def finish(self, req, *, worker, turn, actual, cumulative, last):
        """Return verified numeric usage for exactly one tool-free model call."""
        with self._lock:
            slot = self._pending(req)
            try:
                require(
                    slot.worker == worker
                    and slot.model == actual
                    and text_id(turn)
                    and slot.submission in ("", turn)
                    and turn not in slot.turns,
                    "model, worker or turn changed",
                )
                measured = checked_deltas([last], require_cache=True)
                require(
                    cumulative_deltas([cumulative], baseline=slot.baseline) == measured,
                    "meter does not match one inference",
                )
                slot.baseline = dict(cumulative)
                slot.turns.add(turn)
                slot.nonce = slot.submission = None
                slot.expires = self._clock() + self._ttl
                if len(slot.turns) >= self._limit:
                    self._retire(req.key)
                return measured[0]
            except Exception:
                self._retire(req.key)
                raise

    def cancel(self, req):
        """Revoke a reservation. Never reuse an uncertain worker."""
        with self._lock:
            slot = self._slots.get(req.key)
            if slot and slot.nonce is not None and slot.nonce == req.nonce:
                self._retire(req.key)

    def drain(self, *, shutdown=False):
        """The SDK owner must close each returned thread, outside this lock."""
        with self._lock:
            self._expire()
            if shutdown:
                for key in list(self._slots):
                    self._retire(key)
            retired = sorted(self._retired)
            self._retired.clear()
            return retired
