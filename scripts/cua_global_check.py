"""Audit an installed DCC-CUA and optionally reconcile an opted-in global runtime."""

from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import subprocess
from pathlib import Path, PurePosixPath

from cua_latency import ProtocolProcess
from cua_window_task import require, sha256_file


def run(command):
    return subprocess.run(
        command, capture_output=True, text=True, encoding="utf-8", timeout=60, check=True
    ).stdout.strip()


def check_route(forwarder, executable):
    import psutil

    # Do not run global maintenance as a side effect of an audit.
    env = dict(
        os.environ,
        DCC_CUA_NO_UPDATE_CHECK="1",
        DCC_MCP_DISABLE_UPDATE_CHECK="1",
        DCC_MCP_CLI_NO_UPDATE_MAINTENANCE="true",
    )
    child = ProtocolProcess([forwarder, "cua", "--", "mcp-server"], 30, env=env)
    try:
        child.start_reader()
        hello = child.request(
            "initialize",
            {
                "protocolVersion": "2025-03-26",
                "capabilities": {},
                "clientInfo": {"name": "DCC-CUA version check", "version": "1"},
            },
        )
        child.initialized()
        proc = psutil.Process(child.process.pid)
        candidates = [proc, *proc.children(recursive=True)]
        exact = any(executable.samefile(p.exe()) for p in candidates if p.is_running())
        return {"runtime": hello["serverInfo"]["version"], "same_executable": exact}
    finally:
        clean, _, _, _ = child.close()
        require(clean, "audit_process_cleanup_failed")


def paths_on_path(binary):
    matches = []
    for location in os.get_exec_path():
        match = shutil.which(binary, path=location)
        if match and Path(match).is_file() and not any(p.samefile(match) for p in matches):
            matches.append(Path(match))
    return matches


def installed_inventory(binary):
    """Inspect the component receipt and the bytes it owns. Never follow a link out of bin."""
    root = binary.resolve(strict=True).parent
    receipt = root / ".dcc-cua-install-receipt.json"
    if not receipt.exists() and not receipt.is_symlink():
        return None
    require(
        not receipt.is_symlink() and receipt.is_file() and receipt.stat().st_size <= 1024 * 1024,
        "unsafe_receipt",
    )
    manifest = json.loads(receipt.read_text(encoding="utf-8-sig"))
    require(
        manifest.get("name") == "dcc-cua"
        and manifest.get("schema_version") == 1
        and isinstance(manifest.get("files"), list)
        and 0 < len(manifest["files"]) <= 4096,
        "invalid_receipt",
    )
    verified, bad = set(), []
    for file in manifest["files"]:
        name = file["path"]
        path = PurePosixPath(name)
        require(
            name
            and not path.is_absolute()
            and path.as_posix() == name
            and ".." not in path.parts
            and "\\" not in name
            and ":" not in name
            and name not in verified
            and re.fullmatch("[0-9a-f]{64}", file["sha256"]),
            "invalid_receipt_path_or_hash",
        )
        dest = root / path
        require(dest.resolve().is_relative_to(root), "outside_install_directory")
        verified.add(name)
        if (
            not dest.is_file()
            or dest.is_symlink()
            or dest.stat().st_size > 128 * 1024 * 1024
            or sha256_file(dest) != file["sha256"]
        ):
            bad.append(name)
    require(binary.name in verified, "receipt_missing_executable")
    return {"version": manifest["version"], "files": len(verified), "mismatches": len(bad)}


