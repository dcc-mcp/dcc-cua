#!/usr/bin/env python3
"""Fail closed unless the exact release source passed required workflows."""

from __future__ import annotations

import argparse
import json
import os
import re
import time
from typing import Callable
from urllib.error import HTTPError, URLError
from urllib.parse import urlencode
from urllib.request import Request, urlopen


SHA_PATTERN = re.compile(r"[0-9a-f]{40}")
REQUIRED_WORKFLOWS = (
    (".github/workflows/ci-checks.yml", "CI"),
    (".github/workflows/blender-workflows.yml", "Blender workflows"),
    (".github/workflows/vx-just-toolchain.yml", "VX + just toolchain"),
)
ACCEPTED_EVENTS = frozenset({"pull_request", "push", "workflow_dispatch"})
# Pull request CI can use a reduced matrix; production needs an exact-source
# full run from main or from a manual dispatch.
FULL_CI_EVENTS = frozenset({"push", "workflow_dispatch"})
TERMINAL_STATES = frozenset({"ready", "failed"})


def _require_source_sha(source_sha: str) -> None:
    if SHA_PATTERN.fullmatch(source_sha) is None:
        raise ValueError("release source must be a lowercase full commit SHA")


def _run_order(run: dict) -> tuple[str, int, int]:
    try:
        run_attempt = int(run.get("run_attempt", 1))
        run_id = int(run.get("id", 0))
    except (TypeError, ValueError) as error:
        raise ValueError("workflow run identity is invalid") from error
    timestamp = run.get("updated_at") or run.get("created_at") or ""
    if not isinstance(timestamp, str):
        raise ValueError("workflow run timestamp is invalid")
    return timestamp, run_attempt, run_id


def evaluate_workflow_runs(source_sha: str, runs: object) -> dict:
    """Return the exact-source CI gate result without accepting stale successes."""
    _require_source_sha(source_sha)
    if not isinstance(runs, list):
        raise TypeError("workflow runs must be a list")

    workflows = []
    overall = "ready"
    for path, label in REQUIRED_WORKFLOWS:
        accepted_events = FULL_CI_EVENTS if label == "CI" else ACCEPTED_EVENTS
        candidates = []
        for run in runs:
            if not isinstance(run, dict):
                raise TypeError("workflow run entries must be objects")
            if run.get("path") != path:
                continue
            if run.get("head_sha") != source_sha:
                continue
            if run.get("event") not in accepted_events:
                continue
            candidates.append(run)

        if not candidates:
            state = "pending"
            reason = "missing exact-source workflow run"
            latest = None
        else:
            latest = max(candidates, key=_run_order)
            status = latest.get("status")
            conclusion = latest.get("conclusion")
            if status != "completed":
                state = "pending"
                reason = f"workflow is {status or 'unknown'}"
            elif conclusion != "success":
                state = "failed"
                reason = f"workflow concluded {conclusion or 'unknown'}"
            else:
                state = "ready"
                reason = "workflow succeeded"

        if state == "failed" or (state == "pending" and overall != "failed"):
            overall = state
        workflows.append(
            {
                "path": path,
                "name": label,
                "state": state,
                "reason": reason,
                "run_id": latest.get("id") if latest else None,
                "run_attempt": latest.get("run_attempt") if latest else None,
                "conclusion": latest.get("conclusion") if latest else None,
                "status": latest.get("status") if latest else None,
                "url": latest.get("html_url") if latest else None,
            }
        )
    return {"source_sha": source_sha, "state": overall, "workflows": workflows}


def _request_json(url: str, token: str) -> object:
    request = Request(
        url,
        headers={
            "Accept": "application/vnd.github+json",
            "Authorization": f"Bearer {token}",
            "X-GitHub-Api-Version": "2022-11-28",
        },
    )
    try:
        with urlopen(request, timeout=30) as response:
            return json.load(response)
    except HTTPError as error:
        raise RuntimeError(
            f"GitHub workflow API returned HTTP {error.code}"
        ) from error
    except (OSError, URLError, json.JSONDecodeError) as error:
        raise RuntimeError("GitHub workflow API request failed") from error


def fetch_workflow_runs(
    repository: str,
    source_sha: str,
    token: str,
    api_url: str = "https://api.github.com",
    request_json: Callable[[str, str], object] = _request_json,
) -> list[dict]:
    """Read every exact-SHA workflow run, rejecting malformed API payloads."""
    _require_source_sha(source_sha)
    if not re.fullmatch(r"[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+", repository):
        raise ValueError("repository must use owner/name form")
    if not token:
        raise ValueError("GitHub token is required")
    if not re.fullmatch(r"https://[^/]+", api_url.rstrip("/")):
        raise ValueError("GitHub API URL must use HTTPS")

    runs = []
    for page in range(1, 11):
        query = urlencode({"head_sha": source_sha, "per_page": 100, "page": page})
        url = (
            f"{api_url.rstrip('/')}/repos/{repository}/actions/runs?{query}"
        )
        payload = request_json(url, token)
        if not isinstance(payload, dict) or not isinstance(
            payload.get("workflow_runs"), list
        ):
            raise ValueError("GitHub workflow API payload is invalid")
        page_runs = payload["workflow_runs"]
        for run in page_runs:
            if not isinstance(run, dict):
                raise ValueError("GitHub workflow run entry is invalid")
            if run.get("head_sha") != source_sha:
                raise ValueError("GitHub returned a workflow run for the wrong commit")
            runs.append(run)
        if len(page_runs) < 100:
            break
    else:
        raise RuntimeError("GitHub workflow run pagination exceeded the limit")
    return runs


def wait_for_success(
    *,
    repository: str,
    source_sha: str,
    token: str,
    timeout_seconds: int,
    poll_seconds: int,
    api_url: str = "https://api.github.com",
    fetch_runs: Callable[..., list[dict]] = fetch_workflow_runs,
    sleep: Callable[[float], None] = time.sleep,
    monotonic: Callable[[], float] = time.monotonic,
) -> dict:
    """Poll until every required workflow succeeds or the bounded wait expires."""
    if timeout_seconds <= 0 or poll_seconds <= 0:
        raise ValueError("timeout and poll intervals must be positive")
    deadline = monotonic() + timeout_seconds
    while True:
        result = evaluate_workflow_runs(
            source_sha,
            fetch_runs(
                repository=repository,
                source_sha=source_sha,
                token=token,
                api_url=api_url,
            ),
        )
        print(json.dumps(result, sort_keys=True), flush=True)
        if result["state"] in TERMINAL_STATES:
            return result
        remaining = deadline - monotonic()
        if remaining <= 0:
            raise TimeoutError(
                "required exact-source workflows did not finish successfully"
            )
        sleep(min(float(poll_seconds), remaining))


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--repository", required=True)
    parser.add_argument("--source-sha", required=True)
    parser.add_argument("--timeout-seconds", type=int, default=14400)
    parser.add_argument("--poll-seconds", type=int, default=30)
    parser.add_argument(
        "--api-url", default=os.environ.get("GITHUB_API_URL", "https://api.github.com")
    )
    args = parser.parse_args()
    result = wait_for_success(
        repository=args.repository,
        source_sha=args.source_sha,
        token=os.environ.get("GH_TOKEN", ""),
        timeout_seconds=args.timeout_seconds,
        poll_seconds=args.poll_seconds,
        api_url=args.api_url,
    )
    if result["state"] != "ready":
        raise SystemExit(1)


if __name__ == "__main__":
    main()
