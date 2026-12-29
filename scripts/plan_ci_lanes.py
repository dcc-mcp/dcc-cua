"""Derive every automatic check from the same immutable Git diff."""
from __future__ import annotations

import json
import os
from pathlib import Path
import re
import subprocess
import sys


FULL = [
    dict(os="windows-latest", platform="windows-x86_64", verify_job_minutes=45),
    dict(os="ubuntu-latest", platform="linux-x86_64", verify_job_minutes=45),
    dict(os="macos-15", platform="macos-aarch64", arch="arm64", verify_job_minutes=45),
    dict(os="macos-26-intel", platform="macos-x86_64", arch="x86_64", verify_job_minutes=60),
]

# Only reviewed source boundaries can narrow CI. Manifests, generated inputs,
# release anchors, workflow changes and unrecognized paths take the full plan.
WINDOWS = re.compile(
    r"crates/dcc-cua-(?:uia|platform-windows)/src/.+\.rs"
    r"|crates/dcc-cua-core/src/(?:runtime/windows_(?:input|pixel_input|held_key)"
    r"|windows_uia_fallback)(?:/.*)?\.rs"
)
LINUX = re.compile(r"crates/dcc-cua-core/src/runtime/linux_pixels(?:/.*)?\.rs")
MACOS = re.compile(
    r"crates/dcc-cua-core/src/(?:runtime/macos_pixels(?:/.*)?\.rs|macos_frame\.(?:rs|m))"
    r"|crates/dcc-cua-e2e/tests/macos_text_focus\.rs"
)
RUST = re.compile(r"crates/dcc-cua-([\w-]+)/(?:src|tests|examples|benches)/.+\.rs")
# These modules share the wire format, browser fixtures or native host.
BROWSER_DEPENDENCIES = {"browser", "protocol", "cli", "host"}
SHARED_CRATES = BROWSER_DEPENDENCIES | {
    "client", "core", "e2e", "interrupt", "profiles", "sdk", "semantic-profiles",
    "shm", "showcase",
}
GENERATED = re.compile(r"(?:^|[/._-])(?:generated|autogen|codegen)(?:[/._-]|$)")
DOC_NAME = re.compile(r"(?:.*/)?(?:README|CHANGELOG|CONTRIBUTING|AGENTS)(?:\.[\w-]+)?\.md")
EXTENSION = re.compile(
    r"browser-extension/chrome/(?:entrypoints/.*\.(?:ts|css|html)|tests/.*\.test\.ts"
    r"|[a-z-]+\.ts|public/icons/[^/]+\.png)"
)


def is_document(path: str) -> bool:
    # Packaged skills, plugin instructions and license inventories are inputs.
    if path.startswith(("assets/", "skills/", "plugins/", ".github/")):
        return False
    if path.startswith("docs/") and path.endswith((".md", ".mdx", ".rst", ".txt")):
        return True
    if path.startswith(("docs/showcase/", "docs/design/")):
        return path.endswith((".png", ".webp", ".jpg", ".gif", ".mp4"))
    if path.startswith(("browser-extension/chrome/store/", "benchmarks/results/")):
        return path.endswith(".md")
    return DOC_NAME.fullmatch(path) is not None


def plan_checks(paths: list[str], event: str, *, run_macos: bool | None = None) -> dict:
    platforms = set()
    browser = False
    mac_specific = False
    full = not paths or event not in {"push", "pull_request"}
    for path in paths:
        if is_document(path):
            continue
        mac_specific |= "macos" in path.lower()
        if GENERATED.search(path.lower()):
            full = True
            break
        if EXTENSION.fullmatch(path):
            browser = True
        elif WINDOWS.fullmatch(path):
            # The worker and its portable stubs also compile under Linux.
            platforms.update(("windows", "linux"))
        elif LINUX.fullmatch(path):
            platforms.add("linux")
        elif MACOS.fullmatch(path):
            platforms.add("macos")
        elif (crate := RUST.fullmatch(path)) and crate[1] in SHARED_CRATES:
            platforms.update(("windows", "linux", "macos"))
            browser |= crate[1] in BROWSER_DEPENDENCIES
        else:
            full = True
            break

    if full:
        browser = True
        platforms = {"windows", "linux", "macos"}
    if platforms:
        tier = "full" if full else "native"
    else:
        tier = "browser" if browser else "docs"
    native = [lane for lane in FULL if lane["platform"].split("-")[0] in platforms]
    # Gate macOS runners on PRs behind the ci:macos label unless the diff is macOS-specific.
    # Push to main, workflow_dispatch, and ci:macos-labeled PRs keep macOS enabled.
    if event == "pull_request" and run_macos is False and not mac_specific:
        native = [lane for lane in native if lane["platform"].split("-")[0] != "macos"]
    # Keep the existing PR split for portable Rust code. macOS-specific diffs,
    # release/build inputs, unknowns and pushes retain all selected architectures.
    portable_pr = event == "pull_request" and not full and not mac_specific
    if portable_pr:
        native = [lane for lane in native if lane.get("arch") != "x86_64"]
    # Blender and benchmarks have one job per OS, never a second Intel job.
    hosts = [lane for lane in native if lane.get("arch") != "x86_64"]

    if portable_pr:
        hosts = [lane for lane in hosts if lane.get("arch") != "arm64"]

    def matrix(lanes, fields):
        return {"include": [{key: row[key] for key in fields if key in row} for row in lanes]}

    return {
        "tier": tier,
        "browser": browser,
        "matrix": {"include": native},
        "blender": matrix(hosts, ("os", "arch")),
        "benchmarks": matrix(hosts, ("os", "platform", "arch")),
    }


def changed_paths(event: str, base: str, head: str) -> list[str]:
    if event not in {"pull_request", "push"} or not all(
        re.fullmatch(r"[0-9a-f]{40}", sha) and sha != "0" * 40 for sha in (base, head)
    ):
        return []
    # A push can span several commits. A PR needs its merge base instead.
    span = "..." if event == "pull_request" else ".."
    diff = subprocess.run(
        ["git", "diff", "--name-only", "-z", "--no-renames", f"{base}{span}{head}", "--"],
        capture_output=True, check=False,
    )
    if diff.returncode or not diff.stdout.endswith(b"\0"):
        print("::warning::Exact diff unavailable or empty; keeping full CI", file=sys.stderr)
        return []
    return diff.stdout[:-1].decode("utf-8", errors="surrogateescape").split("\0")


def check_documents(paths: list[str]) -> None:
    for path in paths:
        if not is_document(path) or not path.endswith((".md", ".mdx", ".rst", ".txt")):
            continue
        file = Path(path)
        if file.is_symlink():
            raise ValueError("document must not be a symbolic link")
        if not file.is_file():  # Removed or renamed away.
            continue
        text = file.read_text(encoding="utf-8-sig")
        if not text.strip() or "\0" in text or re.search(r"^(?:<<<<<<< |>>>>>>> )", text, re.M):
            raise ValueError(f"empty, binary or conflicted document: {path!r}")


def main(event: str, base: str, head: str) -> None:
    paths = changed_paths(event, base, head)
    check_documents(paths)
    run_macos = os.environ.get("CI_RUN_MACOS", "true").lower() != "false"
    plan = plan_checks(paths, event, run_macos=run_macos)
    for key, value in plan.items():
        encoded = value if isinstance(value, str) else json.dumps(value, separators=(",", ":"))
        print(f"{key}={encoded}")


if __name__ == "__main__":
    main(*sys.argv[1:])
