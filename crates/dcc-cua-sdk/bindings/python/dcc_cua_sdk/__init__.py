"""Zero-sidecar Python SDK for dcc-cua backed by the native C ABI (`dcc_cua_sdk.dll`)."""

from __future__ import annotations

import ctypes
import json
import os
import sys
from dataclasses import dataclass
from pathlib import Path
from typing import Any, Callable, Iterable, List, Optional, Sequence, Tuple

__all__ = [
    "DccCuaError",
    "WindowInfo",
    "CapturedFrame",
    "TrajectoryEvent",
    "ActionResult",
    "NativeSession",
    "load_library",
    "abi_version",
    "list_windows",
    "activate_window",
    "list_installed_apps",
    "launch_app",
    "wait_for_window",
    "runtime_capabilities",
]

FRAME_FORMAT_BGRA8 = 0
FRAME_FORMAT_JPEG = 1

PHASE_NAMES = {
    0: "approach",
    1: "press_down",
    2: "drag_move",
    3: "release_up",
    4: "hover",
    5: "scroll",
    6: "key_press",
}


class DccCuaError(RuntimeError):
    """Raised when a dcc-cua native SDK call returns a non-OK status."""

    def __init__(self, status: int, message: str, error_code: Optional[str] = None) -> None:
        super().__init__(message)
        self.status = status
        self.error_code = error_code


class _DccCuaAbiVersion(ctypes.Structure):
    _fields_ = [
        ("struct_size", ctypes.c_uint32),
        ("major", ctypes.c_uint16),
        ("minor", ctypes.c_uint16),
        ("patch", ctypes.c_uint16),
        ("reserved", ctypes.c_uint16),
    ]


class _DccCuaBuffer(ctypes.Structure):
    _fields_ = [
        ("data", ctypes.c_void_p),
        ("len", ctypes.c_size_t),
        ("capacity", ctypes.c_size_t),
    ]


class _DccCuaFrame(ctypes.Structure):
    _fields_ = [
        ("width", ctypes.c_uint32),
        ("height", ctypes.c_uint32),
        ("bounds_x", ctypes.c_int32),
        ("bounds_y", ctypes.c_int32),
        ("bounds_w", ctypes.c_int32),
        ("bounds_h", ctypes.c_int32),
        ("dpi", ctypes.c_uint32),
        ("format", ctypes.c_uint32),
        ("sequence", ctypes.c_uint64),
        ("capture_ms", ctypes.c_uint64),
        ("reused_cached", ctypes.c_bool),
        ("data", _DccCuaBuffer),
    ]


class _DccCuaTrajectoryEvent(ctypes.Structure):
    _fields_ = [
        ("x", ctypes.c_int32),
        ("y", ctypes.c_int32),
        ("phase", ctypes.c_uint32),
        ("button_down", ctypes.c_uint8),
        ("elapsed_ms", ctypes.c_uint64),
    ]


_TRAJECTORY_CB = ctypes.CFUNCTYPE(None, ctypes.c_void_p, ctypes.POINTER(_DccCuaTrajectoryEvent))

_CACHED_LIB: Optional[ctypes.CDLL] = None


def _default_lib_name() -> str:
    if sys.platform.startswith("win"):
        return "dcc_cua_sdk.dll"
    if sys.platform == "darwin":
        return "libdcc_cua_sdk.dylib"
    return "libdcc_cua_sdk.so"


def load_library(path: Optional[str | os.PathLike[str]] = None) -> ctypes.CDLL:
    """Load and configure the native `dcc_cua_sdk` shared library."""
    global _CACHED_LIB
    if path is None and _CACHED_LIB is not None:
        return _CACHED_LIB

    candidates: List[Path] = []
    if path is not None:
        candidates.append(Path(path))
    env_path = os.environ.get("DCC_CUA_SDK_LIB")
    if env_path:
        candidates.append(Path(env_path))
    name = _default_lib_name()
    here = Path(__file__).resolve().parent
    candidates.extend([
        here / name,
        here.parent / name,
    ])
    if len(here.parents) > 4:
        candidates.extend([
            here.parents[4] / "target" / "release" / name,
            here.parents[4] / "target" / "debug" / name,
        ])

    lib_path: Optional[str] = None
    for cand in candidates:
        if cand.is_file():
            lib_path = str(cand)
            break
    if lib_path is None:
        lib_path = name

    lib = ctypes.CDLL(lib_path)
    _configure_signatures(lib)
    if path is None:
        _CACHED_LIB = lib
    return lib


