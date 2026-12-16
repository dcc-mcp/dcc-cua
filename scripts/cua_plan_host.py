"""Run one Host-approved choice through DCC-MCP, with no automatic replay."""

from __future__ import annotations

import hashlib
import os
import shutil
import subprocess
import time
from dataclasses import dataclass
from pathlib import Path

from cua_agent_plan import Policy, bind, digest, encode, parse, require, route
from cua_plan_memory import Memory


@dataclass(frozen=True)
class Runtime:
    binary: Path
    sha256: str
    version: str
    default_route: bool = False

    @classmethod
    def installed(cls):
        """Derive the expected identity without supplying an override to DCC-MCP."""
        require(not os.environ.get("DCC_MCP_CUA_BINARY"), "unexpected runtime override")
        name = shutil.which("dcc-cua")
        require(name, "dcc-cua unavailable")
        binary = Path(name).resolve(strict=True)
        receipt = parse((binary.parent / ".dcc-cua-install-receipt.json").read_bytes())
        require(
            receipt["name"] == "dcc-cua" and receipt["schema_version"] == 1,
            "invalid local installation",
        )
        hashes = [
            row["sha256"] for row in receipt["files"] if row["path"] == binary.name
        ]
        require(len(hashes) == 1, "missing installed CLI digest")
        runtime = cls(binary, hashes[0], receipt["version"], default_route=True)
        runtime.verify()
        return runtime

    def launch_environment(self):
        env = dict(
            os.environ,
            DCC_CUA_NO_UPDATE_CHECK="1",
            DCC_MCP_DISABLE_UPDATE_CHECK="1",
            DCC_MCP_CLI_NO_UPDATE_MAINTENANCE="true",
        )
        if self.default_route:
            self._check_route()
        else:
            env["DCC_MCP_CUA_BINARY"] = str(self.binary)
        return env

    def _check_route(self):
        cli = shutil.which("dccmcp")
        direct = shutil.which("dcc-cua")
        require(
            not os.environ.get("DCC_MCP_CUA_BINARY")
            and cli
            and direct
            and self.binary.samefile(direct)
            and Path(cli).resolve().parent == self.binary.parent,
            "default route changed",
        )

    def verify(self):
        if self.default_route:
            self._check_route()
        require(
            self.binary.is_absolute() and self.binary.is_file(),
            "missing absolute runtime",
        )
        with self.binary.open("rb") as f:
            actual = hashlib.file_digest(f, "sha256").hexdigest()
        require(self.sha256.lower() == actual, "runtime digest mismatch")


def command(runtime: Runtime, plan: dict):
    """The forwarder, runtime and command are Host decisions. No model shell."""
    runtime.verify()
    require(plan["target"]["runtime"] == runtime.version, "incorrect expected runtime")
    cli = shutil.which("dccmcp")
    require(cli, "dccmcp unavailable")
    return [
        cli,
        "--no-auto-gateway",
        "--no-update-maintenance",
        "cua",
        "--",
        "task-script",
        "--json-file",
        "-",
    ]


def confirmed_receipt(result, count=None):
    """Only a complete, acknowledged native transaction satisfies a dependency."""
    if (
        not isinstance(result, dict)
        or result.get("schema") != "dcc-cua.checked-plan.v2"
    ):
        return False
    total = result.get("steps_total")
    return (
        result.get("ok") is True
        and result.get("reason") is None
        and result.get("cleanup_complete") is True
        and result.get("unconfirmed_action") is False
        and type(total) is int
        and 1 <= total <= 64
        and (count is None or total == count)
        and all(
            type(result.get(k)) is int and result[k] == total
            for k in ("steps_confirmed", "actions_requested")
        )
    )


def _dispatch(argv, runtime, payload):
    env = runtime.launch_environment()
    # Do not kill a Host inside a dispatched input when the model times out.
    # The native runtime owns interrupt, lease deadlines and ordered cleanup.
    response = subprocess.run(
        argv, input=payload, capture_output=True, env=env, check=False
    )
    try:
        data = parse(response.stdout)
        require(
            isinstance(data, dict) and data.get("schema") == "dcc-cua.checked-plan.v2",
            "unexpected runtime receipt",
        )
        require(
            (response.returncode == 0) == (data.get("ok") is True),
            "ambiguous completion",
        )
    except (ValueError, TypeError, KeyError, RecursionError) as exc:
        raise RuntimeError(
            "execution not confirmed. Do not replay. Check current state."
        ) from exc
    return data


