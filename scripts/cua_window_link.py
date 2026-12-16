"""Opt-in, single-Host transport reuse. Each window task has a fresh grant."""

from __future__ import annotations

import os
import threading
from contextlib import contextmanager
from dataclasses import dataclass
from pathlib import Path

from cua_window_task import Refusal, WindowTask, require


@dataclass(frozen=True)
class _Transport:
    connection: object
    runtime_process: object
    tools: frozenset
    fields: frozenset
    start_fields: frozenset

    def attach(self, task):
        require(self.connection.process.poll() is None, "forwarder_exited")
        require(
            self.runtime_process.is_running()
            and task.binary.samefile(self.runtime_process.exe()),
            "runtime_process_changed",
        )
        task.transport = self.connection
        task.runtime_process = self.runtime_process
        task.available_tools = set(self.tools)
        task.call_fields = self.fields
        task.start_fields = self.start_fields
        task.outcome_tool = "dcc_cua_record_task_outcome" in self.tools
        task.connected = True


class WindowLink:
    """Share only the live stdio transport inside one approved Host/window.

    Call task() from a single resource lane. Any error permanently retires
    this link. A caller must handle interruption, never reconnect on failure.
    """

    def __init__(
        self,
        binary,
        version,
        pid,
        hwnd,
        *,
        sha256,
        expected_birth,
        is_active,
        timeout=45,
        default_route=False,
    ):
        require(Path(binary).is_absolute() and callable(is_active), "invalid_link")
        self._window = (Path(binary).resolve(strict=True), version, pid, hwnd)
        self._hash = sha256.lower()
        self._birth = expected_birth
        self._active = is_active
        self._timeout = timeout
        self._default_route = default_route
        self._session = os.environ.get("DCC_MCP_AGENT_SESSION_ID")
        require(
            self._session and self._session.strip(), "explicit_host_session_required"
        )
        self._lock = threading.Lock()
        self._wire = None
        self._retired = False
        self.closed_cleanly = False

    def _check(self):
        require(not self._retired, "retired_connection")
        require(self._active(), "host_inactive")
        if self._default_route:
            require(not os.environ.get("DCC_MCP_CUA_BINARY"), "default_route_changed")
        require(
            self._session == os.environ.get("DCC_MCP_AGENT_SESSION_ID"), "host_changed"
        )

    @contextmanager
    def task(
        self,
        label,
        mode="semantic",
        *,
        live=False,
        methods=(),
        actions=(),
        decision_mode=None,
    ):
        require(self._lock.acquire(blocking=False), "connection_in_use")
        task = None
        try:
            self._check()
            task = WindowTask(
                *self._window,
                label,
                mode,
                live=live,
                methods=methods,
                actions=actions,
                decision_mode=decision_mode,
                timeout=self._timeout,
                default_route=self._default_route,
            )
            require(task.binary_hash == self._hash, "runtime_digest_changed")
            require(
                task.birth == self._birth and task.target.is_running(),
                "process_changed",
            )
            if self._wire is None:
                task._connect()
                self._wire = _Transport(
                    task.transport,
                    task.runtime_process,
                    frozenset(task.available_tools),
                    task.call_fields,
                    task.start_fields,
                )
            else:
                self._wire.attach(task)
            self._check()
            succeeded = False
            try:
                task._start()
                self._check()
                yield task
                require(not task.refused, "refused_task")
                succeeded = True
            finally:
                task._stop(succeeded)
            require(
                task.cleanup.get("task") is True and all(task.cleanup.values()),
                "cleanup_incomplete",
            )
        except BaseException:
            self._close()
            raise
        finally:
            if task is not None:
                # A previous lease must not keep a path to another grant.
                task.connected = False
                task.transport = None
                task.task_id = None
            self._lock.release()

    def _close(self):
        if self._retired:
            return
        self._retired = True
        wire, self._wire = self._wire, None
        self.closed_cleanly = wire is None or wire.connection.close()[0]

    def close(self):
        require(self._lock.acquire(blocking=False), "connection_in_use")
        try:
            self._close()
            require(self.closed_cleanly, "connection_cleanup_incomplete")
        finally:
            self._lock.release()

    def __enter__(self):
        self._check()
        return self

    def __exit__(self, kind, error, tb):
        if error is None:
            self.close()
        else:
            try:
                self.close()
            except (OSError, Refusal, ValueError) as exc:
                error.add_note(f"link cleanup: {type(exc).__name__}")
