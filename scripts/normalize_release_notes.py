"""Normalize generated native Release Please bullets without rewriting history."""
from __future__ import annotations

import argparse
import re
from pathlib import Path


def normalize(text: str, version: str, repository: str) -> str:
    repo = re.escape(f"https://github.com/{repository}")
    heading = re.compile(rf"^## \[{re.escape(version)}\]\({repo}/compare/[^)]+\)")
    entry = re.compile(
        rf"^\* (?P<subject>.+?)"
        rf"(?: \(\[#(?P<issue>\d+)\]\({repo}/(?:issues|pull)/(?P=issue)\)\))?"
        rf" \(\[[0-9a-f]{{7,40}}\]\({repo}/commit/[0-9a-f]{{7,40}}\)\)$"
    )
    menu = f"[#32768](https://github.com/{repository}/issues/32768)"
    lines = text.splitlines(keepends=True)
    active = False
    seen: dict[str, tuple[int, str | None]] = {}
    for index, line in enumerate(lines):
        if line.startswith("## "):
            if active:
                break
            active = bool(heading.match(line))
            banner = ":robot: I have created a release *beep* *boop*"
            if active and lines[0].rstrip() == banner:
                lines[0] = lines[0].replace(banner, f"Release {version}", 1)
            continue
        if not active:
            continue
        if line.strip() == "---":
            break
        if line.startswith("### "):
            seen.clear()
            continue
        match = entry.fullmatch(line.rstrip("\r\n"))
        if not match:
            continue
        subject, issue = match.groups()
        if "menu" in subject.lower() and menu in subject:
            subject = subject.replace(menu, "`#32768`")
            lines[index] = line.replace(menu, "`#32768`", 1)
        previous = seen.get(subject)
        if previous is not None:
            previous_index, previous_issue = previous
            if issue and not previous_issue:
                # Keep the PR-linked entry, including its own commit URL.
                lines[previous_index] = ""
            elif not issue or issue == previous_issue:
                lines[index] = ""
                continue
            else:
                # Two PRs may deliberately share a conventional commit title.
                continue
        seen[subject] = index, issue
    return "".join(lines)


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("path", type=Path)
    parser.add_argument("--repository", required=True)
    parser.add_argument("--version", required=True)
    args = parser.parse_args()
    original = args.path.read_bytes()
    updated = normalize(original.decode("utf-8"), args.version, args.repository)
    if original != updated.encode("utf-8"):
        args.path.write_bytes(updated.encode("utf-8"))


if __name__ == "__main__":
    main()
