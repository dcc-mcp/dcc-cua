"""Stateless readback policy for a single already authorized DCC-CUA window.

The selector chooses one bounded next step from current evidence. No history,
I/O, sleeps, untrusted code, remembered element tokens, or implicit retries
live in the tree. The driver owns the immutable grant and rechecks the target.
"""

from __future__ import annotations

from dataclasses import dataclass
from enum import Enum


class Step(str, Enum):
    STOP = "stop"
    VERIFY = "verified"
    RESOLVE_GROUP = "resolve_tab_in_group"
    REQUIRE_PAIRING = "explicit_pairing_required"
    READ_CONTROLS = "accessibility_snapshot"
    WAIT_FOR_CHANGE = "wait_for_change"
    READ_PIXELS = "snapshot"
    REVIEW = "review"


@dataclass(frozen=True, slots=True)
class Evidence:
    # Trust comes from the caller's exact-window task, never the observed UI.
    bound: bool
    interrupted: bool = False
    uncertain_input: bool = False
    needs_tab: bool = False
    group_checked: bool = False
    tab_matches: bool = False
    pairing_required: bool = False
    verified: bool = False
    ambiguous: bool = False
    controls_available: bool = False
    controls_checked: bool = False
    live_sequence: int | None = None
    changed: bool = False
    pixels_available: bool = False
    pixels_checked: bool = False
    timed_out: bool = False


def decide(evidence: Evidence) -> Step:
    """Tick a priority selector. A failed safety guard is always terminal."""
    e = evidence
    if not e.bound or e.interrupted or e.uncertain_input:
        return Step.STOP
    if e.ambiguous:
        return Step.REVIEW
    if e.needs_tab:
        if not e.group_checked:
            return Step.RESOLVE_GROUP
        if not e.tab_matches:
            return Step.REVIEW
        if e.pairing_required:
            return Step.REQUIRE_PAIRING
    if e.verified:
        return Step.VERIFY
    if e.timed_out:
        return Step.REVIEW
    if e.controls_available and not e.controls_checked:
        return Step.READ_CONTROLS
    if e.pixels_available and e.live_sequence is not None and not e.changed:
        return Step.WAIT_FOR_CHANGE
    if e.pixels_available and not e.pixels_checked:
        return Step.READ_PIXELS
    return Step.REVIEW


@dataclass(frozen=True, slots=True)
class Control:
    """An exact read-only predicate. Expressions and name substrings are not supported."""

    name: str
    role: str | None = None
    checked: bool | None = None

    def matches(self, node: dict) -> bool:
        return (
            node.get("name") == self.name
            and node.get("offscreen") is False
            and node.get("enabled") is True
            and (self.role is None or node.get("role") == self.role)
            and (self.checked is None or node.get("checked") is self.checked)
        )


def assess_controls(
    root: dict, goals: tuple[Control, ...], *, max_nodes: int | None = None
) -> Step:
    """Check a whole set at once. Never treat an omitted or hidden node as success."""
    if (
        not goals
        or not isinstance(root, dict)
        or root.get("degraded")
        or root.get("truncated", False) is not False
        or (root.get("backend") == "windows_uia" and "truncated" not in root)
        or root.get("accessibility_available") is False
        or "diff" in root
        or not isinstance(root.get("elements"), list)
    ):
        return Step.REVIEW
    if max_nodes is not None or "projection" in root:
        # As in the checked-plan reader, the pre-filter count must leave
        # room below the requested limit. An omitted duplicate could otherwise
        # make a single projected row look unique.
        total = root.get("full_node_count")
        if (
            root.get("projection") != "control_names"
            or root.get("accessibility_available") is not True
            or type(max_nodes) is not int
            or type(total) is not int
            or type(root.get("node_count")) is not int
            or len(root["elements"]) != root["node_count"]
            or not 0 < root["node_count"] <= total < max_nodes
        ):
            return Step.REVIEW
    selected = {}
    for goal in goals:
        if not goal.name.strip() or goal.name in selected:
            return Step.REVIEW
        selected[goal.name] = []
    for node in root["elements"]:
        if not isinstance(node, dict) or not isinstance(node.get("name"), str):
            return Step.REVIEW
        if node.get("name") in selected:
            selected[node["name"]].append(node)
    if any(len(rows) != 1 for rows in selected.values()):
        return Step.REVIEW
    return (
        Step.VERIFY
        if all(goal.matches(selected[goal.name][0]) for goal in goals)
        else Step.REVIEW
    )