def plan_and_run(
    policy: Policy,
    catalog: dict,
    brief: str,
    *,
    runtime: Runtime,
    binding: dict,
    expected_birth: float,
    report_binding,
    is_active,
    invoke=None,
    known: str | None = None,
    model: str | None = None,
    memory: Memory | None = None,
    allow_single_approved: bool = False,
):
    """Only a caller with a current target can turn an advisory ID into one task.

    The Host owns the catalog, permission to act, identity and how to contact a
    model. A refusal, provider exception or uncertain outcome ends this call.
    """
    import psutil

    require(type(allow_single_approved) is bool, "invalid local choice policy")
    target = binding["target"]
    require(
        target.get("runtime") == runtime.version
        and type(target["process_id"]) is int
        and target["process_id"] > 0
        and type(target["window_handle"]) is int
        and target["window_handle"] > 0,
        "invalid target",
    )
    process = psutil.Process(target["process_id"])

    def current():
        return (
            is_active()
            and process.is_running()
            and process.create_time() == expected_birth
        )

    baseline = digest([binding, catalog])
    if not current():
        return {"decision": "stopped", "calls": [], "selection": None}
    choices = {}
    remembered = None
    lookup_ms = None
    if memory is not None:
        choices = memory.signatures(policy, catalog, brief, runtime, binding)
        if known is None and model is None and choices:
            begin = time.perf_counter_ns()
            remembered = memory.lookup(runtime, choices)
            require(
                remembered is None or remembered in choices, "unapproved memory choice"
            )
            lookup_ms = round((time.perf_counter_ns() - begin) / 1e6, 3)
    if not current():
        return {"decision": "stopped", "calls": [], "selection": None}
    local = known if known is not None else remembered
    source = (
        "explicit"
        if known is not None
        else "memory"
        if remembered is not None
        else "planner"
    )
    if local is None and model is None and allow_single_approved and len(catalog) == 1:
        # The Host approved this exact path for this goal. A unique entry in
        # a general-purpose catalog is *not* enough to authorize selection.
        local = next(iter(catalog))
        source = "single_approved"
    decision = route(
        policy,
        catalog,
        brief,
        model=model,
        known=local,
        invoke=invoke,
        is_active=current,
    )
    decision.update(
        memory_hit=remembered is not None,
        memory_lookup_ms=lookup_ms,
        selection_source=source,
    )
    if decision["decision"] != "selected":
        return decision
    require(
        baseline == digest([binding, catalog]),
        "binding or catalog changed during planning",
    )
    plan = bind(catalog, decision["selection"], binding)
    argv = command(runtime, plan)
    cache_selected = memory is not None and decision["selection"] in choices
    if cache_selected:
        argv.extend(
            memory.prepare(plan, choices[decision["selection"]], remembered is not None)
        )
    payload = encode(plan)
    report_binding(
        {
            "provider": "dcc-cua",
            "runtime": runtime.version,
            "pid": target["process_id"],
            "hwnd": target["window_handle"],
        }
    )
    if not current() or baseline != digest([binding, catalog]):
        return {**decision, "decision": "stopped", "selection": None}
    start = time.perf_counter_ns()
    result = _dispatch(argv, runtime, payload)
    elapsed = round((time.perf_counter_ns() - start) / 1e6, 3)
    count = len(plan["steps"])
    if result["ok"] is True:
        require(
            confirmed_receipt(result, count),
            "ambiguous receipt. Do not replay.",
        )
    if cache_selected:
        # A persistence failure cannot undo a confirmed application action or
        # change it into a reason to retry input.
        try:
            decision["memory_status"] = memory.finish(
                runtime, choices[decision["selection"]], remembered is not None, result
            )
        except Exception as error:  # noqa: BLE001 - isolate arbitrary provider failures after dispatch
            decision["memory_status"] = "unavailable"
            decision["memory_error_type"] = type(error).__name__
    return {
        **decision,
        "decision": "verified" if result["ok"] else "stopped",
        "plan_sha256": hashlib.sha256(payload).hexdigest(),
        "execution_ms": elapsed,
        "receipt": result,
    }