def _configure_signatures(lib: ctypes.CDLL) -> None:
    lib.dcc_cua_abi_version_v1.argtypes = [ctypes.POINTER(_DccCuaAbiVersion)]
    lib.dcc_cua_abi_version_v1.restype = ctypes.c_int32

    lib.dcc_cua_buffer_free_v1.argtypes = [ctypes.POINTER(_DccCuaBuffer)]
    lib.dcc_cua_buffer_free_v1.restype = None

    lib.dcc_cua_frame_free_v1.argtypes = [ctypes.POINTER(_DccCuaFrame)]
    lib.dcc_cua_frame_free_v1.restype = None

    lib.dcc_cua_list_windows_json_v1.argtypes = [
        ctypes.c_uint32,
        ctypes.c_uint64,
        ctypes.POINTER(_DccCuaBuffer),
        ctypes.POINTER(_DccCuaBuffer),
    ]
    lib.dcc_cua_list_windows_json_v1.restype = ctypes.c_int32

    lib.dcc_cua_activate_window_v1.argtypes = [
        ctypes.c_uint32,
        ctypes.c_uint64,
        ctypes.POINTER(ctypes.c_bool),
        ctypes.POINTER(_DccCuaBuffer),
    ]
    lib.dcc_cua_activate_window_v1.restype = ctypes.c_int32

    lib.dcc_cua_session_open_v1.argtypes = [
        ctypes.c_uint32,
        ctypes.c_uint64,
        ctypes.c_char_p,
        ctypes.c_size_t,
        ctypes.POINTER(ctypes.c_void_p),
        ctypes.POINTER(_DccCuaBuffer),
    ]
    lib.dcc_cua_session_open_v1.restype = ctypes.c_int32

    lib.dcc_cua_session_close_v1.argtypes = [ctypes.POINTER(ctypes.c_void_p)]
    lib.dcc_cua_session_close_v1.restype = None

    lib.dcc_cua_session_register_overlay_v1.argtypes = [
        ctypes.c_void_p,
        ctypes.c_uint32,
        ctypes.c_uint64,
        ctypes.POINTER(_DccCuaBuffer),
    ]
    lib.dcc_cua_session_register_overlay_v1.restype = ctypes.c_int32

    lib.dcc_cua_session_grab_frame_v1.argtypes = [
        ctypes.c_void_p,
        ctypes.c_uint32,
        ctypes.c_float,
        ctypes.POINTER(_DccCuaFrame),
        ctypes.POINTER(_DccCuaBuffer),
    ]
    lib.dcc_cua_session_grab_frame_v1.restype = ctypes.c_int32

    lib.dcc_cua_session_execute_json_v1.argtypes = [
        ctypes.c_void_p,
        ctypes.c_char_p,
        ctypes.c_size_t,
        _TRAJECTORY_CB,
        ctypes.c_void_p,
        ctypes.POINTER(_DccCuaBuffer),
        ctypes.POINTER(_DccCuaBuffer),
    ]
    lib.dcc_cua_session_execute_json_v1.restype = ctypes.c_int32

    lib.dcc_cua_session_human_interrupted_v1.argtypes = [
        ctypes.c_void_p,
        ctypes.POINTER(ctypes.c_bool),
        ctypes.POINTER(_DccCuaBuffer),
    ]
    lib.dcc_cua_session_human_interrupted_v1.restype = ctypes.c_int32

    lib.dcc_cua_session_reset_interrupt_v1.argtypes = [
        ctypes.c_void_p,
        ctypes.POINTER(_DccCuaBuffer),
    ]
    lib.dcc_cua_session_reset_interrupt_v1.restype = ctypes.c_int32

    if hasattr(lib, "dcc_cua_list_installed_apps_json_v1"):
        lib.dcc_cua_list_installed_apps_json_v1.argtypes = [
            ctypes.c_bool,
            ctypes.POINTER(_DccCuaBuffer),
            ctypes.POINTER(_DccCuaBuffer),
        ]
        lib.dcc_cua_list_installed_apps_json_v1.restype = ctypes.c_int32

        lib.dcc_cua_launch_app_json_v1.argtypes = [
            ctypes.c_char_p,
            ctypes.c_size_t,
            ctypes.POINTER(_DccCuaBuffer),
            ctypes.POINTER(_DccCuaBuffer),
        ]
        lib.dcc_cua_launch_app_json_v1.restype = ctypes.c_int32

        lib.dcc_cua_wait_for_window_json_v1.argtypes = [
            ctypes.c_char_p,
            ctypes.c_size_t,
            ctypes.POINTER(_DccCuaBuffer),
            ctypes.POINTER(_DccCuaBuffer),
        ]
        lib.dcc_cua_wait_for_window_json_v1.restype = ctypes.c_int32

        lib.dcc_cua_runtime_capabilities_json_v1.argtypes = [
            ctypes.POINTER(_DccCuaBuffer),
            ctypes.POINTER(_DccCuaBuffer),
        ]
        lib.dcc_cua_runtime_capabilities_json_v1.restype = ctypes.c_int32