def check_controls(task, goals, *, depth=16, nodes=1000):
    """One granted read, many checks, a small result. No element token escapes."""
    goals = tuple(goals)
    if not goals or len(goals) > 32 or len({g.name for g in goals}) != len(goals):
        raise ValueError("expected 1–32 distinct control names")
    if type(nodes) is not int or not 1 <= nodes <= 5000:
        raise ValueError("expected a node budget of 1–5000")
    pid, hwnd = getattr(task, "pid", None), getattr(task, "hwnd", None)
    bound = bool(task.task_id) and all(type(v) is int and v > 0 for v in (pid, hwnd))
    step = decide(Evidence(bound=bound, controls_available=True))
    if step is not Step.READ_CONTROLS:
        return {"decision": step.value}
    response = task.call(
        step.value,
        {"max_depth": depth, "max_nodes": nodes},
        control_names=[g.name for g in goals],
    )
    result = response.get("structuredContent") if isinstance(response, dict) else None
    target = result.get("target") if isinstance(result, dict) else None
    if (
        not isinstance(target, dict)
        or type(target.get("process_id")) is not int
        or type(target.get("window_handle")) is not int
        or target["process_id"] != pid
        or target["window_handle"] != hwnd
    ):
        return {"decision": Step.STOP.value}
    if result.get("type") != "accessibility_snapshot" or not all(
        isinstance(result.get(key), str) and result[key].strip()
        for key in ("observation_id", "accessibility_state_id")
    ):
        return {"decision": Step.REVIEW.value}
    status = assess_controls(result.get("root"), goals, max_nodes=nodes)
    return {"decision": status.value, "controls": len(goals)}


def wait_visual(task, *, timeout_ms=250, region=None, prefer_controls=False):
    """Wait locally, using the last live frame from this task as the baseline.

    A wake-up means a fresh decision may be useful. It does not prove an
    effect, produce an observation, or allow reuse of the pre-wait token.
    """
    sequence = task.last_sequence
    stream = task.stream_id
    if not task.live or not sequence or not stream or not 1 <= timeout_ms <= 500:
        raise ValueError("requires an active live decision frame and a bounded timeout")
    step = decide(
        Evidence(
            bound=bool(task.task_id), pixels_available=True, live_sequence=sequence
        )
    )
    if step is not Step.WAIT_FOR_CHANGE:
        return step
    wait = {"stream_id": stream, "after_sequence": sequence, "timeout_ms": timeout_ms}
    if region is not None:
        if (
            not isinstance(region, (tuple, list))
            or len(region) != 4
            or not all(type(v) is int for v in region)
        ):
            raise ValueError("expected (x, y, width, height) in native window pixels")
        x, y, width, height = region
        if not task.shape or len(task.shape) != 2:
            raise ValueError("a full-size decision frame is required")
        sw, sh = task.shape
        if min(x, y) < 0 or min(width, height) < 1 or x + width > sw or y + height > sh:
            raise ValueError("region outside decision frame")
        wait["region"] = {
            "x": x,
            "y": y,
            "width": width,
            "height": height,
            "source_width": sw,
            "source_height": sh,
        }
    task.last_observation = None
    reply = task.call(
        "live_observation_state",
        {"wait_for_change": wait},
    )["structuredContent"]["result"]
    outcome = reply.get("wait_outcome")
    if (
        reply.get("active") is not True
        or reply.get("paused")
        or reply.get("terminal_reason")
        or reply.get("stream_id") != stream
        or reply.get("after_sequence") != sequence
        or type(reply.get("latest_sequence")) is not int
        or reply["latest_sequence"] < sequence
        or outcome not in {"timeout", "resync", "changed"}
    ):
        return Step.STOP
    if region is not None:
        if outcome == "resync":
            return Step.READ_PIXELS
        if reply.get("region_checked") is not True:
            return Step.STOP
    if outcome == "timeout":
        return Step.WAIT_FOR_CHANGE
    if reply["latest_sequence"] == sequence:
        return Step.STOP
    return decide(
        Evidence(
            bound=True,
            pixels_available=True,
            live_sequence=sequence,
            changed=True,
            controls_available=prefer_controls and outcome == "changed",
        )
    )


