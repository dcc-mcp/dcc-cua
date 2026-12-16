"""Optional DCC-MCP Core storage and inert CueMesh reference handoff.

An embedding application supplies its own authorized MemoryCoordinator. No
remote client or backend is created on import, and no second store is written.
"""

from __future__ import annotations

import time
from dataclasses import dataclass, field

from cua_agent_plan import digest, require
from cua_plan_host import confirmed_receipt
from cua_plan_memory import Memory

KIND = "dcc-cua.verified-choice.v1"
SOURCE = "dcc-cua.checked-plan.v2"


@dataclass(frozen=True, kw_only=True)
class CoreMemory(Memory):
    """Use one preconfigured provider. The caller controls tenancy and lifetime."""

    coordinator: object = field(repr=False, compare=False)
    owner: str = field(repr=False)

    def __post_init__(self):
        super().__post_init__()
        require(self.file is None, "choose one persistence backend")
        require(
            isinstance(self.owner, str)
            and self.owner == self.owner.strip()
            and self.owner.isprintable()
            and 0 < len(self.owner) <= 256,
            "owner scope required",
        )
        require(self.coordinator is not None, "a scoped coordinator is required")

    def key(self):
        return digest([KIND, self.owner, super().key()])

    def record_id(self, signature):
        # Invalidation must not remove another worker's different recipe.
        return digest([self.key(), SOURCE, signature])

    def lookup(self, runtime, signatures):
        from dcc_mcp_core.runtime.memory_provider import MemoryRecallRequest

        request = MemoryRecallRequest(
            query=KIND, scope=self.key(), kinds=(KIND,), limit=2
        )
        rows = self.coordinator.recall(request).result()
        if not rows:
            return None
        # Use only the most recent selection. An ambiguous provider order,
        # future timestamp or changed policy is a miss, never a fallback to
        # an older instruction.
        row = rows[0]
        if len(rows) > 1 and (
            not row.created_unix_secs
            or not rows[1].created_unix_secs
            or row.created_unix_secs <= rows[1].created_unix_secs
        ):
            return None
        now = time.time()
        if not (
            row.record_id == self.record_id(row.metadata.get("choice"))
            and row.scope == self.key()
            and row.source == SOURCE
            and row.kind == KIND
            and row.content == KIND
            and set(row.metadata) == {"choice"}
            and row.created_unix_secs is not None
            and row.expires_unix_secs is not None
            and 0 < row.created_unix_secs <= now < row.expires_unix_secs
            and row.expires_unix_secs <= row.created_unix_secs + self.ttl_seconds
        ):
            return None
        found = [
            key for key, value in signatures.items() if value == row.metadata["choice"]
        ]
        return found[0] if len(found) == 1 else None

    def prepare(self, plan, signature, reuse):
        # This provider stores no live selectors or executable instructions.
        # The native interpreter checks the supplied current catalog every time.
        return []

    def finish(self, runtime, signature, reuse, result):
        from dcc_mcp_core.runtime.memory_provider import (
            MemoryRecord,
            MemoryRememberRequest,
        )

        require(
            isinstance(signature, str)
            and len(signature) == 64
            and all(c in "0123456789abcdef" for c in signature),
            "invalid choice digest",
        )
        if not confirmed_receipt(result):
            if reuse and result.get("reason") in {
                "anchor_missing",
                "precondition_missing",
                "document_changed",
                "control_missing",
                "unavailable_control",
                "ambiguous_control",
                "control_not_actionable",
            }:
                return (
                    "invalidated"
                    if self._forget((self.record_id(signature),))
                    else "not_saved"
                )
            return "not_saved"
        if reuse:
            return "hit"
        now = time.time()
        row = MemoryRecord(
            record_id=self.record_id(signature),
            scope=self.key(),
            kind=KIND,
            content=KIND,
            source=SOURCE,
            metadata={"choice": signature},
            created_unix_secs=now,
            expires_unix_secs=now + self.ttl_seconds,
        )
        receipt = self.coordinator.remember(
            MemoryRememberRequest(records=(row,))
        ).result()
        return (
            "recorded"
            if receipt.accepted == 1 and receipt.rejected == 0
            else "not_saved"
        )

    def _forget(self, ids):
        from dcc_mcp_core.runtime.memory_provider import MemoryForgetRequest

        request = MemoryForgetRequest(record_ids=ids, scope=self.key())
        return self.coordinator.forget(request).result().deleted > 0

    def forget(self, runtime):
        # A dedicated digest namespace keeps explicit forget scoped to the
        # current owner, application profile, workspace, locale and intent.
        return self._forget(())


def cuemesh_reference(value):
    """Validate a CueMesh reference. Never infer an owner or an action from it."""
    keys = {"clientId", "contextId", "recordId", "kind"}
    require(
        isinstance(value, dict) and set(value) == keys,
        "expected an exact CueMesh reference",
    )
    require(value["kind"] in ("memory", "plan", "receipt"), "unsupported context kind")
    for key in keys - {"kind"}:
        v = value[key]
        require(
            isinstance(v, str)
            and 1 <= len(v.encode("utf8")) <= 200
            and v == v.strip()
            and v not in (".", "..")
            and "/" not in v
            and "\\" not in v
            and v.isprintable(),
            "invalid CueMesh reference component",
        )
    return {k: value[k] for k in sorted(keys)}
