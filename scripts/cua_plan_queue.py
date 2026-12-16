"""A bounded, in-process Agent Host queue for already approved operations.

No polling model calls, replay, task handles or saved input credentials. Only
the embedding Host may submit callables. Never evaluate code from a planner.
"""

from __future__ import annotations

import math
import threading
import time
import weakref
from collections.abc import Callable
from concurrent.futures import Future, ThreadPoolExecutor
from dataclasses import dataclass

from cua_agent_plan import digest, encode, parse
from cua_contact_plan import Gesture
from cua_plan_host import confirmed_receipt, plan_and_run


@dataclass(frozen=True)
class Target:
    pid: int
    hwnd: int
    mode: str = "background"
    project: str | None = None

    def __post_init__(self):
        if (
            type(self.pid) is not int
            or self.pid <= 0
            or type(self.hwnd) is not int
            or self.hwnd <= 0
        ):
            raise ValueError("an exact positive PID and window handle are required")
        if self.mode not in ("background", "foreground", "gesture"):
            raise ValueError("unknown input lane")
        if self.project is not None and (
            not isinstance(self.project, str)
            or not self.project.strip()
            or len(self.project) > 128
        ):
            raise ValueError("invalid local resource key")

    def resources(self):
        keys = {("window", self.pid, self.hwnd)}
        if self.mode in ("foreground", "gesture"):
            # A multi-contact gesture owns this lane through its last release.
            # Reserving the lane does not enable a native input method.
            keys.add(("desktop",))
        if self.project is not None:
            keys.add(("project", self.project))
        return frozenset(keys)


@dataclass
class _Job:
    ticket: Future
    resources: frozenset
    task: Callable
    after: tuple[Future, ...]
    enqueued: float
    deadline: float


def _verified_result(value):
    if not isinstance(value, dict) or value.get("decision") != "verified":
        return False
    if (
        value.get("reason")
        or value.get("unconfirmed_action")
        or value.get("cleanup_complete") is False
    ):
        return False
    return "receipt" not in value or confirmed_receipt(value["receipt"])


def _verified(ticket):
    if ticket.cancelled() or ticket.exception() is not None:
        return False
    return _verified_result(ticket.result())


def _dependencies(tickets):
    # Observe each Future once. A failing transition between separate any()
    # and all() passes must never let an unchecked completion through.
    ready = True
    for item in tickets:
        if not item.done():
            ready = False
        elif not _verified(item):
            return "dependency_failed"
    return "ready" if ready else "parked"


def _wake_when_done(queue):
    # External dependencies can outlive a cancelled job by hours. Never retain
    # its Host or the executor through Future._done_callbacks.
    ref = weakref.ref(queue)

    def wake(_future):
        owner = ref()
        if owner is not None:
            with owner._cv:
                owner._cv.notify()

    return wake


