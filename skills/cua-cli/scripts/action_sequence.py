"""Run a finite action plan on the caller's existing, attested DCC-CUA task.

call(method, params) must return the task's checked structured receipt and raise
on MCP or Host failure. journal is caller-owned and survives exceptions. verify,
when supplied, checks the application's effect before the next step.
"""

from dataclasses import dataclass
from time import perf_counter


@dataclass
class WindowReadback:
    """Evidence plus the latest snapshot obtained by a verifier on this task."""
    evidence: object
    snapshot: dict


def run_sequence(steps, dispatch, journal, verify=None, next_observation=None, *, capture_final=False):
    if not isinstance(steps, list) or not 1 <= len(steps) <= 64:
        raise ValueError("expected 1–64 declared steps")
    for number, step in enumerate(steps, 1):
        if not isinstance(step, dict) or not isinstance(step.get("action"), str):
            raise ValueError(f"invalid step {number}")
    for number, step in enumerate(steps, 1):
        entry = {"step": len(journal) + 1, "action": step["action"], "status": "pending"}
        journal.append(entry)
        start = perf_counter()
        failure_status = "dispatch_unconfirmed"
        try:
            last = number == len(steps)
            receipt = dispatch(step, last)
            entry["dispatch_ms"] = round((perf_counter() - start) * 1000)
            entry["status"] = "delivered"
            if next_observation is not None:
                entry["delivery_status"] = receipt["status"]
                if not last or capture_final:
                    failure_status = "observation_failed"
                    next_observation(receipt)
            if verify is not None:
                failure_status = "verification_failed"
                entry["readback"] = verify(step, receipt)
                entry["status"] = "verified"
        except Exception:
            entry["status"] = failure_status
            raise
        finally:
            entry["elapsed_ms"] = round((perf_counter() - start) * 1000)


def _snapshot_image_meta(snapshot):
    if not isinstance(snapshot, dict):
        return None, 0
    observed = snapshot.get("observation") if isinstance(snapshot.get("observation"), dict) else {}
    image_path = snapshot.get("image_path") or observed.get("image_path")
    image_bytes = snapshot.get("image_bytes", observed.get("image_bytes", 0))
    if not isinstance(image_path, str) or not image_path.strip():
        image_path = None
    if type(image_bytes) is not int or image_bytes < 0:
        image_bytes = 0
    return image_path, image_bytes


def _window_task_identity(response, target):
    context = response.get("task_context") or {}
    bound = context.get("target") or {}
    window = (bound.get("process_id"), bound.get("window_handle"))
    identity = (context.get("runtime_version"), context.get("task_id"))
    if (context.get("provider") != "dcc-cua" or window != target
            or not all(type(value) is int and value > 0 for value in window)
            or not all(isinstance(value, str) and value.strip() for value in identity)):
        raise RuntimeError("sequence requires the exact window task context")
    return identity