def _take_buffer(lib: ctypes.CDLL, buf: _DccCuaBuffer) -> bytes:
    try:
        if not buf.data or buf.len == 0:
            return b""
        return ctypes.string_at(buf.data, buf.len)
    finally:
        lib.dcc_cua_buffer_free_v1(ctypes.byref(buf))


def _check_status(lib: ctypes.CDLL, status: int, err: _DccCuaBuffer) -> None:
    raw = _take_buffer(lib, err)
    if status == 0:
        return
    msg = raw.decode("utf-8", errors="replace") if raw else f"dcc-cua status={status}"
    code = None
    try:
        parsed = json.loads(msg)
        if isinstance(parsed, dict):
            code = parsed.get("error_code")
            msg = parsed.get("message", msg)
    except Exception:
        pass
    raise DccCuaError(status, msg, error_code=code)


@dataclass(frozen=True)
class WindowInfo:
    pid: int
    window_id: int
    title: str
    app_name: str
    class_name: str
    owner_window_id: Optional[int]
    bounds: Tuple[int, int, int, int]
    dpi: int
    is_foreground: bool
    minimized: bool
    visible: bool


@dataclass(frozen=True)
class CapturedFrame:
    width: int
    height: int
    bounds: Tuple[int, int, int, int]
    dpi: int
    format: str
    sequence: int
    capture_ms: int
    reused_cached: bool
    data: bytes

    def to_pillow(self) -> Any:
        """Convert BGRA8 or JPEG frame to a Pillow `Image` (requires `Pillow`)."""
        from io import BytesIO
        from PIL import Image  # type: ignore

        if self.format == "jpeg":
            return Image.open(BytesIO(self.data))
        return Image.frombuffer("RGBA", (self.width, self.height), self.data, "raw", "BGRA", 0, 1).copy()


@dataclass(frozen=True)
class TrajectoryEvent:
    x: int
    y: int
    phase: str
    button_down: bool
    elapsed_ms: int


@dataclass(frozen=True)
class ActionResult:
    ok: bool
    elapsed_ms: int
    events_sent: int
    final_point: Optional[Tuple[int, int]]
    human_interrupted: bool
    focus_lost: bool
    error: Optional[str]


