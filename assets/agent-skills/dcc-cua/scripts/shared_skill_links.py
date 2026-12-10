"""Inspect or link Agent Skills to one user-level installation; never download code."""

from __future__ import annotations

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import uuid

AGENTS = {
    "codex": ".codex",
    "claude-code": ".claude",
    "codebuddy": ".codebuddy",
    "workbuddy": ".workbuddy",
    "gemini-cli": ".gemini",
    "cursor": ".cursor",
    "github-copilot": ".copilot",
    "windsurf": ".codeium/windsurf",
    "opencode": ".config/opencode",
    "cline": ".agents",
    "roo": ".roo",
    "kiro-cli": ".kiro",
    "amp": ".config/agents",
    "openhands": ".openhands",
    "continue": ".continue",
    "replit": ".config/agents",
    "openclaw": ".openclaw",
}
SKILLS = {"dcc-cua", "dcc-mcp", "dcc-mcp-creator", "dcc-mcp-skills-creator", "dcc-model-quality", "dcc-tree-workflow", "stagecut"}
CONFIG_ENV = {"codex": "CODEX_HOME", "claude-code": "CLAUDE_CONFIG_DIR"}


def agent_root(home: Path, agent: str) -> Path:
    configured = os.environ.get(CONFIG_ENV.get(agent, ""), "").strip()
    if configured:
        return Path(configured).expanduser().absolute()
    if agent in {"amp", "opencode", "replit"}:
        config = Path(os.environ.get("XDG_CONFIG_HOME") or home / ".config").expanduser().absolute()
        return config / ("opencode" if agent == "opencode" else "agents")
    if agent == "openclaw":
        for directory in (".openclaw", ".clawdbot", ".moltbot"):
            if (home / directory).is_dir():
                return home / directory
    return home / AGENTS[agent]


def detected_agents(home: Path) -> list[str]:
    detection = {"cline": home / ".cline", "amp": agent_root(home, "amp").parent / "amp",
                 "replit": home / ".replit"}
    return [agent for agent in AGENTS if detection.get(agent, agent_root(home, agent)).is_dir()]


def skill_version(directory: Path) -> str | None:
    text = (directory / "SKILL.md").read_text(encoding="utf-8")
    header = text.split("---", 2)[1] if text.startswith("---") else ""
    version = re.search(r'^\s+version:\s*["\']?([^"\'\s]+)', header, re.MULTILINE)
    return version.group(1) if version else None


def exists(path: Path) -> bool:
    return os.path.lexists(path)


def identity(path: Path) -> dict:
    document = path / "SKILL.md"
    if not document.is_file():
        return {"path": str(path), "state": "missing"}
    digest = hashlib.sha256()
    for file in sorted(path.rglob("*")):
        if file.is_file() and "__pycache__" not in file.parts and file.suffix not in {".pyc", ".pyo"}:
            data = file.read_bytes()
            digest.update(file.relative_to(path).as_posix().encode() + b"\0")
            digest.update(str(len(data)).encode() + b"\0" + data)
    return {"path": str(path), "resolved_path": str(path.resolve()), "state": "present",
            "version": skill_version(path), "sha256": digest.hexdigest()}


def inspect(home: Path, agents: list[str], skills: list[str]) -> dict:
    root = home / ".agents" / "skills"
    entries = []
    for skill in skills:
        canonical = root / skill
        source = identity(canonical)
        for agent in agents:
            alias = agent_root(home, agent) / "skills" / skill
            current = identity(alias)
            linked = exists(alias) and alias.resolve() == canonical.resolve()
            entries.append({"agent": agent, "skill": skill, "canonical": source,
                            "installed": current, "shared": linked,
                            "drift": current.get("sha256") != source.get("sha256")})
    affected = [{"agent": entry["agent"], "skill": entry["skill"],
                 "state": "shared" if entry["shared"] else
                          "private" if entry["installed"]["state"] == "present" else "missing"}
                for entry in entries if entry["shared"] or entry["installed"]["state"] == "present"]
    return {"canonical_root": str(root), "entries": entries, "affected": affected}