def observe_controls_on_change(
    visual, semantic, goals, *, region, timeout_ms=250, depth=16, nodes=1000
):
    """Consume a stream notification and return only the local predicate result.

    The visual worker compares exact source bytes. It does not forward images
    to the planner. An independent semantic task must have its own grant for
    the same native instance. No click or retry is performed here.
    """
    identity = ("pid", "hwnd", "birth", "binary_hash")
    if (
        not visual.task_id
        or not semantic.task_id
        or not all(
            getattr(visual, k) and getattr(visual, k) == getattr(semantic, k)
            for k in identity
        )
    ):
        return {"decision": Step.STOP.value}
    step = wait_visual(
        visual, timeout_ms=timeout_ms, region=region, prefer_controls=True
    )
    if step is not Step.READ_CONTROLS:
        return {"decision": step.value}
    return check_controls(semantic, goals, depth=depth, nodes=nodes)


@dataclass(frozen=True, slots=True)
class BrowserTarget:
    """The pairing must come from this connection, not from a stored tab id."""

    provider_id: str
    window_id: int
    paired_tab_id: int
    origin: str
    group: str
    url: str


def resolve_group(task, target: BrowserTarget) -> tuple[Step, int | None]:
    """Check the exact saved destination before any search, navigation or creation."""
    from urllib.parse import urlsplit

    parts = urlsplit(target.url)
    if (
        not target.provider_id
        or not target.group.strip()
        or target.paired_tab_id <= 0
        or target.window_id <= 0
        or parts.scheme not in {"https", "http"}
        or not parts.hostname
        or parts.username is not None
        or parts.password is not None
        or f"{parts.scheme}://{parts.netloc}" != target.origin
    ):
        return Step.STOP, None
    step = decide(Evidence(bound=bool(task.task_id), needs_tab=True))
    if step is not Step.RESOLVE_GROUP:
        return step, None
    body = task.call(
        "browser_extension_call",
        {
            "provider_id": target.provider_id,
            "expected_origin": target.origin,
            "method": step.value,
            "params": {"group": target.group, "url_hint": target.url},
        },
    )["structuredContent"]
    data = body.get("result") or {}
    if (
        body.get("method") != step.value
        or body.get("provider_id") != target.provider_id
        or body.get("origin") != target.origin
        or data.get("window_id") != target.window_id
    ):
        return Step.STOP, None
    tab = data.get("tab_id")
    group = data.get("group") or {}
    exact = (
        type(tab) is int
        and tab > 0
        and data.get("url") == target.url
        and target.group in (group.get("title"), group.get("group_key"))
        and data.get("metadata_unavailable") is not True
    )
    # Return a hint to the caller, never activate, create or pair by inference.
    return decide(
        Evidence(
            bound=True,
            needs_tab=True,
            group_checked=True,
            tab_matches=exact,
            verified=exact,
            pairing_required=tab != target.paired_tab_id
            or data.get("requires_explicit_pairing") is not False,
        )
    ), tab if exact else None