def audit(online=False):
    launcher, cli = shutil.which("dccmcp"), shutil.which("dcc-cua")
    require(cli and launcher, "global_commands_missing")
    binary = Path(cli).resolve(strict=True)
    version = run([cli, "--version"]).removeprefix("dcc-cua ")
    policy = json.loads(run([cli, "update", "policy", "show"]))
    route = check_route(launcher, binary)
    inventory = installed_inventory(binary)
    result = {
        "runtime": version,
        "sha256": sha256_file(binary),
        "forwarded_runtime": route["runtime"],
        "same_executable": route["same_executable"],
        "path_copies": len(paths_on_path("dcc-cua")),
        "receipt": inventory,
        "binary_override_set": bool(os.environ.get("DCC_MCP_CUA_BINARY")),
        "policy": policy["policy"],
        "policy_persisted": policy["persisted"],
        "background_disabled_by_env": (
            os.environ.get("CI") in ("true", "1")
            or any(
                os.environ.get(name) == "1"
                for name in ("DCC_CUA_NO_UPDATE_CHECK", "DCC_MCP_DISABLE_UPDATE_CHECK")
            )
        ),
        "published_version": None,
        "update_available": None,
        "maintenance_supported": None,
    }
    if online:
        checked = json.loads(run([cli, "update", "check"]))
        require(checked["current_version"] == version, "version_changed_during_audit")
        result.update(
            published_version=checked["latest_version"],
            update_available=checked["update_available"],
            maintenance_supported="automatic_maintenance" in checked,
            maintenance=checked.get("automatic_maintenance"),
        )
    result["consistent"] = (
        route["same_executable"]
        and version == route["runtime"]
        and result["path_copies"] == 1
        and (inventory is None or (inventory["version"] == version and inventory["mismatches"] == 0))
    )
    return result


def stable_upgrade(current, release):
    pattern = r"(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)"
    if not all(isinstance(v, str) and re.fullmatch(pattern, v) for v in (current, release)):
        return False
    before, after = (tuple(map(int, v.split("."))) for v in (current, release))
    return after[0] == before[0] and after > before


def maintain(report):
    """Compatibility path for older builds which only display notices."""
    if (
        report["policy"] != "auto"
        or not report["policy_persisted"]
        or report["background_disabled_by_env"]
    ):
        return {**report, "outcome": "disabled"}
    if not report["consistent"] or not report["receipt"] or report["binary_override_set"]:
        return {**report, "outcome": "local_conflict"}
    if not report["update_available"]:
        return {**report, "outcome": "current"}
    current, release = report["runtime"], report["published_version"]
    if not stable_upgrade(current, release):
        return {**report, "outcome": "requires_confirmation"}
    launcher, cli = shutil.which("dccmcp"), shutil.which("dcc-cua")
    require(launcher and cli, "global_commands_missing")
    prefix = [launcher, "--no-update-maintenance", "components"]
    status = json.loads(run([*prefix, "check-update", "dcc-cua", "--output", "json"]))
    require(
        status["component"] == "dcc-cua"
        and status["version"] == current
        and status["latest_version"] == release
        and status["update_available"] is True
        and Path(cli).samefile(status["path"]),
        "release_or_route_changed",
    )
    # Hold no task, pin the exact version and re-read consent after discovery.
    latest = json.loads(run([cli, "update", "policy", "show"]))
    require(
        latest["policy"] == "auto"
        and latest["persisted"] is True
        and sha256_file(Path(cli)) == report["sha256"],
        "policy_or_executable_changed",
    )
    subprocess.run(
        [*prefix, "ensure", "dcc-cua", "--version", release, "--yes", "--output", "json"],
        timeout=300,
        check=True,
        capture_output=True,
    )
    refreshed = audit(False)
    require(
        refreshed["consistent"] and refreshed["runtime"] == release and refreshed["receipt"],
        "installed_release_not_verified",
    )
    return {
        **refreshed,
        "published_version": release,
        "update_available": False,
        "outcome": "installed",
        "reconnect_required": True,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--online", action="store_true", help="Also run the installed CLI's official release check"
    )
    parser.add_argument(
        "--maintain",
        action="store_true",
        help="Check and apply a same-major release through the official manager under auto policy",
    )
    args = parser.parse_args()
    result = audit(args.online)
    if args.maintain:
        if (
            not args.online
            and result["policy"] == "auto"
            and result["policy_persisted"]
            and not result["background_disabled_by_env"]
            and result["consistent"]
            and result["receipt"]
            and not result["binary_override_set"]
        ):
            result = audit(True)
        result = maintain(result)
    print(json.dumps(result, indent=2))
    if not result["consistent"]:
        return 2
    if result["update_available"]:
        return 3
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