def preflight_affected(home: Path, agents: list[str], skills: list[str],
                       *, writes_canonical: bool) -> list[dict]:
    """Report clients affected by a scoped Skill write using paths only.

    File contents are deliberately not read: a private copy in an unselected
    client must not be decoded or hashed, so an unreadable file there cannot
    block a scoped write. The report includes the canonical paths an install
    creates (Cline reads ~/.agents/skills directly) and the selected agents'
    target paths, even when they do not exist yet.

    ``will_write`` is derived from the real target path, not the client name:
    several clients may resolve to one directory (Amp and Replit both use
    ~/.config/agents), so writing one of them replaces the shared directory for
    every client at that path. Any client whose resolved target is one of the
    paths this operation creates or replaces is reported as ``will_write``.
    """
    canonical_root = home / ".agents" / "skills"
    affected = []
    for skill in skills:
        canonical = canonical_root / skill
        # The exact paths this write creates or replaces: the canonical root for
        # installs, plus every selected agent's resolved target directory.
        written_paths = set()
        if writes_canonical:
            written_paths.add(canonical.resolve())
        written_paths.update((agent_root(home, agent) / "skills" / skill).resolve()
                             for agent in agents)
        for agent in sorted(AGENTS):
            path = agent_root(home, agent) / "skills" / skill
            is_canonical = path.resolve() == canonical.resolve()
            present = exists(path)
            is_written = path.resolve() in written_paths
            if not (is_canonical or present or is_written):
                continue
            state = "shared" if is_canonical else "private" if present else "missing"
            affected.append({"agent": agent, "skill": skill, "state": state,
                             "path": str(path), "will_write": is_written})
    return affected


def validate_migration_scope(home: Path, agents: list[str], skills: list[str]) -> None:
    """Reject a migration that would replace a private copy shared with an
    unselected client.

    Several clients can resolve to one install directory (Amp and Replit both
    use ~/.config/agents). If that directory holds a private copy, migrating
    just one of them replaces the copy seen by every client at that path. A
    canonical link or a missing path is not a private copy awaiting replacement,
    so only real shared private directories are guarded.
    """
    selected = set(agents)
    canonical = (home / ".agents" / "skills").resolve()
    for skill in skills:
        by_path: dict[Path, list[str]] = {}
        for agent in sorted(AGENTS):
            path = (agent_root(home, agent) / "skills" / skill).resolve()
            by_path.setdefault(path, []).append(agent)
        for path, clients in by_path.items():
            if len(clients) < 2 or path == canonical or not exists(path):
                continue
            unselected = [client for client in clients if client not in selected]
            if unselected and selected.intersection(clients):
                raise ValueError(
                    f"migration of {skill} at {path} is shared by {', '.join(clients)}; "
                    f"unselected clients {', '.join(unselected)} also use this directory. "
                    f"Include all clients with --agent before migrating."
                )


def directory_link(destination: Path, source: Path) -> None:
    try:
        destination.symlink_to(source, target_is_directory=True)
    except OSError:
        if os.name != "nt":
            raise
        environment = dict(os.environ, DCC_SKILL_LINK=str(destination), DCC_SKILL_SOURCE=str(source))
        # Constant PowerShell code; paths are data, never interpolated shell text.
        subprocess.run([
            "powershell.exe", "-NoProfile", "-NonInteractive", "-Command",
            "$ErrorActionPreference='Stop'; New-Item -ItemType Junction -Path $env:DCC_SKILL_LINK -Target $env:DCC_SKILL_SOURCE | Out-Null",
        ], env=environment, check=True, capture_output=True,
            creationflags=subprocess.CREATE_NO_WINDOW)


