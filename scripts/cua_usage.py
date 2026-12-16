"""Provider-neutral, exactly-once submission for one dedicated CUA connection.

The Host supplies numeric counters for its own current turn. There is no
transcript ingestion, provider key, window discovery or background work.
"""

from __future__ import annotations

from collections.abc import Mapping

BASE = frozenset({"input_tokens", "output_tokens"})
CACHED = "cached_input_tokens"
BOUND = 2**53


def _checked(row, *, require_cache=False):
    if not isinstance(row, Mapping) or set(row) not in (BASE, BASE | {CACHED}):
        raise ValueError("expected numeric usage only")
    if any(type(n) is not int or not 0 <= n < BOUND for n in row.values()):
        raise ValueError("invalid model counters")
    if require_cache and CACHED not in row:
        raise ValueError("expected a measured cache count")
    if row.get(CACHED, 0) > row["input_tokens"]:
        raise ValueError("cached tokens cannot exceed measured input")
    return dict(row)


def cumulative_deltas(events, *, baseline=None):
    """Convert monotonic snapshots to per-increment usage and omit duplicates.

    For a reused Agent pass its exact starting meter as baseline. A reset or
    changed counter set must be reconciled by the Host before reporting.
    """
    prior = _checked(baseline) if baseline is not None else None
    samples = []
    for event in events:
        current = _checked(event)
        if prior is None:
            prior = dict.fromkeys(current, 0)
        if current.keys() != prior.keys():
            raise ValueError("counter availability changed")
        delta = _checked({key: current[key] - prior[key] for key in current})
        if any(delta.values()):
            samples.append(delta)
        prior = current
    return samples


def checked_deltas(samples, *, require_cache=False):
    if not isinstance(samples, list) or not 1 <= len(samples) <= 64:
        raise ValueError("one to 64 usage increments required")
    rows = [_checked(row, require_cache=require_cache) for row in samples]
    if any(row.keys() != rows[0].keys() for row in rows):
        raise ValueError("inconsistent cache availability")
    if any(sum(row[key] for row in rows) >= BOUND for key in rows[0]):
        raise ValueError("unsafe cumulative total")
    return rows


def submit_after_stop(task, samples):
    """One owner, one fresh transport, one submission. Never retry partial sends.

    'task' provides task_id, cleanup and a synchronous tool(name,args) method
    on a dedicated stdio client. Call only when stop_task was acknowledged
    and before closing the transport. Do not report a second time via _meta.
    """
    if task.task_id is not None or task.cleanup.get("task") is not True:
        raise RuntimeError("a confirmed stop is required before reporting")
    rows = checked_deltas(samples)
    if getattr(task, "_usage_attempted", False):
        raise RuntimeError("already submitted or uncertain usage")
    initial = task.tool("dcc_cua_metrics", {})["structuredContent"]["model_tokens"]
    if (
        initial.get("available") is not False
        or initial.get("reported_model_calls_total") != 0
    ):
        raise RuntimeError("need an unmetered dedicated connection")
    task._usage_attempted = True
    for row in rows:
        task.tool("dcc_cua_record_model_usage", {"usage": row})
    measured = task.tool("dcc_cua_metrics", {})["structuredContent"]["model_tokens"]
    expected = {
        "reported_model_calls_total": len(rows),
        "reported_input_tokens_total": sum(row["input_tokens"] for row in rows),
        "reported_output_tokens_total": sum(row["output_tokens"] for row in rows),
    }
    if CACHED in rows[0]:
        expected["cached_input_tokens_total"] = sum(row[CACHED] for row in rows)
        expected["cache_reported_calls"] = len(rows)
    if measured.get("available") is not True or any(
        measured.get(k) != v for k, v in expected.items()
    ):
        raise RuntimeError("usage was not confirmed. Do not replay")
    return measured
