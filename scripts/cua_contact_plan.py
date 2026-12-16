"""Validate an indivisible multi-contact request before taking a desktop turn.

This is a Host-side contract only. No injection, dispatch, device lookup or
fallback to mouse clicks occurs here. One caller owns the entire sequence.
"""

from __future__ import annotations

import math
from dataclasses import dataclass
from typing import Literal


@dataclass(frozen=True)
class Contact:
    identifier: int
    phase: Literal["down", "move", "up"]
    u: float
    v: float

    def __post_init__(self):
        if type(self.identifier) is not int or not 1 <= self.identifier <= 10:
            raise ValueError("invalid contact id")
        if self.phase not in ("down", "move", "up"):
            raise ValueError("invalid contact phase")
        if not all(
            type(x) in (float, int) and 0 <= x <= 1 and math.isfinite(x)
            for x in (self.u, self.v)
        ):
            raise ValueError("contact outside the approved client region")


@dataclass(frozen=True)
class Frame:
    at_ms: int
    contacts: tuple[Contact, ...]

    def __post_init__(self):
        if type(self.at_ms) is not int or not 0 <= self.at_ms <= 5000:
            raise ValueError("invalid gesture time")
        if (
            not isinstance(self.contacts, tuple)
            or not 1 <= len(self.contacts) <= 10
            or not all(isinstance(c, Contact) for c in self.contacts)
            or len({c.identifier for c in self.contacts}) != len(self.contacts)
        ):
            raise ValueError("invalid or duplicate contacts")


@dataclass(frozen=True)
class Gesture:
    frames: tuple[Frame, ...]

    def __post_init__(self):
        if not isinstance(self.frames, tuple) or not 3 <= len(self.frames) <= 300:
            raise ValueError("one bounded gesture is required")
        active = {}
        ended = set()
        previous = -1
        for i, frame in enumerate(self.frames):
            if (
                not isinstance(frame, Frame)
                or frame.at_ms <= previous
                or (i == 0 and frame.at_ms != 0)
            ):
                raise ValueError("time must increase from zero")
            if not active.keys() <= {c.identifier for c in frame.contacts}:
                raise ValueError("a contact disappeared without release")
            for c in frame.contacts:
                old = active.get(c.identifier)
                if c.phase == "down":
                    if old or c.identifier in ended:
                        raise ValueError("duplicate or reused contact")
                    active[c.identifier] = c
                elif not old:
                    raise ValueError("contact has not started")
                elif c.phase == "up":
                    if old.phase != "move" or (c.u, c.v) != (old.u, old.v):
                        raise ValueError("release must match the last update")
                    del active[c.identifier]
                    ended.add(c.identifier)
                else:
                    active[c.identifier] = c
            if not active and i < len(self.frames) - 1:
                raise ValueError("submit a separate turn for each gesture")
            previous = frame.at_ms
        if active:
            raise ValueError("all contacts must be released")

    def client_frames(self, width, height):
        """Pure projection in fresh client space. Never a screen-space grant."""
        if not all(type(n) is int and 2 <= n <= 65536 for n in (width, height)):
            raise ValueError("invalid current client bounds")
        result = []
        for frame in self.frames:
            seen = set()
            points = []
            for c in frame.contacts:
                pixel = round(c.u * (width - 1)), round(c.v * (height - 1))
                if pixel in seen:
                    raise ValueError(
                        "distinct contacts collapsed at current resolution"
                    )
                seen.add(pixel)
                points.append((c.identifier, c.phase, *pixel))
            result.append((frame.at_ms, tuple(points)))
        return tuple(result)