def link_one(home: Path, agent: str, skill: str, *, migrate: bool = False,
             allow_external_agent_root: bool = False) -> dict:
    if agent not in AGENTS or skill not in SKILLS:
        raise ValueError("unknown agent or Skill")
    canonical = home / ".agents" / "skills" / skill
    alias = agent_root(home, agent) / "skills" / skill
    for parent in (canonical.parent, home / ".agents" / "backups"):
        if not parent.resolve().is_relative_to(home.resolve()):
            raise ValueError("managed Skill directory escapes the selected home")
    if not allow_external_agent_root and not alias.parent.resolve().is_relative_to(home.resolve()):
        raise ValueError("configured agent directory is outside home; inspect it and explicitly allow --allow-external-agent-root")
    if not (canonical / "SKILL.md").is_file() or canonical.is_symlink() or getattr(canonical, "is_junction", lambda: False)():
        raise ValueError(f"install a regular canonical Skill first: {canonical}")
    if exists(alias) and alias.resolve() == canonical.resolve():
        return {"agent": agent, "skill": skill, "state": "already_shared"}
    if alias.is_symlink() and not Path(os.readlink(alias)).is_absolute():
        raise ValueError("private relative link preserved; resolve it before migration")
    if exists(alias) and not migrate:
        raise ValueError(f"existing private copy preserved: {alias}; inspect it, then use --migrate to retain a backup and link")
    alias.parent.mkdir(parents=True, exist_ok=True)
    nonce = uuid.uuid4().hex
    staged = alias.with_name(f".{skill}-{nonce}.link")
    backup = home / ".agents" / "backups" / "dcc-mcp" / agent / f"{skill}-{nonce}"
    if not backup.parent.resolve().is_relative_to(home.resolve()):
        raise ValueError("backup directory escapes the selected home")
    moved = False
    try:
        directory_link(staged, canonical)
        if staged.resolve() != canonical.resolve():
            raise ValueError("staged link does not resolve to the canonical Skill")
        if exists(alias):
            backup.parent.mkdir(parents=True, exist_ok=True)
            alias.rename(backup)
            moved = True
        staged.rename(alias)
    except BaseException:
        if moved and not exists(alias):
            backup.rename(alias)
        raise
    finally:
        if staged.is_symlink():
            staged.unlink()
        elif getattr(staged, "is_junction", lambda: False)():
            staged.rmdir()
    return {"agent": agent, "skill": skill, "state": "linked", "backup": str(backup) if moved else None}