def abi_version(lib: Optional[ctypes.CDLL] = None) -> Tuple[int, int, int]:
    dll = lib or load_library()
    ver = _DccCuaAbiVersion()
    st = dll.dcc_cua_abi_version_v1(ctypes.byref(ver))
    if st != 0:
        raise DccCuaError(st, "failed to read dcc-cua ABI version")
    return (ver.major, ver.minor, ver.patch)


def list_windows(
    filter_pid: int = 0,
    filter_hwnd: int = 0,
    *,
    lib: Optional[ctypes.CDLL] = None,
) -> List[WindowInfo]:
    dll = lib or load_library()
    out = _DccCuaBuffer()
    err = _DccCuaBuffer()
    st = dll.dcc_cua_list_windows_json_v1(filter_pid, filter_hwnd, ctypes.byref(out), ctypes.byref(err))
    _check_status(dll, st, err)
    payload = json.loads(_take_buffer(dll, out).decode("utf-8"))
    return [
        WindowInfo(
            pid=item["pid"],
            window_id=item["window_id"],
            title=item["title"],
            app_name=item["app_name"],
            class_name=item["class_name"],
            owner_window_id=item.get("owner_window_id"),
            bounds=tuple(item["bounds"]),  # type: ignore[arg-type]
            dpi=item["dpi"],
            is_foreground=item["is_foreground"],
            minimized=item["minimized"],
            visible=item["visible"],
        )
        for item in payload.get("windows", [])
    ]


def activate_window(pid: int, hwnd: int, *, lib: Optional[ctypes.CDLL] = None) -> bool:
    dll = lib or load_library()
    fg = ctypes.c_bool(False)
    err = _DccCuaBuffer()
    st = dll.dcc_cua_activate_window_v1(pid, hwnd, ctypes.byref(fg), ctypes.byref(err))
    _check_status(dll, st, err)
    return bool(fg.value)


