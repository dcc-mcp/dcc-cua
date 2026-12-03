"""SASH (Sliding-And-Sawtooth Hybrid) two-timescale observation context for DCC-CUA.

Inspired by Lumine2 Server's SASH context manager, adapted to DCC-CUA's fail-closed
verification contract:

- **Episodic history (Sliding window)**: retains up to ``max_episodic`` (default 15)
  verified milestone summaries with optional anchor screenshot references.
- **Recent history (Sawtooth window)**: retains up to ``max_recent`` (default 8)
  fine-grained observation-action records for the active sub-task.
- **Sawtooth reset**: committing a verified milestone promotes a compact summary into
  episodic history and flushes prior recent observations from active model context
  (without deleting archived files on disk).
- **Fail-closed preservation**: blocked or failed steps never flush recent observations,
  keeping forensic evidence available for recovery and diagnosis.
"""

from copy import deepcopy
from dataclasses import asdict, dataclass, field
import json
from typing import Any, Dict, List, Optional


def _non_empty_str(value: Any, name: str) -> str:
    if not isinstance(value, str) or not value.strip():
        raise ValueError(f"{name} must be a non-empty string")
    return value


def _non_negative_int(value: Any, name: str) -> int:
    if type(value) is not int or value < 0:
        raise ValueError(f"{name} must be a non-negative integer")
    return value


def _positive_int(value: Any, name: str, *, upper: int) -> int:
    if type(value) is not int or not 1 <= value <= upper:
        raise ValueError(f"{name} must be an integer between 1 and {upper}")
    return value


@dataclass(frozen=True)
class RecentObservation:
    """One fine-grained observation-action step in the active sub-task window."""

    step: int
    action: str
    observation_id: str
    image_path: Optional[str] = None
    image_bytes: int = 0
    delivery_status: str = "succeeded"
    verified: bool = False
    metadata: Dict[str, Any] = field(default_factory=dict)

    def __post_init__(self) -> None:
        _non_negative_int(self.step, "step")
        _non_empty_str(self.action, "action")
        _non_empty_str(self.observation_id, "observation_id")
        if self.image_path is not None:
            _non_empty_str(self.image_path, "image_path")
        _non_negative_int(self.image_bytes, "image_bytes")
        _non_empty_str(self.delivery_status, "delivery_status")
        if not isinstance(self.verified, bool):
            raise ValueError("verified must be a bool")
        if not isinstance(self.metadata, dict):
            raise ValueError("metadata must be a dict")


@dataclass(frozen=True)
class EpisodicMilestone:
    """One verified long-horizon milestone retained in the sliding episodic window."""

    milestone_id: str
    batch_id: str
    observation_id: str
    summary: str
    verified_facts: Dict[str, Any] = field(default_factory=dict)
    anchor_image_path: Optional[str] = None
    anchor_image_bytes: int = 0
    compacted_recent_count: int = 0
    compacted_recent_bytes: int = 0

    def __post_init__(self) -> None:
        _non_empty_str(self.milestone_id, "milestone_id")
        _non_empty_str(self.batch_id, "batch_id")
        _non_empty_str(self.observation_id, "observation_id")
        _non_empty_str(self.summary, "summary")
        if not isinstance(self.verified_facts, dict):
            raise ValueError("verified_facts must be a dict")
        if self.anchor_image_path is not None:
            _non_empty_str(self.anchor_image_path, "anchor_image_path")
        _non_negative_int(self.anchor_image_bytes, "anchor_image_bytes")
        _non_negative_int(self.compacted_recent_count, "compacted_recent_count")
        _non_negative_int(self.compacted_recent_bytes, "compacted_recent_bytes")


