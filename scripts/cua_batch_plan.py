"""Compile Host-reviewed sequences to checked v2 recipes.

A planner supplies *only* a complete ordered list of public IDs. The caller
owns the scope, approval of each path, controls, expectations and window.
Compilation does not grant permission, start a process, or contact a model.
"""

from __future__ import annotations

import argparse
import sys
from dataclasses import dataclass, replace
from pathlib import Path

from cua_agent_plan import (
    MAX_BYTES,
    Reply,
    bind,
    digest,
    encode,
    load_file,
    parse,
    require,
    text_id,
)


@dataclass(frozen=True)
class Part:
    """One Host-defined transition block in a single authority scope.

    Use a new scope for another project, document, target or permission set.
    Non-deterministic, irreversible and review steps stay outside this API.
    """

    scope: str
    steps: list[dict]
    batchable: bool = False


def _predicates(items):
    require(isinstance(items, list) and 1 <= len(items) <= 6, "missing checkpoint")
    seen = set()
    for predicate in items:
        require(isinstance(predicate, dict), "invalid checkpoint")
        require(
            {"name", "role"}
            <= set(predicate)
            <= {"name", "role", "automation_id", "class_name", "checked"},
            "unexpected selector",
        )
        require(
            all(
                type(v) is bool
                if k == "checked"
                else isinstance(v, str)
                and v.isprintable()
                and v == v.strip()
                and 0 < len(v) <= (80 if k == "role" else 256)
                for k, v in predicate.items()
            ),
            "invalid selector value",
        )
        key = tuple(
            predicate.get(k) for k in ("name", "role", "automation_id", "class_name")
        )
        require(key not in seen, "ambiguous checkpoint")
        seen.add(key)
    return frozenset(encode(x) for x in items)


def _join(scope, parts, path):
    steps = []
    previous = None
    for name in path:
        part = parts.get(name)
        require(
            isinstance(part, Part) and part.scope == scope and part.batchable is True,
            "unapproved part or scope boundary",
        )
        require(
            isinstance(part.steps, list) and 1 <= len(part.steps) <= 64 - len(steps),
            "new approval required at the step limit",
        )
        for step in part.steps:
            require(
                isinstance(step, dict)
                and {"control", "before", "after"}
                <= set(step)
                <= {"control", "before", "after", "wait_ms"},
                "unknown step or missing check",
            )
            _predicates([step["control"]])
            require(
                step["control"]["role"]
                in ("Button", "CheckBox", "RadioButton", "TabItem"),
                "unsupported checked control",
            )
            wait = step.get("wait_ms", 0)
            require(type(wait) is int and 0 <= wait <= 10_000, "invalid wait budget")
            before, after = _predicates(step["before"]), _predicates(step["after"])
            require(
                before != after and (previous is None or previous == before),
                "discontinuous or unobservable transition",
            )
            steps.append(step)
            previous = after
    return steps