def install_shared(home: Path, source: Path, agents: list[str], skills: list[str], *,
                   migrate: bool = False, allow_external_agent_root: bool = False) -> list[dict]:
    """Install one validated local package into the canonical root, even for one agent."""
    if not agents or not skills:
        raise ValueError("explicit agent and Skill selection is required for a write")
    if not set(skills).issubset(SKILLS) or not set(agents).issubset(AGENTS):
        raise ValueError("unknown agent or Skill")
    source = source.resolve()
    versions = {skill_version(source / skill) for skill in skills}
    if len(versions) != 1 or None in versions:
        raise ValueError("selected Skills must come from one versioned package")
    for agent in agents:
        parent = agent_root(home, agent) / "skills"
        if not allow_external_agent_root and not parent.resolve().is_relative_to(home.resolve()):
            raise ValueError("configured agent directory is outside home; explicitly allow --allow-external-agent-root")
        for skill in skills:
            alias = parent / skill
            canonical = home / ".agents/skills" / skill
            if exists(alias) and alias.resolve() != canonical.resolve():
                if not migrate:
                    raise ValueError("existing private copy preserved; use --migrate to back it up")
                if alias.is_symlink() and not Path(os.readlink(alias)).is_absolute():
                    raise ValueError("private relative link preserved; resolve it before migration")
    installed = []
    for skill in skills:
        origin = source / skill
        canonical = home / ".agents/skills" / skill
        if not canonical.parent.resolve().is_relative_to(home.resolve()):
            raise ValueError("canonical Skill directory escapes the selected home")
        for item in [origin, *origin.rglob("*")]:
            if item.is_symlink() or getattr(item, "is_junction", lambda: False)():
                raise ValueError("release package must contain regular files and directories")
        if canonical.is_symlink() or getattr(canonical, "is_junction", lambda: False)():
            raise ValueError("canonical Skill must be a regular directory")
        if canonical.is_dir() and identity(canonical)["sha256"] == identity(origin)["sha256"]:
            continue
        canonical.parent.mkdir(parents=True, exist_ok=True)
        nonce = uuid.uuid4().hex
        staged = canonical.with_name(f".{skill}-{nonce}.stage")
        backup = home / ".agents/backups/dcc-mcp/canonical" / f"{skill}-{nonce}"
        if not backup.parent.resolve().is_relative_to(home.resolve()):
            raise ValueError("canonical backup directory escapes home")
        moved = False
        try:
            shutil.copytree(origin, staged, ignore=shutil.ignore_patterns("__pycache__", "*.pyc", "*.pyo"))
            if identity(staged)["sha256"] != identity(origin)["sha256"]:
                raise ValueError("staged Skill differs from its package")
            if exists(canonical):
                backup.parent.mkdir(parents=True, exist_ok=True)
                canonical.rename(backup)
                moved = True
            staged.rename(canonical)
        except BaseException:
            if moved and not exists(canonical):
                backup.rename(canonical)
            raise
        finally:
            if (staged.is_dir() and not staged.is_symlink()
                    and not getattr(staged, "is_junction", lambda: False)()
                    and staged.parent.resolve() == canonical.parent.resolve()):
                shutil.rmtree(staged)
        installed.append({"skill": skill, "version": skill_version(canonical),
                          "backup": str(backup) if moved else None})
    return installed + [link_one(home, agent, skill, migrate=migrate,
                                allow_external_agent_root=allow_external_agent_root)
                        for agent in agents for skill in skills]


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("command", choices=["status", "link", "install"], nargs="?", default="status")
    parser.add_argument("--home", type=Path, default=Path.home())
    parser.add_argument("--agent", choices=sorted(AGENTS), action="append")
    parser.add_argument("--skill", choices=sorted(SKILLS), action="append")
    parser.add_argument("--migrate", action="store_true", help="Preserve private copies in .agents/backups before replacing them with links")
    parser.add_argument("--source", type=Path, default=Path(__file__).resolve().parents[2], help="Local versioned release package's skills directory")
    parser.add_argument("--allow-external-agent-root", action="store_true", help="Allow the explicitly configured agent root outside --home")
    args = parser.parse_args()
    home = args.home.expanduser().absolute()
    # Auto-detection is read-only inventory input; writes need an explicit client selection.
    agents = sorted(set(args.agent or (detected_agents(home) if args.command == "status" else [])))
    source_roots = [args.source] if args.command == "install" else [home / ".agents/skills"]
    if args.command == "status":
        source_roots += [agent_root(home, agent) / "skills" for agent in agents]
    skills = sorted(set(args.skill or [name for name in SKILLS if any((root / name / "SKILL.md").is_file() for root in source_roots)]))
    if args.command != "status" and (not args.agent or not args.skill):
        parser.error("explicit --agent and --skill selection is required for a write")
    if args.command == "status":
        print(json.dumps(inspect(home, agents, skills), ensure_ascii=False, indent=2))
        return 0
    # Inventory every client at its real install path before writing the shared
    # canonical root. Detection markers miss clients that read the canonical root
    # directly (for example Cline uses ~/.agents/skills), so include canonical
    # readers even before the first write. This preflight uses paths only so an
    # unreadable private copy in an unselected client cannot block the install.
    affected = preflight_affected(home, agents, skills,
                                  writes_canonical=args.command == "install")
    # This is a write-time informational log of the resolved scope, not a
    # cancellable preview or a consent gate. The read-only `status` command does
    # not enumerate path-sharing clients or canonical readers, so it cannot
    # serve as a write-scope preview either; consent happens before this call.
    print(json.dumps({"affected": affected, "requested_agents": agents,
                      "requested_skills": skills}, ensure_ascii=False), file=sys.stderr)
    # A migration replaces any private copy at the selected paths. Reject a
    # partial selection when that path is shared with an unselected client,
    # before any directory is touched, and ask the caller to complete the scope.
    if args.migrate:
        validate_migration_scope(home, agents, skills)
    changes = (install_shared(home, args.source, agents, skills, migrate=args.migrate,
                              allow_external_agent_root=args.allow_external_agent_root)
               if args.command == "install" else
               [link_one(home, agent, skill, migrate=args.migrate,
                         allow_external_agent_root=args.allow_external_agent_root)
                for agent in agents for skill in skills])
    print(json.dumps({"changes": changes, "restart_agents": True,
                      "inspection": inspect(home, agents, skills)}, ensure_ascii=False, indent=2))
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        print(str(error), file=sys.stderr)
        raise SystemExit(1)