def window_sequence(call, target, initial_snapshot, steps, journal, verify=None, *, capture_final=False,
                    verifier_captures=False, sash_context=None, milestone_id=None, milestone_summary=None,
                    batch_id=None):
    """Optionally return the final bound snapshot for another plan on this task.

    Set verifier_captures only when verify always takes a fresh snapshot on
    this task and returns WindowReadback. This replaces the Host's automatic
    post-capture. The initial and verifier snapshots must include task_context.

    When ``sash_context`` (a ``SashObservationContext``) is supplied, each captured
    post-action observation is recorded into the bounded recent window. If the
    sequence fails or blocks, recent frames are preserved fail-closed. If the
    sequence completes cleanly and ``milestone_id`` is given, the verified outcome
    is committed as an episodic milestone and prior recent frames are sawtooth-flushed.
    """
    if milestone_id is not None and sash_context is None:
        raise ValueError("milestone_id requires sash_context")
    if type(verifier_captures) is not bool:
        raise ValueError("verifier_captures must be boolean")
    if verifier_captures and not callable(verify):
        raise ValueError("verifier_captures requires a verifier")
    task = _window_task_identity(initial_snapshot, target) if verifier_captures else None
    seen = set() if verifier_captures else None

    def validate_snapshot(snapshot):
        if not isinstance(snapshot, dict) or not isinstance(snapshot.get("observation"), dict):
            raise RuntimeError("sequence observation missing")
        observed = snapshot["observation"]
        window = (observed.get("process_id"), observed.get("window_handle"))
        if window != target:
            raise RuntimeError("sequence observation target changed")
        if not snapshot.get("observation_id"):
            raise RuntimeError("sequence observation ID missing")
        if seen is not None:
            token = snapshot["observation_id"]
            if (snapshot.get("type") != "snapshot" or snapshot.get("success", True) is not True
                    or snapshot.get("status", "succeeded") != "succeeded"
                    or not all(type(value) is int for value in window)
                    or _window_task_identity(snapshot, target) != task
                    or not isinstance(token, str) or not token.strip()
                    or token != observed.get("observation_id") or token in seen):
                raise RuntimeError("expected a fresh snapshot from the same window task")
            seen.add(token)

    current_snapshot = initial_snapshot
    validate_snapshot(current_snapshot)
    start_step_index = len(journal)

    def _record_recent(action_name, snapshot, delivery_status, verified):
        if sash_context is None:
            return
        from sash_context import RecentObservation
        image_path, image_bytes = _snapshot_image_meta(snapshot)
        sash_context.record_recent(RecentObservation(
            step=len(journal),
            action=action_name,
            observation_id=snapshot["observation_id"],
            image_path=image_path,
            image_bytes=image_bytes,
            delivery_status=delivery_status,
            verified=verified,
        ))

    def dispatch(action, last):
        capture = not verifier_captures and (not last or capture_final)
        receipt = call("execute_action", {"observation_id": current_snapshot["observation_id"],
                                         "action": action, "capture_after": capture})
        if receipt.get("status") != "succeeded":
            raise RuntimeError("window action did not complete")
        if verifier_captures and (
            receipt.get("type") != "action_completed" or receipt.get("success") is not True
            or receipt.get("observation_required") is not True or "post_snapshot" in receipt
            or receipt.get("completion_unknown") or receipt.get("completion", "known") != "known"
            or receipt.get("action_attempted", True) is not True or receipt.get("input_sent", "sent") != "sent"
            or _window_task_identity(receipt, target) != task
        ):
            raise RuntimeError("unconfirmed window action on the bound task")
        return receipt

    def next_observation(receipt):
        nonlocal current_snapshot
        if verifier_captures:
            return
        post = receipt["post_snapshot"]
        if post.get("success") is False:
            if post.get("action_was_executed") is not True or receipt.get("observation_required") is not True:
                raise RuntimeError("post-action capture is ambiguous")
            post = call("snapshot", {})
        validate_snapshot(post)
        current_snapshot = post
        if verify is None:
            _record_recent(journal[-1]["action"], current_snapshot, receipt.get("status", "succeeded"), False)

    def verify_effect(action, receipt):
        nonlocal current_snapshot
        result = verify(action, receipt)
        if verifier_captures and not isinstance(result, WindowReadback):
            raise RuntimeError("verifier must return a WindowReadback")
        if isinstance(result, WindowReadback):
            validate_snapshot(result.snapshot)
            current_snapshot = result.snapshot
            _record_recent(action["action"], current_snapshot, receipt.get("status", "succeeded"), True)
            return result.evidence
        _record_recent(action["action"], current_snapshot, receipt.get("status", "succeeded"), True)
        return result

    try:
        run_sequence(steps, dispatch, journal, verify_effect if verify is not None else None, next_observation,
                     capture_final=capture_final)
    except Exception as exc:
        if sash_context is not None:
            sash_context.mark_blocked(str(exc) or type(exc).__name__)
        raise

    if sash_context is not None and milestone_id is not None:
        anchor_path, anchor_bytes = _snapshot_image_meta(current_snapshot)
        completed_entries = journal[start_step_index:]
        sash_context.commit_milestone(
            milestone_id,
            batch_id=batch_id or milestone_id,
            observation_id=current_snapshot["observation_id"],
            summary=milestone_summary or f"Completed {len(completed_entries)} action(s) in {milestone_id}",
            verified_facts={
                "steps": len(completed_entries),
                "actions": [entry["action"] for entry in completed_entries],
                "verified_steps": sum(1 for entry in completed_entries if entry.get("status") == "verified"),
            },
            anchor_image_path=anchor_path,
            anchor_image_bytes=anchor_bytes,
        )
    return current_snapshot if capture_final else None