@dataclass(frozen=True, init=False, repr=False)
class Batch:
    """Precompile only explicitly allowed paths, never a product of choices."""

    _snapshot: bytes

    def __init__(
        self, scope: str, parts: dict[str, Part], approved: dict[tuple[str, ...], str]
    ):
        require(
            text_id(scope)
            and isinstance(parts, dict)
            and isinstance(approved, dict)
            and 1 <= len(approved) <= 32,
            "invalid scope or path budget",
        )
        routes = {}
        for path, description in approved.items():
            require(
                isinstance(path, tuple)
                and 1 <= len(path) <= 64
                and all(map(text_id, path)),
                "invalid route",
            )
            require(
                isinstance(description, str) and 0 < len(description.strip()) <= 240,
                "invalid public description",
            )
            key = "batch-" + digest([scope, path])
            routes[key] = {
                "path": path,
                "description": description,
                "steps": _join(scope, parts, path),
            }
        snapshot = encode(routes)
        require(len(snapshot) <= MAX_BYTES, "oversized approved catalog")
        object.__setattr__(self, "_snapshot", snapshot)

    def catalog(self):
        """Fresh copy for plan_and_run or the shared Host queue."""
        return {
            key: {"description": row["description"], "steps": row["steps"]}
            for key, row in parse(self._snapshot).items()
        }

    def choices(self):
        return [
            {"select": row["path"], "description": row["description"]}
            for row in parse(self._snapshot).values()
        ]

    def planner(self, invoke):
        """Adapt an approved vector callback to plan_and_run's normal Reply API.

        The callback only sees descriptions and ID sequences. Identity and
        measured counters are returned out of band by the trusted SDK owner.
        """
        public = self.choices()
        expected = [
            {"id": key, "description": row["description"]}
            for key, row in self.catalog().items()
        ]

        def call(request):
            require(request["choices"] == expected, "unrelated batch request")
            proposal = {
                **request,
                "choices": parse(encode(public)),
                "instruction": (
                    'Select one complete ordered path. Reply with {"select":["ID",'
                    '"ID"]}, {"decision":"observe"} or {"decision":"uncertain"}. '
                    "Never send executable code or issue input."
                ),
            }
            proposal["request_id"] = digest(proposal)
            receipt = invoke(parse(encode(proposal)))
            require(
                isinstance(receipt, Reply)
                and receipt.request_id == proposal["request_id"]
                and receipt.provider == request["provider"]
                and receipt.model == request["model"]
                and isinstance(receipt.response, str)
                and len(receipt.response.encode("utf-8")) <= 16384,
                "unverified batch response",
            )
            obj = parse(receipt.response)
            if obj not in ({"decision": "observe"}, {"decision": "uncertain"}):
                obj = {"select": self.resolve(receipt.response)}
            return replace(
                receipt, request_id=request["request_id"], response=encode(obj).decode()
            )

        return call

    def resolve(self, raw: str):
        """Match the entire ordered route before a single action is issued."""
        require(
            isinstance(raw, str) and len(raw.encode("utf8")) <= 16384,
            "invalid planner reply",
        )
        proposal = parse(raw)
        require(
            isinstance(proposal, dict)
            and set(proposal) == {"select"}
            and isinstance(proposal["select"], list)
            and all(map(text_id, proposal["select"])),
            "expected only ordered recipe IDs",
        )
        permitted = [
            k
            for k, v in parse(self._snapshot).items()
            if v["path"] == proposal["select"]
        ]
        require(len(permitted) == 1, "route requires review")
        return permitted[0]


def run_batch(policy, batch: Batch, brief: str, *, invoke=None, **host):
    """Use only with a Host-approved, current, per-goal set of paths.

    Prefer a verified memory hint, then a unique approved route. A caller
    requesting a model explicitly keeps the established per-call override.
    This wrapper cannot turn an arbitrary catalog into a grant.
    """
    from cua_plan_host import plan_and_run

    require(isinstance(batch, Batch), "reviewed batch required")
    return plan_and_run(
        policy,
        batch.catalog(),
        brief,
        invoke=batch.planner(invoke) if invoke is not None else None,
        allow_single_approved=True,
        **host,
    )


def from_manifest(doc):
    """Load reviewed local data. This document must never come from a planner."""
    require(
        isinstance(doc, dict)
        and set(doc) == {"scope", "parts", "approved"}
        and isinstance(doc["parts"], dict)
        and isinstance(doc["approved"], list)
        and 1 <= len(doc["approved"]) <= 32,
        "invalid batch manifest",
    )
    parts = {}
    for name, part in doc["parts"].items():
        require(
            text_id(name)
            and isinstance(part, dict)
            and set(part) == {"scope", "steps", "batchable"},
            "invalid part",
        )
        parts[name] = Part(**part)
    approved = {}
    for item in doc["approved"]:
        require(
            isinstance(item, dict)
            and set(item) == {"select", "description"}
            and isinstance(item["select"], list)
            and all(map(text_id, item["select"])),
            "invalid approved path",
        )
        key = tuple(item["select"])
        require(key not in approved, "duplicate path")
        approved[key] = item["description"]
    return Batch(doc["scope"], parts, approved)


def main(argv=None):
    """Emit a public shortlist or one bound local plan. Do not execute input."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("manifest", type=Path)
    parser.add_argument("--proposal", type=Path)
    parser.add_argument("--binding", type=Path)
    args = parser.parse_args(argv)
    if bool(args.binding) != bool(args.proposal):
        parser.error("supply both --proposal and --binding for local compilation")
    try:
        batch = from_manifest(load_file(args.manifest))
        if args.proposal:
            with args.proposal.open("rb") as stream:
                proposal = stream.read(16385).decode("utf-8")
            value = bind(
                batch.catalog(), batch.resolve(proposal), load_file(args.binding)
            )
        else:
            value = batch.choices()
        payload = encode(value)
        require(len(payload) <= MAX_BYTES, "compiled plan too large")
    except (OSError, TypeError, ValueError, KeyError, RecursionError):
        parser.error("invalid manifest, proposal or binding. No action was sent.")
    sys.stdout.buffer.write(payload + b"\n")


if __name__ == "__main__":
    main()