class SashObservationContext:
    """Manage two-timescale episodic + recent observations with sawtooth compaction."""

    SCHEMA_VERSION = 1

    def __init__(self, *, max_episodic: int = 15, max_recent: int = 8) -> None:
        self.max_episodic = _positive_int(max_episodic, "max_episodic", upper=64)
        self.max_recent = _positive_int(max_recent, "max_recent", upper=120)
        self._episodic: List[EpisodicMilestone] = []
        self._recent: List[RecentObservation] = []
        self._blocked_reason: Optional[str] = None

        # Telemetry counters for A/B efficiency comparison against unbounded history.
        self._total_observations_recorded: int = 0
        self._total_image_bytes_ingested: int = 0
        self._sawtooth_resets: int = 0
        self._compacted_recent_frames: int = 0
        self._compacted_recent_bytes: int = 0
        self._slid_recent_frames: int = 0
        self._slid_recent_bytes: int = 0
        self._evicted_episodic_count: int = 0
        self._evicted_episodic_bytes: int = 0
        self._peak_active_frames: int = 0
        self._peak_active_image_bytes: int = 0

    @property
    def episodic_milestones(self) -> tuple[EpisodicMilestone, ...]:
        return tuple(self._episodic)

    @property
    def recent_observations(self) -> tuple[RecentObservation, ...]:
        return tuple(self._recent)

    @property
    def blocked_reason(self) -> Optional[str]:
        return self._blocked_reason

    def _active_frame_count(self) -> int:
        episodic_frames = sum(1 for item in self._episodic if item.anchor_image_path is not None)
        recent_frames = sum(1 for item in self._recent if item.image_path is not None)
        return episodic_frames + recent_frames

    def _active_image_bytes(self) -> int:
        episodic_bytes = sum(item.anchor_image_bytes for item in self._episodic)
        recent_bytes = sum(item.image_bytes for item in self._recent)
        return episodic_bytes + recent_bytes

    def _update_peaks(self) -> None:
        active_frames = self._active_frame_count()
        active_bytes = self._active_image_bytes()
        if active_frames > self._peak_active_frames:
            self._peak_active_frames = active_frames
        if active_bytes > self._peak_active_image_bytes:
            self._peak_active_image_bytes = active_bytes

    def record_recent(self, observation: RecentObservation) -> Dict[str, Any]:
        """Append a fine-grained observation to the recent window, sliding if full."""
        if not isinstance(observation, RecentObservation):
            raise ValueError("expected a RecentObservation instance")
        self._blocked_reason = None
        self._recent.append(observation)
        self._total_observations_recorded += 1
        self._total_image_bytes_ingested += observation.image_bytes

        while len(self._recent) > self.max_recent:
            evicted = self._recent.pop(0)
            self._slid_recent_frames += 1 if evicted.image_path is not None else 0
            self._slid_recent_bytes += evicted.image_bytes

        self._update_peaks()
        return self.metrics()

    def commit_milestone(
        self,
        milestone_id: str,
        *,
        batch_id: str,
        observation_id: str,
        summary: str,
        verified_facts: Optional[Dict[str, Any]] = None,
        anchor_image_path: Optional[str] = None,
        anchor_image_bytes: int = 0,
    ) -> EpisodicMilestone:
        """Promote a verified milestone into episodic history and sawtooth-flush recent frames."""
        if self._blocked_reason is not None:
            raise RuntimeError(
                f"cannot commit milestone while context is blocked: {self._blocked_reason}"
            )
        compacted_frames = sum(1 for item in self._recent if item.image_path is not None)
        compacted_bytes = sum(item.image_bytes for item in self._recent)

        milestone = EpisodicMilestone(
            milestone_id=milestone_id,
            batch_id=batch_id,
            observation_id=observation_id,
            summary=summary,
            verified_facts=deepcopy(verified_facts) if verified_facts is not None else {},
            anchor_image_path=anchor_image_path,
            anchor_image_bytes=anchor_image_bytes,
            compacted_recent_count=len(self._recent),
            compacted_recent_bytes=compacted_bytes,
        )

        # Sawtooth reset: clear accumulated recent observations after verified promotion.
        self._recent.clear()
        self._sawtooth_resets += 1
        self._compacted_recent_frames += compacted_frames
        self._compacted_recent_bytes += compacted_bytes

        self._episodic.append(milestone)
        while len(self._episodic) > self.max_episodic:
            evicted = self._episodic.pop(0)
            self._evicted_episodic_count += 1
            self._evicted_episodic_bytes += evicted.anchor_image_bytes

        self._update_peaks()
        return milestone

    def mark_blocked(self, reason: str) -> None:
        """Fail-closed: preserve all recent observations when a step fails or blocks."""
        self._blocked_reason = _non_empty_str(reason, "reason")

    def clear_blocked(self) -> None:
        """Clear a resolved block after external reconciliation."""
        self._blocked_reason = None

    def metrics(self) -> Dict[str, Any]:
        """Return bounded context telemetry and byte/frame savings vs unbounded history."""
        active_frames = self._active_frame_count()
        active_bytes = self._active_image_bytes()
        unbounded_frames = self._total_observations_recorded
        unbounded_bytes = self._total_image_bytes_ingested
        saved_frames = max(0, unbounded_frames - active_frames)
        saved_bytes = max(0, unbounded_bytes - active_bytes)
        reduction_ratio = round(saved_bytes / unbounded_bytes, 4) if unbounded_bytes > 0 else 0.0
        return {
            "max_episodic": self.max_episodic,
            "max_recent": self.max_recent,
            "episodic_count": len(self._episodic),
            "recent_count": len(self._recent),
            "active_frame_count": active_frames,
            "active_image_bytes": active_bytes,
            "total_observations_recorded": unbounded_frames,
            "total_image_bytes_ingested": unbounded_bytes,
            "saved_frame_count": saved_frames,
            "saved_image_bytes": saved_bytes,
            "image_byte_reduction_ratio": reduction_ratio,
            "sawtooth_resets": self._sawtooth_resets,
            "compacted_recent_frames": self._compacted_recent_frames,
            "compacted_recent_bytes": self._compacted_recent_bytes,
            "slid_recent_frames": self._slid_recent_frames,
            "slid_recent_bytes": self._slid_recent_bytes,
            "evicted_episodic_count": self._evicted_episodic_count,
            "evicted_episodic_bytes": self._evicted_episodic_bytes,
            "peak_active_frames": self._peak_active_frames,
            "peak_active_image_bytes": self._peak_active_image_bytes,
            "blocked_reason": self._blocked_reason,
        }

    def render_context(self) -> Dict[str, Any]:
        """Build the bounded context payload to pass into the next planning/VLM turn."""
        active_image_paths: List[str] = []
        for item in self._episodic:
            if item.anchor_image_path is not None:
                active_image_paths.append(item.anchor_image_path)
        for item in self._recent:
            if item.image_path is not None:
                active_image_paths.append(item.image_path)
        return {
            "schema_version": self.SCHEMA_VERSION,
            "episodic_milestones": [asdict(item) for item in self._episodic],
            "recent_observations": [asdict(item) for item in self._recent],
            "active_image_paths": active_image_paths,
            "blocked_reason": self._blocked_reason,
            "metrics": self.metrics(),
        }

    def to_dict(self) -> Dict[str, Any]:
        """Serialize full state including telemetry counters for checkpoint persistence."""
        return {
            "schema_version": self.SCHEMA_VERSION,
            "max_episodic": self.max_episodic,
            "max_recent": self.max_recent,
            "episodic": [asdict(item) for item in self._episodic],
            "recent": [asdict(item) for item in self._recent],
            "blocked_reason": self._blocked_reason,
            "counters": {
                "total_observations_recorded": self._total_observations_recorded,
                "total_image_bytes_ingested": self._total_image_bytes_ingested,
                "sawtooth_resets": self._sawtooth_resets,
                "compacted_recent_frames": self._compacted_recent_frames,
                "compacted_recent_bytes": self._compacted_recent_bytes,
                "slid_recent_frames": self._slid_recent_frames,
                "slid_recent_bytes": self._slid_recent_bytes,
                "evicted_episodic_count": self._evicted_episodic_count,
                "evicted_episodic_bytes": self._evicted_episodic_bytes,
                "peak_active_frames": self._peak_active_frames,
                "peak_active_image_bytes": self._peak_active_image_bytes,
            },
        }

    def to_json(self) -> str:
        return json.dumps(self.to_dict(), sort_keys=True, indent=2, allow_nan=False) + "\n"

    @classmethod
    def from_dict(cls, data: Dict[str, Any]) -> "SashObservationContext":
        if not isinstance(data, dict) or data.get("schema_version") != cls.SCHEMA_VERSION:
            raise ValueError("unsupported or invalid SASH context snapshot")
        ctx = cls(max_episodic=data["max_episodic"], max_recent=data["max_recent"])
        ctx._episodic = [EpisodicMilestone(**item) for item in data["episodic"]]
        ctx._recent = [RecentObservation(**item) for item in data["recent"]]
        ctx._blocked_reason = data.get("blocked_reason")
        counters = data.get("counters", {})
        ctx._total_observations_recorded = _non_negative_int(
            counters.get("total_observations_recorded", 0), "total_observations_recorded"
        )
        ctx._total_image_bytes_ingested = _non_negative_int(
            counters.get("total_image_bytes_ingested", 0), "total_image_bytes_ingested"
        )
        ctx._sawtooth_resets = _non_negative_int(
            counters.get("sawtooth_resets", 0), "sawtooth_resets"
        )
        ctx._compacted_recent_frames = _non_negative_int(
            counters.get("compacted_recent_frames", 0), "compacted_recent_frames"
        )
        ctx._compacted_recent_bytes = _non_negative_int(
            counters.get("compacted_recent_bytes", 0), "compacted_recent_bytes"
        )
        ctx._slid_recent_frames = _non_negative_int(
            counters.get("slid_recent_frames", 0), "slid_recent_frames"
        )
        ctx._slid_recent_bytes = _non_negative_int(
            counters.get("slid_recent_bytes", 0), "slid_recent_bytes"
        )
        ctx._evicted_episodic_count = _non_negative_int(
            counters.get("evicted_episodic_count", 0), "evicted_episodic_count"
        )
        ctx._evicted_episodic_bytes = _non_negative_int(
            counters.get("evicted_episodic_bytes", 0), "evicted_episodic_bytes"
        )
        ctx._peak_active_frames = _non_negative_int(
            counters.get("peak_active_frames", 0), "peak_active_frames"
        )
        ctx._peak_active_image_bytes = _non_negative_int(
            counters.get("peak_active_image_bytes", 0), "peak_active_image_bytes"
        )
        return ctx

    @classmethod
    def from_json(cls, payload: str) -> "SashObservationContext":
        return cls.from_dict(json.loads(payload))