def browser_pointer_sequence(call, target_id, tab_id, steps, journal, verify=None):
    """Resolve unique labels from a fresh semantic snapshot on the bound tab."""
    target = {"target_id": target_id, "tab_id": tab_id}
    for step in steps:
        if step.get("action") not in {"move", "click", "drag"} or not step.get("target"):
            raise ValueError("expected a named move, click or drag target")
        if (step["action"] == "drag") != bool(step.get("destination")):
            raise ValueError("only a drag takes a destination")

    def dispatch(step, _last):
        seen = call("browser_snapshot", dict(target, snapshot_format="semantic_v2"))

        def ref(label):
            matches = [row["ref"] for row in seen["refs"] if row.get("label", row.get("name")) == label]
            if len(matches) != 1:
                raise RuntimeError(f"expected one current browser reference for {label!r}")
            return matches[0]

        request = dict(target, snapshot_id=seen.get("snapshot_id") or seen["snapshot"]["id"],
                       ref=ref(step["target"]), input_route="trusted")
        if step["action"] == "click":
            return call("browser_click", request)
        request["action"] = "hover" if step["action"] == "move" else "drag"
        if step["action"] == "drag":
            request["destination_ref"] = ref(step["destination"])
        return call("browser_pointer", request)

    run_sequence(steps, dispatch, journal, verify)


def timed_trajectory_chunk(observation_id, slices, *, capture_final=True):
    """Build and validate a bounded Lumine2-style timed-slice trajectory chunk.

    Mirrors ``dcc_cua_protocol::action_chunk::TimedTrajectoryRequest``:
    1..=16 slices, each 16..=100ms, total duration <= 500ms, always interruptible.
    """
    if not isinstance(observation_id, str) or not observation_id.strip():
        raise ValueError("observation_id must be a non-empty string")
    if not isinstance(slices, list) or not 1 <= len(slices) <= 16:
        raise ValueError("trajectory requires 1..=16 slices")
    normalized = []
    total_ms = 0
    for idx, sl in enumerate(slices):
        if not isinstance(sl, dict):
            raise ValueError(f"slice {idx} must be a dict")
        duration = sl.get("duration_ms", 33)
        if type(duration) is not int or not 16 <= duration <= 100:
            raise ValueError(f"slice {idx} duration_ms must be 16..=100")
        dx = sl.get("dx", 0)
        dy = sl.get("dy", 0)
        if type(dx) is not int or type(dy) is not int or abs(dx) > 2000 or abs(dy) > 2000:
            raise ValueError(f"slice {idx} dx/dy out of bounds")
        wheel_x = sl.get("wheel_x", 0)
        wheel_y = sl.get("wheel_y", 0)
        if type(wheel_x) is not int or type(wheel_y) is not int or abs(wheel_x) > 20 or abs(wheel_y) > 20:
            raise ValueError(f"slice {idx} wheel out of bounds")
        held_keys = list(sl.get("held_keys", []))
        mouse_buttons = list(sl.get("mouse_buttons", []))
        if len(held_keys) > 6 or any(not isinstance(k, str) or not k.strip() for k in held_keys):
            raise ValueError(f"slice {idx} invalid held_keys")
        if len(mouse_buttons) > 3 or any(b not in {"left", "middle", "right"} for b in mouse_buttons):
            raise ValueError(f"slice {idx} invalid mouse_buttons")
        total_ms += duration
        normalized.append({
            "duration_ms": duration,
            "dx": dx,
            "dy": dy,
            "wheel_x": wheel_x,
            "wheel_y": wheel_y,
            "held_keys": held_keys,
            "mouse_buttons": mouse_buttons,
        })
    if total_ms > 500:
        raise ValueError(f"trajectory total duration {total_ms}ms exceeds 500ms")
    return {
        "mode": "trajectory",
        "observation_id": observation_id,
        "slices": normalized,
        "interruptible": True,
        "capture_final": bool(capture_final),
        "total_duration_ms": total_ms,
    }
