"""Model selection belongs to the caller. DCC-CUA consumes bound version-2 JSON only.

The Host supplies a trusted, per-goal catalog and a live target binding. A
planner may return only the ID of one permitted route, never code or selectors.
No provider is contacted here. The caller owns SDKs, keys and inference budgets.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import re
import sys
import time
from collections.abc import Callable
from dataclasses import asdict, dataclass
from pathlib import Path

MAX_BYTES = 512 * 1024
ID = re.compile(r"[a-zA-Z0-9][a-zA-Z0-9._:/+-]{0,127}")


def require(value, message):
    if not value:
        raise ValueError(message)


def text_id(value):
    return isinstance(value, str) and ID.fullmatch(value) is not None


def encode(value):
    return json.dumps(
        value,
        sort_keys=True,
        ensure_ascii=False,
        allow_nan=False,
        separators=(",", ":"),
    ).encode("utf-8")


def digest(value):
    return hashlib.sha256(encode(value)).hexdigest()


def parse(raw):
    def unique(pairs):
        result = {}
        for key, value in pairs:
            require(key not in result, "duplicate field")
            result[key] = value
        return result

    require(len(raw) <= MAX_BYTES, "oversized document")
    return json.loads(raw, object_pairs_hook=unique)


@dataclass(frozen=True)
class Model:
    provider: str
    model: str
    effort: str = "low"

    def __post_init__(self):
        require(
            text_id(self.provider) and text_id(self.model) and text_id(self.effort),
            "invalid model identity",
        )


@dataclass(frozen=True)
class Policy:
    models: tuple[Model, ...]
    default: str
    on_uncertain: str | None = None
    max_calls: int = 1

    def __post_init__(self):
        require(
            type(self.max_calls) is int and 0 <= self.max_calls <= 2,
            "invalid call budget",
        )
        require(
            1 <= len(self.models) <= 16
            and len({m.model for m in self.models}) == len(self.models),
            "expected unique allowed model IDs",
        )
        self.resolve(self.default)
        if self.on_uncertain is not None:
            self.resolve(self.on_uncertain)

    def resolve(self, model):
        chosen = next((m for m in self.models if m.model == model), None)
        require(chosen is not None, "model is not enabled by the Host")
        return chosen

    @classmethod
    def load(cls, settings):
        require(
            isinstance(settings, dict)
            and set(settings) <= {"models", "default", "on_uncertain", "max_calls"},
            "unknown policy fields",
        )
        return cls(
            **{**settings, "models": tuple(Model(**v) for v in settings["models"])}
        )


@dataclass(frozen=True)
class Reply:
    """Provider identity and usage come from the Host, not the model text."""

    provider: str
    model: str
    request_id: str
    response: str
    input_tokens: int | None = None
    cached_input_tokens: int | None = None
    output_tokens: int | None = None


def request(policy, catalog, brief, *, model=None):
    """Return a minimal handoff. No window IDs, local steps or screenshots."""
    chosen = policy.resolve(policy.default if model is None else model)
    require(policy.max_calls > 0, "inference disabled")
    require(
        isinstance(brief, str) and 0 < len(brief.strip()) <= 1024,
        "invalid or empty brief",
    )
    require(isinstance(catalog, dict) and 1 <= len(catalog) <= 32, "invalid catalog")
    choices = []
    for key, recipe in catalog.items():
        require(
            text_id(key)
            and isinstance(recipe, dict)
            and set(recipe) == {"description", "steps"},
            "invalid trusted recipe",
        )
        require(
            isinstance(recipe["description"], str)
            and 0 < len(recipe["description"].strip()) <= 240,
            "invalid public description",
        )
        require(
            isinstance(recipe["steps"], list) and 1 <= len(recipe["steps"]) <= 64,
            "expected one to 64 steps",
        )
        choices.append({"id": key, "description": recipe["description"]})
    require(len(encode(catalog)) <= MAX_BYTES, "oversized catalog")
    fields = {
        "version": 1,
        **asdict(chosen),
        "brief": brief,
        "choices": choices,
        "instruction": 'Choose one allowed recipe for the goal. Reply only with {"select":"ID"}, {"decision":"observe"} for missing evidence, or {"decision":"uncertain"} for review. Never issue input.',
    }
    return {**fields, "request_id": digest([fields, catalog])}


def select(req, reply):
    require(
        (req["provider"], req["model"], req["request_id"])
        == (reply.provider, reply.model, reply.request_id),
        "provider or request changed",
    )
    for count in (reply.input_tokens, reply.cached_input_tokens, reply.output_tokens):
        require(count is None or (type(count) is int and count >= 0), "invalid usage")
    if reply.cached_input_tokens is not None:
        require(
            reply.input_tokens is not None
            and reply.cached_input_tokens <= reply.input_tokens,
            "invalid cache count",
        )
    require(
        isinstance(reply.response, str) and len(reply.response) <= 1024,
        "invalid response",
    )
    decoded = parse(reply.response)
    if decoded == {"decision": "observe"}:
        return "observe", None
    if decoded == {"decision": "uncertain"}:
        return "review", None
    require(
        isinstance(decoded, dict)
        and set(decoded) == {"select"}
        and decoded["select"] in [c["id"] for c in req["choices"]],
        "not a permitted selection",
    )
    return "selected", decoded["select"]


def bind(catalog, selection, binding):
    """Apply a trusted current binding only after resolving an allowed recipe."""
    require(isinstance(selection, str) and selection in catalog, "unknown recipe")
    require(
        set(binding) == {"target", "anchor", "max_nodes", "max_depth"},
        "invalid binding",
    )
    require(isinstance(binding["target"], dict), "missing target")
    for key in ("process_id", "window_handle"):
        value = binding["target"].get(key)
        require(type(value) is int and value > 0, "expected positive native identity")
    steps = catalog[selection]["steps"]
    require(isinstance(steps, list) and 1 <= len(steps) <= 64, "invalid step budget")
    plan = {"version": 2, **binding, "steps": steps}
    # The runtime separately validates the entire schema and the live target.
    return parse(encode(plan))


def route(
    policy: Policy,
    catalog,
    brief,
    *,
    model=None,
    known=None,
    invoke: Callable[[dict], Reply] | None = None,
    is_active: Callable[[], bool] | None = None,
):
    """One local match or one model call. Explicit review can opt into one escalation."""
    if known is not None:
        if is_active is not None and not is_active():
            return {"decision": "stopped", "selection": None, "calls": []}
        require(known in catalog, "unknown local recipe")
        require(model is None, "choose a known recipe or request a model")
        return {"decision": "selected", "selection": known, "calls": []}
    require(invoke is not None, "an Agent Host model callback is required")
    target = policy.default if model is None else model
    history = []
    outcome, selected = "review", None
    for i in range(policy.max_calls):
        if is_active is not None and not is_active():
            return {"decision": "stopped", "selection": None, "calls": history}
        req = request(policy, catalog, brief, model=target)
        started = time.perf_counter_ns()
        reply = invoke(parse(encode(req)))
        elapsed = round((time.perf_counter_ns() - started) / 1e6, 3)
        outcome, selected = select(req, reply)
        history.append(
            {
                **{k: v for k, v in asdict(reply).items() if k != "response"},
                "elapsed_ms": elapsed,
            }
        )
        if is_active is not None and not is_active():
            return {"decision": "stopped", "selection": None, "calls": history}
        if (
            outcome != "review"
            or not policy.on_uncertain
            or policy.on_uncertain == target
            or i > 0
        ):
            break
        target = policy.on_uncertain
    return {"decision": outcome, "selection": selected, "calls": history}


def load_file(path):
    with path.open("rb") as f:
        return parse(f.read(MAX_BYTES + 1))


def main(argv=None):
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("operation", choices=("request", "bind"))
    p.add_argument("--policy", type=Path, required=True)
    p.add_argument("--catalog", type=Path, required=True)
    p.add_argument("--brief", required=True)
    p.add_argument("--model", help="Host-enabled model ID for this call only")
    p.add_argument("--reply", type=Path)
    p.add_argument("--binding", type=Path)
    args = p.parse_args(argv)
    try:
        policy = Policy.load(load_file(args.policy))
        catalog = load_file(args.catalog)
        handoff = request(policy, catalog, args.brief, model=args.model)
        if args.operation == "request":
            require(
                not args.reply and not args.binding,
                "request cannot consume local credentials",
            )
            value = handoff
        else:
            require(
                args.reply and args.binding,
                "bind requires a Host reply and current target",
            )
            reply = Reply(**load_file(args.reply))
            outcome, selection = select(handoff, reply)
            if outcome != "selected":
                print(json.dumps({"decision": outcome}))
                return 2
            value = bind(catalog, selection, load_file(args.binding))
        sys.stdout.buffer.write(encode(value) + b"\n")
        return 0
    except (ValueError, TypeError, KeyError, OSError, RecursionError):
        p.error("invalid routing request or plan. No action was sent.")


if __name__ == "__main__":
    raise SystemExit(main())