class NativeSession:
    """In-process zero-sidecar CUA session bound to one exact `(pid, hwnd)`."""

    def __init__(
        self,
        pid: int,
        hwnd: int,
        *,
        pacing: str = "fast",
        keyboard_cadence: str = "fast",
        enable_human_takeover_hook: bool = True,
        enable_persistent_wgc: bool = True,
        trusted_overlay_pids: Sequence[int] = (),
        trusted_overlay_hwnds: Sequence[int] = (),
        lib: Optional[ctypes.CDLL] = None,
    ) -> None:
        self._lib = lib or load_library()
        self._handle = ctypes.c_void_p()
        cfg = json.dumps({
            "pacing": pacing,
            "keyboard_cadence": keyboard_cadence,
            "enable_human_takeover_hook": enable_human_takeover_hook,
            "enable_persistent_wgc": enable_persistent_wgc,
            "trusted_overlay_pids": list(trusted_overlay_pids),
            "trusted_overlay_hwnds": list(trusted_overlay_hwnds),
        }).encode("utf-8")
        err = _DccCuaBuffer()
        self._in_execute = 0
        self._close_pending = False
        st = self._lib.dcc_cua_session_open_v1(
            pid, hwnd, cfg, len(cfg), ctypes.byref(self._handle), ctypes.byref(err)
        )
        _check_status(self._lib, st, err)

    def __enter__(self) -> "NativeSession":
        return self

    def __exit__(self, *_: Any) -> None:
        self.close()

    def close(self) -> None:
        if self._in_execute > 0:
            self._close_pending = True
            return
        if self._handle and self._handle.value:
            self._lib.dcc_cua_session_close_v1(ctypes.byref(self._handle))

    def __del__(self) -> None:
        try:
            self.close()
        except Exception:
            pass

    def register_overlay(self, overlay_pid: int, overlay_hwnd: int = 0) -> None:
        err = _DccCuaBuffer()
        st = self._lib.dcc_cua_session_register_overlay_v1(
            self._handle, overlay_pid, overlay_hwnd, ctypes.byref(err)
        )
        _check_status(self._lib, st, err)

    def grab_frame(self, *, timeout_ms: int = 120, jpeg_quality: float = 0.0) -> CapturedFrame:
        frame = _DccCuaFrame()
        err = _DccCuaBuffer()
        st = self._lib.dcc_cua_session_grab_frame_v1(
            self._handle, timeout_ms, float(jpeg_quality), ctypes.byref(frame), ctypes.byref(err)
        )
        _check_status(self._lib, st, err)
        try:
            raw = ctypes.string_at(frame.data.data, frame.data.len) if frame.data.data else b""
            return CapturedFrame(
                width=frame.width,
                height=frame.height,
                bounds=(frame.bounds_x, frame.bounds_y, frame.bounds_w, frame.bounds_h),
                dpi=frame.dpi,
                format="jpeg" if frame.format == FRAME_FORMAT_JPEG else "bgra8",
                sequence=frame.sequence,
                capture_ms=frame.capture_ms,
                reused_cached=bool(frame.reused_cached),
                data=raw,
            )
        finally:
            self._lib.dcc_cua_frame_free_v1(ctypes.byref(frame))

    def execute(
        self,
        action: dict[str, Any],
        *,
        on_trajectory: Optional[Callable[[TrajectoryEvent], None]] = None,
    ) -> ActionResult:
        raw_req = json.dumps(action).encode("utf-8")
        out = _DccCuaBuffer()
        err = _DccCuaBuffer()
        if on_trajectory is not None:
            def _trampoline(_ctx: Any, ev_ptr: Any) -> None:
                ev = ev_ptr.contents
                on_trajectory(
                    TrajectoryEvent(
                        x=ev.x,
                        y=ev.y,
                        phase=PHASE_NAMES.get(ev.phase, "unknown"),
                        button_down=bool(ev.button_down),
                        elapsed_ms=ev.elapsed_ms,
                    )
                )
            cb = _TRAJECTORY_CB(_trampoline)
        else:
            cb = _TRAJECTORY_CB()
        self._in_execute += 1
        try:
            st = self._lib.dcc_cua_session_execute_json_v1(
                self._handle, raw_req, len(raw_req), cb, None, ctypes.byref(out), ctypes.byref(err)
            )
            _check_status(self._lib, st, err)
            res = json.loads(_take_buffer(self._lib, out).decode("utf-8"))
        finally:
            self._in_execute -= 1
            if self._in_execute == 0 and self._close_pending:
                self._close_pending = False
                self.close()
        fp = res.get("final_point")
        return ActionResult(
            ok=bool(res["ok"]),
            elapsed_ms=int(res["elapsed_ms"]),
            events_sent=int(res["events_sent"]),
            final_point=(int(fp[0]), int(fp[1])) if fp else None,
            human_interrupted=bool(res["human_interrupted"]),
            focus_lost=bool(res["focus_lost"]),
            error=res.get("error"),
        )

    def click(
        self,
        x: int,
        y: int,
        *,
        space: str = "window",
        button: str = "left",
        count: int = 1,
        modifiers: Sequence[str] = (),
        pacing: Optional[str] = None,
        on_trajectory: Optional[Callable[[TrajectoryEvent], None]] = None,
    ) -> ActionResult:
        req: dict[str, Any] = {
            "action": "click",
            "x": x,
            "y": y,
            "space": space,
            "button": button,
            "count": count,
            "modifiers": list(modifiers),
        }
        if pacing is not None:
            req["pacing"] = pacing
        return self.execute(req, on_trajectory=on_trajectory)

    def drag(
        self,
        from_xy: Tuple[int, int],
        to_xy: Tuple[int, int],
        *,
        space: str = "window",
        duration_ms: Optional[int] = None,
        button: str = "left",
        modifiers: Sequence[str] = (),
        on_trajectory: Optional[Callable[[TrajectoryEvent], None]] = None,
    ) -> ActionResult:
        req: dict[str, Any] = {
            "action": "drag",
            "from_x": from_xy[0],
            "from_y": from_xy[1],
            "to_x": to_xy[0],
            "to_y": to_xy[1],
            "space": space,
            "button": button,
            "modifiers": list(modifiers),
        }
        if duration_ms is not None:
            req["duration_ms"] = duration_ms
        return self.execute(req, on_trajectory=on_trajectory)

    def stroke(
        self,
        points: Iterable[Tuple[int, int]],
        *,
        space: str = "window",
        duration_ms: Optional[int] = None,
        button: str = "left",
        on_trajectory: Optional[Callable[[TrajectoryEvent], None]] = None,
    ) -> ActionResult:
        req: dict[str, Any] = {
            "action": "stroke",
            "points": [[int(x), int(y)] for x, y in points],
            "space": space,
            "button": button,
        }
        if duration_ms is not None:
            req["duration_ms"] = duration_ms
        return self.execute(req, on_trajectory=on_trajectory)

    def keypress(self, keys: Sequence[str], *, duration_ms: Optional[int] = None) -> ActionResult:
        req: dict[str, Any] = {"action": "keypress", "keys": list(keys)}
        if duration_ms is not None:
            req["duration_ms"] = duration_ms
        return self.execute(req)

    def type_text(self, text: str, *, cadence: Optional[str] = None) -> ActionResult:
        req: dict[str, Any] = {"action": "type_text", "text": text}
        if cadence is not None:
            req["cadence"] = cadence
        return self.execute(req)

    @property
    def human_interrupted(self) -> bool:
        flag = ctypes.c_bool(False)
        err = _DccCuaBuffer()
        st = self._lib.dcc_cua_session_human_interrupted_v1(
            self._handle, ctypes.byref(flag), ctypes.byref(err)
        )
        _check_status(self._lib, st, err)
        return bool(flag.value)

    def reset_human_interrupt(self) -> None:
        err = _DccCuaBuffer()
        st = self._lib.dcc_cua_session_reset_interrupt_v1(self._handle, ctypes.byref(err))
        _check_status(self._lib, st, err)


