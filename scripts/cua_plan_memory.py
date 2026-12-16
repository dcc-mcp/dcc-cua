"""Optional per-user preferences for verified, repeatable, low-risk recipes.

This module never stores actions. A miss does not authorize a new model or
provider. The caller still supplies the allowed catalog and fresh binding.
"""

from __future__ import annotations

import platform
import shutil
import subprocess
from dataclasses import asdict, dataclass
from pathlib import Path

from cua_agent_plan import digest, parse, require, text_id


@dataclass(frozen=True)
class Memory:
    profile: str
    workspace: str
    intent: str
    application_version: str
    locale: str
    allowed: tuple[str, ...]
    ttl_seconds: int = 86400
    file: Path | None = None

    def __post_init__(self):
        require(
            all(
                text_id(v)
                for v in (
                    self.profile,
                    self.workspace,
                    self.intent,
                    self.application_version,
                    self.locale,
                )
            ),
            "use non-sensitive, stable profile aliases",
        )
        require(
            isinstance(self.allowed, tuple)
            and 1 <= len(self.allowed) <= 32
            and all(text_id(v) for v in self.allowed)
            and len(set(self.allowed)) == len(self.allowed),
            "explicitly allow trusted recipes for this scope",
        )
        require(
            type(self.ttl_seconds) is int and 1 <= self.ttl_seconds <= 30 * 86400,
            "lifetime outside 1 second to 30 days",
        )
        if self.file is not None:
            require(
                self.file.is_absolute()
                and self.file.name == "verified-plans.json"
                and ".." not in self.file.parts,
                "invalid dedicated store path",
            )

    def key(self):
        # Runtime state, user text and native handles must never form a
        # reusable authorization key. Scope to the current OS profile and host.
        return digest(
            [
                "checked-plan.v2",
                platform.system(),
                platform.machine(),
                self.profile,
                self.workspace,
                self.intent,
                self.locale,
            ]
        )

    def signatures(self, policy, catalog, brief, runtime, binding):
        # A recipe edit, app update or different goal defeats reuse. Even a
        # matching digest is advisory until the native executor checks the UI.
        stable = {
            k: v
            for k, v in binding["target"].items()
            if k not in ("window_handle", "process_id")
        }
        context = digest(
            [
                self.key(),
                self.application_version,
                self.allowed,
                self.ttl_seconds,
                asdict(policy),
                catalog,
                brief,
                runtime.sha256.lower(),
                runtime.version,
                stable,
                binding["anchor"],
                binding["max_nodes"],
                binding["max_depth"],
            ]
        )
        return {
            recipe: digest([context, recipe])
            for recipe in self.allowed
            if recipe in catalog
        }

    def prepare(self, plan, signature, reuse):
        plan["memory"] = {
            "scope": self.key(),
            "choice": signature,
            "ttl_seconds": self.ttl_seconds,
            "mode": "reuse" if reuse else "record",
        }
        return self.flags()

    def finish(self, runtime, signature, reuse, result):
        return result.get("memory", "not_saved")

    def flags(self):
        return ["--memory-file", str(self.file)] if self.file else []

    def lookup(self, runtime, signatures):
        data = self._manage(runtime, "plan-query")
        require(
            data.get("scope") == self.key() and type(data.get("found")) is bool,
            "invalid memory scope",
        )
        if not data["found"]:
            return None
        choices = [
            name for name, key in signatures.items() if key == data.get("choice")
        ]
        return choices[0] if len(choices) == 1 else None

    def forget(self, runtime):
        return self._manage(runtime, "plan-forget")["forgotten"]

    def _manage(self, runtime, verb):
        require(verb in ("plan-query", "plan-forget"), "unsupported hint operation")
        runtime.verify()
        cli = shutil.which("dccmcp")
        require(cli, "dccmcp unavailable")
        result = subprocess.run(
            [
                cli,
                "--no-auto-gateway",
                "--no-update-maintenance",
                "cua",
                "--",
                "memory",
                verb,
                "--procedure-id",
                self.key(),
                *self.flags(),
            ],
            env=runtime.launch_environment(),
            capture_output=True,
            check=False,
            timeout=15,
        )
        require(result.returncode == 0, "plan memory unavailable")
        reply = parse(result.stdout)
        require(
            isinstance(reply, dict) and reply.get("authorization_granted") is False,
            "unexpected preference response",
        )
        return reply