class PlanQueue:
    """FIFO for conflicting ready requests. Dependencies park outside workers."""

    def __init__(self, workers=4, capacity=64):
        if not (
            type(workers) is int
            and type(capacity) is int
            and 1 <= workers <= capacity <= 1024
        ):
            raise ValueError("invalid queue bounds")
        self._cv = threading.Condition()
        self._wake = _wake_when_done(self)
        self._executor = ThreadPoolExecutor(
            max_workers=workers, thread_name_prefix="cua-run"
        )
        self._max = workers
        self._capacity = capacity
        self._busy = set()
        self._quarantined = set()
        self._pending = []
        self._active = 0
        self._stopping = False
        self._interrupted = threading.Event()
        self._dispatcher = threading.Thread(
            target=self._dispatch, name="cua-queue", daemon=True
        )
        self._dispatcher.start()

    def submit(self, target: Target, operation, *, after=(), timeout=30):
        """Enqueue a Host callback taking a current/cancelled predicate."""
        deps = tuple(after)
        if (
            not isinstance(target, Target)
            or not callable(operation)
            or len(deps) > self._capacity
            or not all(isinstance(item, Future) for item in deps)
        ):
            raise ValueError("invalid request or dependency")
        if (
            type(timeout) not in (int, float)
            or not 0 < timeout <= 3600
            or not math.isfinite(timeout)
        ):
            raise ValueError("queue deadline must be finite and bounded")
        with self._cv:
            if self._stopping or self._interrupted.is_set():
                raise RuntimeError("queue stopped")
            if len(self._pending) + self._active >= self._capacity:
                raise RuntimeError("queue full")
            ticket = Future()
            now = time.monotonic()
            self._pending.append(
                _Job(ticket, target.resources(), operation, deps, now, now + timeout)
            )
            for other in (*deps, ticket):
                other.add_done_callback(self._wake)
            self._cv.notify_all()
            return ticket

    def submit_plan(self, *, after=(), timeout=30, project=None, **request):
        """Resolve preferences and model choices only when the request can run."""
        target = dict(request["binding"]["target"])
        resource = Target(
            target["process_id"], target["window_handle"], project=project
        )
        # Freeze the executable data. The live caller can still revoke approval
        # while parked, but cannot substitute a new recipe under an old grant.
        inputs = [request["binding"], request["catalog"]]
        original = digest(inputs)
        binding, catalog = parse(encode(inputs))
        active = request["is_active"]

        def run(current):
            if original != digest(inputs):
                return {"decision": "stopped", "reason": "request_changed", "calls": []}
            params = {
                **request,
                "binding": binding,
                "catalog": catalog,
                "is_active": lambda: (
                    current() and active() and original == digest(inputs)
                ),
            }
            return plan_and_run(**params)

        return self.submit(resource, run, after=after, timeout=timeout)

    def submit_gesture(self, target, gesture, *, deliver=None, after=(), timeout=30):
        """Reserve one turn for the complete contact group.

        A trusted Host could supply a supported DCC-CUA handoff. It must obtain
        a fresh grant, recheck client bounds and confirm all contacts released.
        Current checked plans have no native touch backend. Never emulate one
        with independent mouse clicks.
        """
        if not isinstance(target, Target) or target.mode != "gesture":
            raise ValueError("a foreground gesture reservation is required")
        if not isinstance(gesture, Gesture) or (
            deliver is not None and not callable(deliver)
        ):
            raise ValueError("expected validated frames and an optional trusted Host")

        def run(current):
            if deliver is None:
                return {
                    "decision": "stopped",
                    "reason": "touch_unavailable",
                    "calls": [],
                }
            result = deliver(current, target, gesture)
            if not isinstance(result, dict):
                raise TypeError("missing contact receipt")
            if result.get("contacts_released") is not True or (
                result.get("decision") == "verified"
                and result.get("frames_confirmed") != len(gesture.frames)
            ):
                return {**result, "decision": "stopped", "unconfirmed_action": True}
            return result

        return self.submit(target, run, after=after, timeout=timeout)

    def _next(self):
        now = time.monotonic()
        reserved = set()
        for index, job in enumerate(self._pending):
            failure = None
            if job.ticket.cancelled():
                failure = "cancelled"
            elif self._interrupted.is_set():
                failure = "interrupted"
            elif now >= job.deadline:
                failure = "queue_timeout"
            elif self._quarantined & job.resources:
                failure = "review_required"
            elif (dependencies := _dependencies(job.after)) != "ready":
                if dependencies == "parked":
                    continue
                failure = dependencies
            elif self._active >= self._max or (self._busy | reserved) & job.resources:
                # Reserve all keys for earlier ready tasks to avoid starvation.
                reserved.update(job.resources)
                continue
            self._pending.pop(index)
            if not job.ticket.set_running_or_notify_cancel():
                return job, "cancelled"
            if not failure:
                self._busy.update(job.resources)
                self._active += 1
            return job, failure
        return None

    def _dispatch(self):
        while True:
            with self._cv:
                if self._stopping and not self._pending and self._active == 0:
                    return
                selected = self._next()
                if selected is None:
                    delay = None
                    if self._pending:
                        delay = max(
                            0, min(j.deadline for j in self._pending) - time.monotonic()
                        )
                    self._cv.wait(timeout=delay)
                    continue
            job, reason = selected
            if reason == "cancelled":
                continue
            if reason:
                job.ticket.set_result(
                    {"decision": "stopped", "reason": reason, "calls": []}
                )
            else:
                self._executor.submit(self._run, job)

    def _run(self, job):
        start = time.monotonic()
        value = None
        error = None
        try:
            if self._interrupted.is_set() or start >= job.deadline:
                value = {
                    "decision": "stopped",
                    "reason": "interrupted"
                    if self._interrupted.is_set()
                    else "queue_timeout",
                    "calls": [],
                }
            else:
                value = job.task(lambda: not self._interrupted.is_set())
            if not isinstance(value, dict) or "decision" not in value:
                raise ValueError("missing Host outcome")
            value = {
                **value,
                "queue_ms": round((start - job.enqueued) * 1000, 3),
                "run_ms": round((time.monotonic() - start) * 1000, 3),
            }
            receipt = value.get("receipt", {})
            if not isinstance(receipt, dict):
                raise TypeError("invalid Host receipt")
            if "user_interrupted" in (receipt.get("reason"), value.get("reason")):
                self.interrupt()
            ambiguous = any(
                item.get("unconfirmed_action")
                or item.get("cleanup_complete") is False
                or item.get("reason")
                in (
                    "previous_owner_lost",
                    "previous_plan_stopped",
                    "delivery_uncertain",
                    "effect_unverified",
                )
                for item in (receipt, value)
            )
            if ambiguous or (
                value["decision"] == "verified" and not _verified_result(value)
            ):
                value.update(decision="stopped", reason="review_required")
                with self._cv:
                    self._quarantined.update(job.resources)
        except BaseException as exc:  # noqa: BLE001 - propagate to the ticket, including worker exit
            error = exc
            with self._cv:
                self._quarantined.update(job.resources)
        finally:
            with self._cv:
                self._active -= 1
                self._busy.difference_update(job.resources)
                self._cv.notify_all()
        if error is not None:
            job.ticket.set_exception(error)
        else:
            job.ticket.set_result(value)

    def interrupt(self):
        """Cancel parked work. The Host still owns stopping any in-flight native input."""
        with self._cv:
            self._interrupted.set()
            self._cv.notify_all()

    def close(self, *, cancel_pending=False):
        with self._cv:
            self._stopping = True
            if cancel_pending:
                self._interrupted.set()
            self._cv.notify_all()
        self._dispatcher.join()
        self._executor.shutdown(wait=True)

    def __enter__(self):
        return self

    def __exit__(self, exc_type, exc, tb):
        self.close(cancel_pending=exc_type is not None)