def list_installed_apps(
    *, use_warm_cache: bool = True, lib: Optional[ctypes.CDLL] = None
) -> dict[str, Any]:
    dll = lib or load_library()
    out = _DccCuaBuffer()
    err = _DccCuaBuffer()
    st = dll.dcc_cua_list_installed_apps_json_v1(use_warm_cache, ctypes.byref(out), ctypes.byref(err))
    _check_status(dll, st, err)
    return json.loads(_take_buffer(dll, out).decode("utf-8"))


def launch_app(request: dict[str, Any], *, lib: Optional[ctypes.CDLL] = None) -> dict[str, Any]:
    dll = lib or load_library()
    payload = json.dumps(request).encode("utf-8")
    out = _DccCuaBuffer()
    err = _DccCuaBuffer()
    st = dll.dcc_cua_launch_app_json_v1(payload, len(payload), ctypes.byref(out), ctypes.byref(err))
    _check_status(dll, st, err)
    return json.loads(_take_buffer(dll, out).decode("utf-8"))


def wait_for_window(query: dict[str, Any], *, lib: Optional[ctypes.CDLL] = None) -> dict[str, Any]:
    dll = lib or load_library()
    payload = json.dumps(query).encode("utf-8")
    out = _DccCuaBuffer()
    err = _DccCuaBuffer()
    st = dll.dcc_cua_wait_for_window_json_v1(payload, len(payload), ctypes.byref(out), ctypes.byref(err))
    _check_status(dll, st, err)
    return json.loads(_take_buffer(dll, out).decode("utf-8"))


def runtime_capabilities(*, lib: Optional[ctypes.CDLL] = None) -> dict[str, Any]:
    dll = lib or load_library()
    out = _DccCuaBuffer()
    err = _DccCuaBuffer()
    st = dll.dcc_cua_runtime_capabilities_json_v1(ctypes.byref(out), ctypes.byref(err))
    _check_status(dll, st, err)
    return json.loads(_take_buffer(dll, out).decode("utf-8"))
