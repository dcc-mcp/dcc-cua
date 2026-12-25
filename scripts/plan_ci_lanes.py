"""Plan a conservative PR matrix; unclassified paths keep full coverage."""
from __future__ import annotations

import json
from pathlib import PurePosixPath
import re
import subprocess
import sys


FULL = [
    dict(os="windows-latest", platform="windows-x86_64", verify_job_minutes=45),
    dict(os="ubuntu-latest", platform="linux-x86_64", verify_job_minutes=45),
    dict(os="macos-15", platform="macos-aarch64", arch="arm64", verify_job_minutes=45),
    dict(os="macos-26-intel", platform="macos-x86_64", arch="x86_64", verify_job_minutes=60),
]


def select_lanes(paths: list[str]) -> tuple[str, list[dict]]:
    # The root READMEs, licenses, skills and assets are packaged; do not skip those.
    if paths and all(path.startswith("docs/") and path.endswith(".md") for path in paths):
        return "docs", FULL[1:2]  # nonempty matrix; the native jobs are skipped
    # Only the Windows-specific subprocess worker source is in the pilot.
    # Keep shared crates, Cargo metadata, CI and packaging in the full tier.
    if paths and all(
        PurePosixPath(path).is_relative_to("crates/dcc-cua-uia/src")
        and path.endswith(".rs")
        for path in paths
    ):
        return "windows", FULL[:2]
    return "full", FULL


def _touches_macos(paths: list[str]) -> bool:
    """Return True when a PR diff can affect macOS-specific code or deps."""
    return any(
        "macos" in path.lower()
        or path.endswith(".swift")
        or path in {"Cargo.toml", "Cargo.lock"}
        or path.startswith(".github/actions/select-macos-toolchain/")
        for path in paths
    )


def main(event: str, base: str, head: str) -> None:
    tier, lanes = "full", FULL
    paths: list[str] | None = None
    if event == "pull_request" and all(re.fullmatch(r"[0-9a-f]{40}", sha) for sha in (base, head)):
        diff = subprocess.run(
            ["git", "diff", "--name-only", "-z", "--no-renames", f"{base}...{head}", "--"],
            capture_output=True, check=False,
        )
        if diff.returncode == 0:
            paths = diff.stdout.decode("utf-8", errors="surrogateescape").split("\0")[:-1]
            tier, lanes = select_lanes(paths)
        else:
            print("::warning::Exact pull request diff unavailable; keeping full CI", file=sys.stderr)
    if event == "pull_request":
        # Hosted macOS runners are heavily capacity-constrained org-wide.
        # Keep macOS x86_64 for main/manual runs only, and run macOS arm64 on
        # PRs only when the diff touches macOS-sensitive paths (or diff lookup
        # failed, failing closed to keep coverage).
        lanes = [lane for lane in lanes if lane["os"] != "macos-26-intel"]
        if paths is not None and not _touches_macos(paths):
            lanes = [lane for lane in lanes if not lane["os"].startswith("macos-")]
    print(f"tier={tier}")
    print("matrix=" + json.dumps({"include": lanes}, separators=(",", ":")))


if __name__ == "__main__":
    main(*sys.argv[1:])
