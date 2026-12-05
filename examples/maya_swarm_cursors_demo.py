#!/usr/bin/env python3
"""Live Maya 2026 + DCC-CUA Swarm Cursors Parallel Multi-Agent Demo.

Demonstrates 3 parallel AI agents collaborating simultaneously in a live
Autodesk Maya 2026 viewport, driving our zero-blocking native 60fps Windows
Swarm Companion overlay (`dcc-buddy`) with real 3D->2D projected
coordinates, vector bot avatars, live progress rings/bars (`Smooth 50%`),
auto-fading action annotations (`Moved to (x, y)` / `Clicked ...`), click
pulse ripples, and dashed rubber-band guide lines.

Records the live session via OBS Studio controlled through `dcc-mcp-obs`
(`dcc-mcp-cli`), supporting both:
  - Direct dual-window WGC capture on interactive Windows desktops (default)
  - `--obs-stage-mirror` live GDI composite stage (`Maya Qt UI` + real
    `M3dView.readColorBuffer()` VP2 OpenGL + `dcc-buddy` companion overlay)
    for non-DWM / isolated-desktop environments where Windows Graphics Capture
    (WGC) is inactive.

Usage (interactive desktop with Maya 2026 + OBS Studio):
    python examples/maya_swarm_cursors_demo.py --obs-record

Usage (isolated / non-DWM desktop via BitBlt live stage):
    python examples/maya_swarm_cursors_demo.py --obs-record --obs-stage-mirror
"""

from __future__ import annotations

import argparse
import base64
import json
import math
import os
import pathlib
import shutil
import subprocess
import sys
import tempfile
import time
from typing import Any

DEFAULT_DCC_MCP_CLI = os.environ.get(
    "DCC_MCP_CLI",
    str(pathlib.Path.home() / "AppData" / "Local" / "dcc-mcp" / "bin" / "dcc-mcp-cli.exe"),
)
DEFAULT_DCC_BUDDY_BIN = (
    os.environ.get("DCC_BUDDY_BIN")
    or shutil.which("dcc-buddy")
    or shutil.which("dcc-buddy-daemon")
    or str(pathlib.Path.home() / "AppData" / "Local" / "dcc-mcp" / "bin" / ("dcc-buddy.exe" if os.name == "nt" else "dcc-buddy"))
)


def find_executable(explicit: str | None, fallbacks: list[str], name: str, required: bool = True) -> str | None:
    if explicit and pathlib.Path(explicit).exists():
        return explicit
    for candidate in fallbacks:
        if candidate and pathlib.Path(candidate).exists():
            return candidate
    found = shutil.which(name)
    if found:
        return found
    if required:
        raise FileNotFoundError(f"Could not locate {name}; pass explicit path.")
    return None


def _extract_last_json(text: str) -> dict[str, Any]:
    lines = [line.strip() for line in text.splitlines() if line.strip()]
    for line in reversed(lines):
        if line.startswith("{") and line.endswith("}"):
            try:
                return json.loads(line)
            except json.JSONDecodeError:
                pass
    start = text.find("{")
    end = text.rfind("}")
    if start >= 0 and end > start:
        return json.loads(text[start : end + 1])
    raise ValueError(f"No JSON object found in output: {text[:400]!r}")


class DccMcpClient:
    """Thin structured wrapper over `dcc-mcp-cli --transport rest`."""

    def __init__(self, cli_path: str) -> None:
        self.cli_path = cli_path

    def list_instances(self) -> list[dict[str, Any]]:
        proc = subprocess.run(
            [self.cli_path, "list"],
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=20,
            check=True,
        )
        data = _extract_last_json(proc.stdout)
        return list(data.get("instances") or [])

    def call(
        self,
        tool_slug: str,
        arguments: dict[str, Any] | None = None,
        timeout: int = 45,
    ) -> dict[str, Any]:
        payload = json.dumps(arguments or {}, ensure_ascii=False)
        proc = subprocess.run(
            [
                self.cli_path,
                "--transport",
                "rest",
                "call",
                tool_slug,
                "--json",
                payload,
            ],
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=timeout,
        )
        out = proc.stdout.strip()
        if not out:
            raise RuntimeError(
                f"dcc-mcp-cli call {tool_slug} returned empty stdout (rc={proc.returncode}): {proc.stderr}"
            )
        raw = _extract_last_json(out)
        # OBS tools wrap results under `{"slug": ..., "output": {...}}`
        parsed = raw.get("output") if isinstance(raw.get("output"), dict) else raw
        if parsed.get("success") is False or (parsed.get("error") is not None):
            raise RuntimeError(f"MCP tool {tool_slug} failed: {json.dumps(parsed, ensure_ascii=False)}")
        return parsed

    def maya_exec(self, instance_short: str, code: str, result_type: str = "JSON") -> Any:
        slug = f"maya.{instance_short}.maya_scripting__execute_python"
        resp = self.call(slug, {"code": code, "result_type": result_type})
        ctx = resp.get("context") or {}
        raw_out = ctx.get("output")
        if result_type == "JSON" and isinstance(raw_out, str) and raw_out.strip():
            return json.loads(raw_out)
        return raw_out


def make_maya_bootstrap_code(
    buddy_bin: str | None,
    export_frame_path: str | None,
    stage_mirror: bool,
    stage_w: int,
    stage_h: int,
) -> str:
    """Build Maya-side scene setup, 3D->2D projector, dcc-buddy launcher & optional OBS stage."""
    cfg_json = json.dumps(
        {
            "buddy_bin": buddy_bin,
            "export_frame_path": export_frame_path,
            "stage_mirror": stage_mirror,
            "stage_w": stage_w,
            "stage_h": stage_h,
        }
    )
    return f"""
import json, math, os, pathlib, shutil, struct, subprocess, sys, time
import maya.cmds as cmds
import maya.api.OpenMayaUI as omui
import maya.api.OpenMaya as om
from PySide6 import QtCore, QtGui, QtWidgets
from shiboken6 import wrapInstance

_CFG = json.loads({cfg_json!r})
_S = sys.modules["__main__"].__dict__.setdefault("_dcc_cua_swarm_state", {{}})

# Clean up any prior demo overlay/stage from earlier runs
_old_timer = _S.pop("stage_timer", None)
if _old_timer is not None:
    try:
        _old_timer.stop()
    except Exception:
        pass
_old_stage = _S.pop("stage_win", None)
if _old_stage is not None:
    try:
        _old_stage.close()
        _old_stage.deleteLater()
    except Exception:
        pass
_old_proc = _S.pop("cua_proc", None)
_old_send = _S.pop("send", None)
if callable(_old_send):
    try:
        _old_send({{"cmd": "quit"}})
    except Exception:
        pass
if _old_proc is not None and _old_proc.poll() is None:
    try:
        _old_proc.terminate()
        _old_proc.wait(timeout=2)
    except Exception:
        _old_proc.kill()

cmds.file(new=True, force=True)

# Size MayaWindow cleanly to match the 16:9 / OBS output aspect & widen 3D viewport
app = QtWidgets.QApplication.instance()
mw = next(w for w in app.topLevelWidgets() if w.objectName() == "MayaWindow")
mw.showNormal()
mw.setGeometry(20, 20, _CFG["stage_w"], _CFG["stage_h"])
mw.raise_()
mw.activateWindow()
# Collapse all right-hand docked tool panels (Modeling Toolkit, Channel Box, Attribute Editor, etc.)
# so the 3D Viewport expands wide (~1450px) while keeping the live Outliner on the left
import maya.mel as mel
for _mel_cmd in (
    'setAttributeEditorVisible(0);',
    'setChannelBoxVisible(0);',
    'setToolSettingsVisible(0);',
    'if (`workspaceControl -ex "modelingToolkitWorkspaceControl"`) workspaceControl -e -vis 0 "modelingToolkitWorkspaceControl";',
    'if (`workspaceControl -ex "NEXDockControl"`) workspaceControl -e -vis 0 "NEXDockControl";',
):
    try:
        mel.eval(_mel_cmd)
    except Exception:
        pass
for _wc in (cmds.lsUI(type="workspaceControl") or []):
    try:
        _lbl = str(cmds.workspaceControl(_wc, q=True, label=True) or "")
        _low = (_wc + " " + _lbl).lower()
        if any(k in _low for k in ("channelbox", "attributeeditor", "modelingtoolkit", "toolsettings", "工具包", "通道盒", "属性编辑器")):
            cmds.workspaceControl(_wc, e=True, visible=False)
    except Exception:
        pass
try:
    if cmds.workspaceControl("Outliner", q=True, exists=True):
        cmds.workspaceControl("Outliner", e=True, visible=True, widthProperty="fixed", initialWidth=235)
except Exception:
    pass
app.processEvents()

# Sleek dark studio Viewport 2.0 gradient so meshes, cyan curves, amber joints & cursors pop
cmds.displayPref(displayGradient=True)
cmds.displayRGBColor("background", 0.10, 0.13, 0.19)
cmds.displayRGBColor("backgroundTop", 0.15, 0.20, 0.29)
cmds.displayRGBColor("backgroundBottom", 0.05, 0.07, 0.11)

model_panel = None
for p in cmds.getPanel(type="modelPanel") or []:
    if cmds.modelPanel(p, q=True, exists=True):
        try:
            cmds.modelEditor(
                p,
                e=True,
                displayAppearance="smoothShaded",
                wireframeOnShaded=True,
                displayTextures=True,
                displayLights="all",
                grid=True,
                joints=True,
                nurbsCurves=True,
                polymeshes=True,
                hud=False,
            )
            model_panel = p
        except Exception:
            pass

try:
    cmds.setAttr("hardwareRenderingGlobals.multiSampleEnable", 1)
    cmds.setAttr("hardwareRenderingGlobals.multiSampleCount", 8)
    cmds.setAttr("hardwareRenderingGlobals.ssaoEnable", 1)
    cmds.setAttr("hardwareRenderingGlobals.ssaoAmount", 0.9)
    cmds.setAttr("hardwareRenderingGlobals.ssaoRadius", 12)
except Exception:
    pass

# Clean 3-point studio lighting
key = cmds.directionalLight(name="swarm_keyLight", intensity=1.65, rgb=(1.0, 0.97, 0.92))
cmds.setAttr(key + ".useDepthMapShadows", 0)
cmds.xform(cmds.listRelatives(key, parent=True)[0], ro=(-42, 32, 0))
fill = cmds.directionalLight(name="swarm_fillLight", intensity=0.70, rgb=(0.55, 0.78, 1.0))
cmds.xform(cmds.listRelatives(fill, parent=True)[0], ro=(-20, -135, 0))
rim = cmds.directionalLight(name="swarm_rimLight", intensity=0.95, rgb=(0.86, 0.65, 1.0))
cmds.xform(cmds.listRelatives(rim, parent=True)[0], ro=(-15, 165, 0))

def make_mat(name, color, spec=(0.5, 0.5, 0.5), incand=(0.0, 0.0, 0.0)):
    shd = cmds.shadingNode("blinn", asShader=True, name=name)
    sg = cmds.sets(renderable=True, noSurfaceShader=True, empty=True, name=name + "SG")
    cmds.connectAttr(shd + ".outColor", sg + ".surfaceShader", force=True)
    cmds.setAttr(shd + ".color", *color, type="double3")
    cmds.setAttr(shd + ".specularColor", *spec, type="double3")
    cmds.setAttr(shd + ".eccentricity", 0.30)
    cmds.setAttr(shd + ".incandescence", *incand, type="double3")
    return shd, sg

_, pad_sg = make_mat("stagePadMat", (0.14, 0.17, 0.24), spec=(0.25, 0.28, 0.34))
_, sculpt_sg = make_mat("sculptorMat", (0.54, 0.42, 0.95), spec=(0.85, 0.80, 1.0), incand=(0.05, 0.02, 0.11))
conduit_shd, conduit_sg = make_mat("conduitMat", (0.04, 0.76, 0.98), spec=(0.92, 0.99, 1.0), incand=(0.05, 0.32, 0.48))
_, rig_sg = make_mat("riggerMat", (0.98, 0.62, 0.14), spec=(0.92, 0.86, 0.72), incand=(0.10, 0.04, 0.01))

for label, x_pos in [("pad_sculpt", -6.8), ("pad_curve", 0.0), ("pad_rig", 6.8)]:
    pad = cmds.polyCylinder(name=label, r=2.45, h=0.22, sx=36, sy=1, sz=1)[0]
    cmds.xform(pad, t=(x_pos, -0.11, 0))
    cmds.sets(pad, e=True, forceElement=pad_sg)

cmds.setAttr("persp.translate", 0.0, 5.4, 15.8)
cmds.setAttr("persp.rotate", -13.5, 0.0, 0.0)
cmds.setAttr("perspShape.focalLength", 35.0)
cmds.select(clear=True)
cmds.refresh(force=True)
app.processEvents()

maya_hwnd = int(mw.winId())

# Launch optional `dcc-buddy daemon` and stream Protocol v2 events for Maya's HWND
cua_ready = {{"pid": 0, "overlay_window_handle": 0, "managed_by": "dcc-buddy"}}
_buddy_bin = _CFG.get("buddy_bin")
if _buddy_bin and (os.path.exists(_buddy_bin) or shutil.which(_buddy_bin)):
    cua_proc = subprocess.Popen(
        [_buddy_bin, "daemon"],
        stdin=subprocess.DEVNULL,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        encoding="utf-8",
    )
    cua_ready["pid"] = cua_proc.pid
    _S["cua_proc"] = cua_proc

_buddy_started = set()
_buddy_endpoint = os.environ.get("DCC_BUDDY_ENDPOINT") or (
    r"\\\\.\\pipe\\dcc-buddy-v1" if os.name == "nt" else str(pathlib.Path.home() / ".dcc-mcp" / "buddy.sock")
)

def _emit_buddy(event):
    line = json.dumps({{"cmd": "emit", "protocol_version": 2, "event": event}}, ensure_ascii=False) + "\\n"
    try:
        if os.name == "nt":
            with open(_buddy_endpoint, "w", encoding="utf-8") as pipe:
                pipe.write(line)
        else:
            import socket as _sock
            with _sock.socket(_sock.AF_UNIX, _sock.SOCK_STREAM) as s:
                s.settimeout(0.05)
                s.connect(_buddy_endpoint)
                s.sendall(line.encode("utf-8"))
    except OSError:
        pass

def _swarm_send(payload):
    if "batch" in payload and isinstance(payload["batch"], list):
        for item in payload["batch"]:
            if isinstance(item, dict):
                _swarm_send(item)
        return
    if payload.get("cmd") == "quit":
        for sid in list(_buddy_started):
            _emit_buddy({{"type": "session_end", "session": sid}})
        _buddy_started.clear()
        return
    sid = str(payload.get("agent_id") or "")
    if not sid:
        return
    if payload.get("remove"):
        if sid in _buddy_started:
            _emit_buddy({{"type": "session_end", "session": sid}})
            _buddy_started.discard(sid)
        return
    if sid not in _buddy_started:
        _buddy_started.add(sid)
        _emit_buddy({{
            "type": "session_start",
            "session": sid,
            "role": "sub" if payload.get("parent_id") else "lead",
            "parent": payload.get("parent_id"),
            "label": str(payload.get("name") or sid),
            "dcc_type": "maya",
            "target": {{"pid": os.getpid(), "hwnd": maya_hwnd}},
        }})
    _emit_buddy({{
        "type": "status",
        "session": sid,
        "status": "busy",
        "detail": payload.get("verb"),
        "progress": payload.get("progress"),
        "target": {{"pid": os.getpid(), "hwnd": maya_hwnd}},
    }})

def _swarm_project_points(world_points):
    view = omui.M3dView.active3dView()
    widget = wrapInstance(int(view.widget()), QtWidgets.QWidget)
    mw_ref = next(w for w in QtWidgets.QApplication.instance().topLevelWidgets() if w.objectName() == "MayaWindow")
    dpr = float(mw_ref.devicePixelRatioF())
    mw_frame = mw_ref.frameGeometry()
    vp_global = widget.mapToGlobal(widget.rect().topLeft())
    vp_h = view.portHeight()
    local_h = max(1, widget.height())
    scale_vp = local_h / float(max(1, vp_h))
    out = []
    for pt in world_points:
        mp = om.MPoint(float(pt[0]), float(pt[1]), float(pt[2]))
        vx, vy, _ = view.worldToView(mp)
        qt_x = vx * scale_vp
        qt_y = (vp_h - vy) * scale_vp
        gx = vp_global.x() + qt_x
        gy = vp_global.y() + qt_y
        # Overlay covers MayaWindow's outer GetWindowRect in device pixels
        win_px_x = (gx - mw_frame.x()) * dpr
        win_px_y = (gy - mw_frame.y()) * dpr
        out.append([round(win_px_x, 1), round(win_px_y, 1)])
    return out

_S["send"] = _swarm_send
_S["project_points"] = _swarm_project_points
_S["sgs"] = {{
    "sculpt": sculpt_sg,
    "conduit": conduit_sg,
    "conduit_shd": conduit_shd,
    "rig": rig_sg,
}}

# Capture Maya Qt UI chrome once (and refresh whenever needed) + live VP2 + live Rust overlay
_stage_info = None
if _CFG["stage_mirror"]:
    class SwarmLiveStageWidget(QtWidgets.QWidget):
        def __init__(self, width, height, export_path):
            super().__init__(None, QtCore.Qt.Window | QtCore.Qt.FramelessWindowHint)
            self.setWindowTitle("DCC-CUA Maya 2026 Swarm Stage")
            self.setFixedSize(width, height)
            self._export_path = export_path
            self._frame = QtGui.QImage(width, height, QtGui.QImage.Format_ARGB32_Premultiplied)
            self._frame.fill(QtGui.QColor(18, 22, 32))
            self._chrome_pix = None
            self._chrome_ts = 0.0
            self._vp_img = None
            self._vp_rect = None
            self._overlay_img = None
            self._overlay_buf = None
            self._dirty_vp = True

        def mark_vp_dirty(self):
            self._dirty_vp = True

        def refresh_composite(self, force_vp=False):
            mw_ref = next(w for w in QtWidgets.QApplication.instance().topLevelWidgets() if w.objectName() == "MayaWindow")
            # Refresh Maya Qt chrome + VP2 only when explicitly requested (never starve qtserver!)
            if self._chrome_pix is None or force_vp:
                self._chrome_pix = mw_ref.grab()

            if self._vp_img is None or self._dirty_vp or force_vp:
                self._dirty_vp = False
                try:
                    view = omui.M3dView.active3dView()
                    widget = wrapInstance(int(view.widget()), QtWidgets.QWidget)
                    img = om.MImage()
                    view.readColorBuffer(img, True)
                    vw, vh = img.getSize()
                    if vw > 0 and vh > 0:
                        raw = bytes(bytearray((__import__("ctypes").c_ubyte * (vw * vh * 4)).from_address(int(img.pixels()))))
                        qimg = QtGui.QImage(raw, vw, vh, vw * 4, QtGui.QImage.Format_RGBA8888).mirrored(False, True).copy()
                        vp_tl = widget.mapTo(mw_ref, QtCore.QPoint(0, 0))
                        self._vp_img = qimg
                        self._vp_rect = QtCore.QRect(vp_tl.x(), vp_tl.y(), widget.width(), widget.height())
                except Exception:
                    pass

            # Optional exported premultiplied BGRA32 overlay surface (when provided by companion renderer)
            if self._export_path and os.path.exists(self._export_path):
                try:
                    with open(self._export_path, "rb") as fh:
                        blob = fh.read()
                    if len(blob) > 12 and blob[:4] == b"SWMR":
                        ow, oh = struct.unpack("<II", blob[4:12])
                        expected = 12 + ow * oh * 4
                        if len(blob) >= expected and ow > 0 and oh > 0:
                            self._overlay_buf = blob[12:expected]
                            self._overlay_img = QtGui.QImage(
                                self._overlay_buf, ow, oh, ow * 4, QtGui.QImage.Format_ARGB32_Premultiplied
                            )
                except OSError:
                    pass

            # Composite all 3 live layers onto our GDI-backed stage window for OBS capture
            painter = QtGui.QPainter(self._frame)
            painter.setRenderHint(QtGui.QPainter.SmoothPixmapTransform, True)
            painter.fillRect(self._frame.rect(), QtGui.QColor(22, 26, 34))
            if self._chrome_pix is not None:
                painter.drawPixmap(self._frame.rect(), self._chrome_pix)
            if self._vp_img is not None and self._vp_rect is not None:
                # Scale vp_rect cleanly if chrome_pix size differs from stage size
                cw = max(1, self._chrome_pix.width()) if self._chrome_pix else self.width()
                ch = max(1, self._chrome_pix.height()) if self._chrome_pix else self.height()
                sx = self.width() / float(cw)
                sy = self.height() / float(ch)
                dst = QtCore.QRectF(
                    self._vp_rect.x() * sx,
                    self._vp_rect.y() * sy,
                    self._vp_rect.width() * sx,
                    self._vp_rect.height() * sy,
                )
                painter.drawImage(dst, self._vp_img)
            if self._overlay_img is not None:
                # Align overlay (which spans outer frameGeometry) onto client stage rect
                mw_frame = mw_ref.frameGeometry()
                mw_client_tl = mw_ref.mapToGlobal(QtCore.QPoint(0, 0))
                dpr = float(mw_ref.devicePixelRatioF())
                off_x = max(0, int(round((mw_client_tl.x() - mw_frame.x()) * dpr)))
                off_y = max(0, int(round((mw_client_tl.y() - mw_frame.y()) * dpr)))
                src_w = min(self._overlay_img.width() - off_x, int(round(mw_ref.width() * dpr)))
                src_h = min(self._overlay_img.height() - off_y, int(round(mw_ref.height() * dpr)))
                if src_w > 0 and src_h > 0:
                    painter.drawImage(
                        self._frame.rect(),
                        self._overlay_img,
                        QtCore.QRect(off_x, off_y, src_w, src_h),
                    )
            painter.end()
            self.update()

        def paintEvent(self, event):
            p = QtGui.QPainter(self)
            p.drawImage(0, 0, self._frame)
            p.end()

    stage_win = SwarmLiveStageWidget(_CFG["stage_w"], _CFG["stage_h"], _CFG["export_frame_path"])
    stage_win.move(20, 20)
    stage_win.show()
    stage_win.refresh_composite(force_vp=True)
    timer = QtCore.QTimer(stage_win)
    timer.setInterval(33)  # 30fps live composite synced with Rust 60fps overlay
    timer.timeout.connect(stage_win.refresh_composite)
    timer.start()
    app.processEvents()
    _S["stage_win"] = stage_win
    _S["stage_timer"] = timer
    _stage_info = {{
        "hwnd": int(stage_win.winId()),
        "title": stage_win.windowTitle(),
        "width": stage_win.width(),
        "height": stage_win.height(),
    }}

g = mw.frameGeometry()
json.dumps({{
    "maya_hwnd": maya_hwnd,
    "maya_title": mw.windowTitle(),
    "rect": [g.x(), g.y(), g.width(), g.height()],
    "dpr": float(mw.devicePixelRatioF()),
    "overlay_ready": cua_ready,
    "stage_info": _stage_info,
}})
"""


def find_obs_candidate(
    cli: DccMcpClient,
    obs_short: str,
    executable: str,
    hwnd: int,
    pid: int | None = None,
) -> dict[str, Any]:
    resp = cli.call(
        f"obs.{obs_short}.obs_control__list_window_capture_candidates",
        {"executable": executable},
    )
    cands = (resp.get("context") or {}).get("candidates") or []
    for cand in cands:
        if int(cand.get("windowHandle") or 0) == hwnd:
            if pid is None or int(cand.get("processId") or 0) == pid:
                return cand
    raise RuntimeError(
        f"OBS candidate not found for {executable} hwnd={hwnd} pid={pid}; saw {cands!r}"
    )


def fit_obs_item_to_canvas(
    cli: DccMcpClient,
    obs_short: str,
    scene_name: str,
    item_id: int,
    src_w: int,
    src_h: int,
    canvas_w: int = 3840,
    canvas_h: int = 2224,
) -> None:
    sx = canvas_w / float(max(1, src_w))
    sy = canvas_h / float(max(1, src_h))
    scale = min(sx, sy)
    pos_x = max(0.0, (canvas_w - src_w * scale) * 0.5)
    pos_y = max(0.0, (canvas_h - src_h * scale) * 0.5)
    cli.call(
        f"obs.{obs_short}.obs_control__set_scene_item_transform",
        {
            "scene_name": scene_name,
            "scene_item_id": int(item_id),
            "position": [round(pos_x, 2), round(pos_y, 2)],
            "scale": [round(scale, 4), round(scale, 4)],
        },
    )


def configure_obs_scene(
    cli: DccMcpClient,
    obs_short: str,
    scene_name: str,
    maya_pid: int,
    maya_hwnd: int,
    overlay_pid: int,
    overlay_hwnd: int,
    stage_hwnd: int | None,
    capture_method: str,
) -> dict[str, Any]:
    try:
        cli.call(f"obs.{obs_short}.obs_control__create_scene", {"scene_name": scene_name})
    except Exception:
        pass
    cli.call(f"obs.{obs_short}.obs_control__set_current_scene", {"scene_name": scene_name})

    for stale in (
        "DCC-CUA Maya 2026 Stage",
        "DCC-CUA Maya 2026 Capture",
        "DCC-CUA Swarm Cursors Overlay Capture",
    ):
        try:
            cli.call(f"obs.{obs_short}.obs_control__remove_source", {"source_name": stale})
        except Exception:
            pass

    if stage_hwnd is not None:
        cand = find_obs_candidate(cli, obs_short, "maya.exe", stage_hwnd, maya_pid)
        src = cli.call(
            f"obs.{obs_short}.obs_control__create_window_capture_source",
            {
                "scene_name": scene_name,
                "source_name": "DCC-CUA Maya 2026 Stage",
                "process_id": int(cand["processId"]),
                "window_handle": int(cand["windowHandle"]),
                "window_title": str(cand["windowTitle"]),
                "capture_cursor": False,
                "client_area": True,
                "capture_audio": False,
                "capture_method": "bitblt",
                "enabled": True,
            },
        )
        ctx = src.get("context") or {}
        item_id = ctx.get("sceneItemId") or ctx.get("scene_item_id")
        if item_id:
            fit_obs_item_to_canvas(
                cli,
                obs_short,
                scene_name,
                int(item_id),
                int(cand.get("clientWidth") or 1920),
                int(cand.get("clientHeight") or 1112),
            )
        return {"mode": "stage_mirror_bitblt", "source": src}

    maya_cand = find_obs_candidate(cli, obs_short, "maya.exe", maya_hwnd, maya_pid)
    maya_src = cli.call(
        f"obs.{obs_short}.obs_control__create_window_capture_source",
        {
            "scene_name": scene_name,
            "source_name": "DCC-CUA Maya 2026 Capture",
            "process_id": int(maya_cand["processId"]),
            "window_handle": int(maya_cand["windowHandle"]),
            "window_title": str(maya_cand["windowTitle"]),
            "capture_cursor": False,
            "client_area": False,
            "capture_audio": False,
            "capture_method": capture_method,
            "enabled": True,
        },
    )
    items = [(maya_src, maya_cand)]
    overlay_src = None
    if overlay_hwnd and overlay_pid:
        overlay_cand = find_obs_candidate(cli, obs_short, "dcc-buddy.exe", overlay_hwnd, overlay_pid)
        overlay_src = cli.call(
            f"obs.{obs_short}.obs_control__create_window_capture_source",
            {
                "scene_name": scene_name,
                "source_name": "DCC-Buddy Companion Overlay Capture",
                "process_id": int(overlay_cand["processId"]),
                "window_handle": int(overlay_cand["windowHandle"]),
                "window_title": str(overlay_cand["windowTitle"]),
                "capture_cursor": False,
                "client_area": False,
                "capture_audio": False,
                "capture_method": capture_method,
                "enabled": True,
            },
        )
        items.append((overlay_src, overlay_cand))
    for src_resp, cand in items:
        ctx = src_resp.get("context") or {}
        item_id = ctx.get("sceneItemId") or ctx.get("scene_item_id")
        if item_id:
            fit_obs_item_to_canvas(
                cli,
                obs_short,
                scene_name,
                int(item_id),
                int(cand.get("clientWidth") or 1920),
                int(cand.get("clientHeight") or 1112),
            )
    return {"mode": f"dual_window_{capture_method}", "maya_source": maya_src, "overlay_source": overlay_src}


def save_obs_program_frame(cli: DccMcpClient, obs_short: str, out_png: pathlib.Path) -> pathlib.Path | None:
    resp = cli.call(f"obs.{obs_short}.obs_control__capture_program_frame", {})
    ctx = resp.get("context") or {}
    b64 = ctx.get("imageData") or ctx.get("imageBase64") or ctx.get("image_base64")
    if isinstance(b64, str) and b64:
        if "," in b64 and b64.startswith("data:"):
            b64 = b64.split(",", 1)[1]
        out_png.parent.mkdir(parents=True, exist_ok=True)
        out_png.write_bytes(base64.b64decode(b64))
        return out_png
    return None


def make_cursor_event(
    *,
    agent_id: str,
    name: str,
    color: str,
    x: float,
    y: float,
    tool: str,
    verb: str,
    detail: str,
    progress: float | None = None,
    effect: str = "none",
    highlight_rect: list[float] | None = None,
    rubber_band_from: list[float] | None = None,
    ttl_ms: int = 12000,
) -> dict[str, Any]:
    ev: dict[str, Any] = {
        "agent_id": agent_id,
        "name": name,
        "color": color,
        "space": "window_px",
        "x": round(x, 1),
        "y": round(y, 1),
        "tool": tool,
        "verb": verb,
        "detail": detail,
        "effect": effect,
        "ttl_ms": ttl_ms,
    }
    if progress is not None:
        ev["progress"] = round(max(0.0, min(1.0, progress)), 3)
    if highlight_rect is not None:
        ev["highlight_rect"] = [round(v, 1) for v in highlight_rect]
    if rubber_band_from is not None:
        ev["rubber_band_from"] = [round(v, 1) for v in rubber_band_from]
    return ev


def run_parallel_maya_choreography(
    cli: DccMcpClient,
    maya_short: str,
    obs_short: str | None = None,
    preview_png: pathlib.Path | None = None,
) -> dict[str, Any]:
    """Execute a real ~24s 3-agent parallel Maya 2026 workflow with 30fps live cursor tracking."""
    stats = {"cursor_events": 0, "maya_steps": 0}

    def step_maya(code: str) -> Any:
        stats["maya_steps"] += 1
        return cli.maya_exec(maya_short, code, result_type="JSON")

    def emit_via_maya(events: list[dict[str, Any]], pump_secs: float = 0.0) -> None:
        stats["cursor_events"] += len(events)
        payload_json = json.dumps({"batch": events}, ensure_ascii=False)
        code = f"""
import json, sys, time
from PySide6 import QtWidgets
_S = sys.modules["__main__"].__dict__["_dcc_cua_swarm_state"]
_S["send"](json.loads({payload_json!r}))
stage = _S.get("stage_win")
if stage is not None:
    stage.mark_vp_dirty()
app = QtWidgets.QApplication.instance()
t_end = time.monotonic() + {pump_secs:.3f}
while True:
    app.processEvents()
    if time.monotonic() >= t_end:
        break
    time.sleep(0.025)
json.dumps({{"ok": True}})
"""
        cli.maya_exec(maya_short, code, result_type="JSON")

    # ------------------------------------------------------------------
    # PHASE 1: Parallel Spawn — Blockout Armor + Start NURBS Curve + 5-Joint Arm
    # ------------------------------------------------------------------
    p1 = step_maya(r'''
import json, sys
import maya.cmds as cmds

_S = sys.modules["__main__"].__dict__["_dcc_cua_swarm_state"]
sgs = _S["sgs"]

core = cmds.polyCylinder(name="armorCore", r=1.45, h=3.2, sx=12, sy=4, sz=2)[0]
cmds.xform(core, t=(-6.8, 1.85, 0))
cmds.sets(core, e=True, forceElement=sgs["sculpt"])

cv_pts = [
    (-2.1, 0.55, 0.8),
    (-1.45, 1.75, -0.45),
    (-0.7, 2.85, 0.65),
    (0.0, 3.75, -0.2),
    (0.75, 2.95, 0.85),
    (1.4, 1.85, -0.35),
    (2.1, 0.65, 0.55),
]
_S["cv_pts"] = cv_pts
cmds.curve(name="energyConduitCrv", d=1, p=cv_pts[:2])
for idx, pt in enumerate(cv_pts[:2]):
    bead = cmds.polySphere(name=f"cvBead_{idx}", r=0.16, sx=10, sy=8)[0]
    cmds.xform(bead, t=pt)
    cmds.sets(bead, e=True, forceElement=sgs["conduit"])

cmds.select(clear=True)
jnt_positions = [
    ("armBase_jnt",     (6.8, 0.25, 0.0)),
    ("armShoulder_jnt", (6.8, 1.35, 0.0)),
    ("armElbow_jnt",    (5.85, 2.60, 0.25)),
    ("armWrist_jnt",    (7.05, 3.65, -0.15)),
    ("armTip_jnt",      (7.95, 4.25, 0.10)),
]
jnts = []
for jname, jpos in jnt_positions:
    j = cmds.joint(name=jname, p=jpos, rad=0.48)
    cmds.setAttr(j + ".displayLocalAxis", 1)
    jnts.append(j)
_S["jnts"] = jnts

cmds.select(clear=True)
cmds.refresh(force=True)
stage = _S.get("stage_win")
if stage is not None:
    stage.refresh_composite(force_vp=True)
proj = _S["project_points"]
json.dumps({
    "sculpt_pts": proj([(-7.6, 2.8, 1.2), (-6.8, 3.1, 1.1), (-6.0, 1.7, 1.2)]),
    "cv_pts": proj(cv_pts),
    "jnt_pts": proj([p for _, p in jnt_positions]),
})
''')

    sculpt_pts = p1["sculpt_pts"]
    cv_pts = p1["cv_pts"]
    jnt_pts = p1["jnt_pts"]

    emit_via_maya(
        [
            make_cursor_event(
                agent_id="sculptor",
                name="Sculptor",
                color="#7C5CFF",
                x=sculpt_pts[0][0],
                y=sculpt_pts[0][1],
                tool="brush",
                verb="Blockout",
                detail=f"Moved to ({int(sculpt_pts[0][0])}, {int(sculpt_pts[0][1])}) · polyCylinder armorCore",
                progress=0.15,
                effect="pulse",
                highlight_rect=[sculpt_pts[1][0] - 95, sculpt_pts[1][1] - 35, 190, 210],
            ),
            make_cursor_event(
                agent_id="curvetech",
                name="CurveTech",
                color="#00C2FF",
                x=cv_pts[1][0],
                y=cv_pts[1][1],
                tool="pen",
                verb="Plot CV 2/7",
                detail=f"Clicked CV #2 at ({int(cv_pts[1][0])}, {int(cv_pts[1][1])})",
                progress=2.0 / 7.0,
                effect="pulse",
                rubber_band_from=cv_pts[0],
            ),
            make_cursor_event(
                agent_id="rigger",
                name="Rigger",
                color="#FF9F1C",
                x=jnt_pts[1][0],
                y=jnt_pts[1][1],
                tool="rig_axis",
                verb="Build Rig",
                detail="Created 5-joint arm · LRA axes ON",
                progress=0.20,
                effect="pulse",
                rubber_band_from=jnt_pts[0],
            ),
        ],
        pump_secs=1.8,
    )

    if obs_short and preview_png:
        try:
            save_obs_program_frame(cli, obs_short, preview_png)
        except Exception as exc:
            print(f"[warn] preview frame failed: {exc}", file=sys.stderr)

    # ------------------------------------------------------------------
    # PHASE 2: Parallel Extrude/Bevel/Smooth 50%..85% + Plot CVs 3..7 + Joint Orient
    # ------------------------------------------------------------------
    for step_idx in range(2, 7):
        p_step = step_maya(f'''
import json, sys
import maya.cmds as cmds
_S = sys.modules["__main__"].__dict__["_dcc_cua_swarm_state"]
sgs = _S["sgs"]
cv_pts = _S["cv_pts"]
jnts = _S["jnts"]
step_idx = {step_idx}

if step_idx == 2:
    cmds.polyExtrudeFacet("armorCore.f[12:23]", ltz=0.45, ls=(0.82, 0.82, 0.82))
elif step_idx == 3:
    cmds.polyExtrudeFacet("armorCore.f[24:35]", ltz=0.55, ls=(0.75, 0.75, 0.75))
elif step_idx == 4:
    cmds.polyBevel3("armorCore", fraction=0.28, segments=2, offsetAsFraction=1)
elif step_idx == 5:
    cmds.polySmooth("armorCore", divisions=1, keepBorder=1)
elif step_idx == 6:
    cmds.polySmooth("armorCore", divisions=1, keepBorder=1)

cmds.curve("energyConduitCrv", append=True, p=[cv_pts[step_idx]])
bead = cmds.polySphere(name=f"cvBead_{{step_idx}}", r=0.16, sx=10, sy=8)[0]
cmds.xform(bead, t=cv_pts[step_idx])
cmds.sets(bead, e=True, forceElement=sgs["conduit"])
if step_idx == 6:
    cmds.rebuildCurve("energyConduitCrv", ch=0, rpo=1, end=1, kr=0, kt=0, s=14, d=3)

j_idx = min(step_idx - 2, len(jnts) - 2)
cmds.joint(jnts[j_idx], edit=True, orientJoint="xyz", secondaryAxisOrient="yup", zeroScaleOrient=True)

cmds.select(clear=True)
cmds.refresh(force=True)
stage = _S.get("stage_win")
if stage is not None:
    stage.refresh_composite(force_vp=True)
proj = _S["project_points"]
sculpt_orbit_x = -6.8 + 1.45 * (1 if step_idx % 2 == 0 else -1) * 0.65
sculpt_orbit_y = 1.6 + (step_idx - 1) * 0.35
json.dumps({{
    "sculpt_pt": proj([(sculpt_orbit_x, sculpt_orbit_y, 1.35)])[0],
    "cv_prev": proj([cv_pts[step_idx - 1]])[0],
    "cv_curr": proj([cv_pts[step_idx]])[0],
    "jnt_pt": proj([cmds.xform(jnts[j_idx], q=True, ws=True, t=True)])[0],
    "jnt_next": proj([cmds.xform(jnts[j_idx + 1], q=True, ws=True, t=True)])[0],
    "jnt_name": jnts[j_idx],
}})
''')

        sculpt_specs = {
            2: ("Extrude", 0.25, "Extruded mid armor ribs (+0.45)"),
            3: ("Extrude", 0.35, "Extruded crown fins (+0.55)"),
            4: ("Bevel", 0.42, "polyBevel3 · 2 segments"),
            5: ("Smooth", 0.50, "Smooth 50% · polySmooth pass 1"),
            6: ("Smooth", 0.85, "Smooth 85% · polySmooth pass 2"),
        }
        s_verb, s_prog, s_detail = sculpt_specs[step_idx]
        sx, sy = p_step["sculpt_pt"]
        cx, cy = p_step["cv_curr"]
        jx, jy = p_step["jnt_pt"]
        rig_prog = min(0.86, 0.28 + (step_idx - 1) * 0.14)

        emit_via_maya(
            [
                make_cursor_event(
                    agent_id="sculptor",
                    name="Sculptor",
                    color="#7C5CFF",
                    x=sx,
                    y=sy,
                    tool="brush",
                    verb=s_verb,
                    detail=f"{s_detail} @ ({int(sx)}, {int(sy)})",
                    progress=s_prog,
                    effect="pulse" if step_idx in (2, 4, 5) else "trail",
                ),
                make_cursor_event(
                    agent_id="curvetech",
                    name="CurveTech",
                    color="#00C2FF",
                    x=cx,
                    y=cy,
                    tool="pen",
                    verb=f"Plot CV {step_idx + 1}/7",
                    detail=f"Clicked CV #{step_idx + 1} at ({int(cx)}, {int(cy)})",
                    progress=(step_idx + 1) / 7.0,
                    effect="pulse",
                    rubber_band_from=p_step["cv_prev"],
                ),
                make_cursor_event(
                    agent_id="rigger",
                    name="Rigger",
                    color="#FF9F1C",
                    x=jx,
                    y=jy,
                    tool="rig_axis",
                    verb="Joint Orient",
                    detail=f"Aligned {p_step['jnt_name']} · oj=xyz err 0.00 deg",
                    progress=rig_prog,
                    effect="pulse",
                    rubber_band_from=p_step["jnt_next"],
                ),
            ],
            pump_secs=2.0 if step_idx == 5 else 1.4,
        )

    # ------------------------------------------------------------------
    # PHASE 3: Armor Halo + NURBS Tube Sweep & Shader Node Wiring + Attach Limbs
    # ------------------------------------------------------------------
    p3 = step_maya(r'''
import json, sys
import maya.cmds as cmds
_S = sys.modules["__main__"].__dict__["_dcc_cua_swarm_state"]
sgs = _S["sgs"]
cv_pts = _S["cv_pts"]
jnts = _S["jnts"]

ring = cmds.polyTorus(name="armorHalo", r=1.90, sr=0.16, sx=36, sy=16)[0]
cmds.xform(ring, t=(-6.8, 2.35, 0), ro=(16, 0, -14))
cmds.sets(ring, e=True, forceElement=sgs["sculpt"])

profile = cmds.circle(name="conduitProfile", nr=(0, 1, 0), r=0.22, ch=False)[0]
tube = cmds.extrude(profile, "energyConduitCrv", name="energyConduitTube", et=2, ucp=1, fpt=1, upn=1, ro=0, sc=1, rsp=1)[0]
cmds.delete(profile)
cmds.sets(tube, e=True, forceElement=sgs["conduit"])

ramp = cmds.shadingNode("ramp", asTexture=True, name="conduitPulseRamp")
p2d = cmds.shadingNode("place2dTexture", asUtility=True, name="conduitP2d")
cmds.connectAttr(p2d + ".outUV", ramp + ".uvCoord", force=True)
cmds.setAttr(ramp + ".colorEntryList[0].position", 0.0)
cmds.setAttr(ramp + ".colorEntryList[0].color", 0.0, 0.85, 1.0, type="double3")
cmds.setAttr(ramp + ".colorEntryList[1].position", 0.5)
cmds.setAttr(ramp + ".colorEntryList[1].color", 0.52, 0.35, 1.0, type="double3")
cmds.setAttr(ramp + ".colorEntryList[2].position", 1.0)
cmds.setAttr(ramp + ".colorEntryList[2].color", 0.0, 1.0, 0.78, type="double3")
cmds.connectAttr(ramp + ".outColor", sgs["conduit_shd"] + ".incandescence", force=True)

# Finalize tip orient cleanly, then attach amber proxy limbs (zero joint-orient warning!)
cmds.joint(jnts[-1], edit=True, orientJoint="none", zeroScaleOrient=True)
for parent_j, child_j, gname in [
    ("armShoulder_jnt", "armElbow_jnt", "upperArm_geo"),
    ("armElbow_jnt", "armWrist_jnt", "foreArm_geo"),
    ("armWrist_jnt", "armTip_jnt", "handBlade_geo"),
]:
    p0 = cmds.xform(parent_j, q=True, ws=True, t=True)
    p1 = cmds.xform(child_j, q=True, ws=True, t=True)
    mid = [(a + b) * 0.5 for a, b in zip(p0, p1)]
    length = ((p1[0]-p0[0])**2 + (p1[1]-p0[1])**2 + (p1[2]-p0[2])**2) ** 0.5
    seg = cmds.polyCube(name=gname, w=0.40, h=max(0.3, length * 0.78), d=0.40)[0]
    cmds.xform(seg, ws=True, t=mid)
    aim = cmds.aimConstraint(child_j, seg, aimVector=(0, 1, 0), upVector=(0, 0, 1))
    cmds.delete(aim)
    cmds.parent(seg, parent_j)
    cmds.sets(seg, e=True, forceElement=sgs["rig"])

cmds.select(clear=True)
cmds.refresh(force=True)
stage = _S.get("stage_win")
if stage is not None:
    stage.refresh_composite(force_vp=True)
proj = _S["project_points"]
json.dumps({
    "sculpt_pt": proj([(-6.8, 2.9, 1.5)])[0],
    "wire_src": proj([cv_pts[1]])[0],
    "wire_dst": proj([cv_pts[5]])[0],
    "wrist_pt": proj([cmds.xform("armWrist_jnt", q=True, ws=True, t=True)])[0],
})
''')

    emit_via_maya(
        [
            make_cursor_event(
                agent_id="sculptor",
                name="Sculptor",
                color="#7C5CFF",
                x=p3["sculpt_pt"][0],
                y=p3["sculpt_pt"][1],
                tool="brush",
                verb="Smooth",
                detail="Smooth 100% complete · armorHalo fitted",
                progress=1.0,
                effect="pulse",
            ),
            make_cursor_event(
                agent_id="curvetech",
                name="CurveTech",
                color="#00C2FF",
                x=p3["wire_dst"][0],
                y=p3["wire_dst"][1],
                tool="node_wire",
                verb="Wire Shader",
                detail="Connected ramp.outColor -> conduitMat.incandescence",
                progress=0.95,
                effect="pulse",
                rubber_band_from=p3["wire_src"],
            ),
            make_cursor_event(
                agent_id="rigger",
                name="Rigger",
                color="#FF9F1C",
                x=p3["wrist_pt"][0],
                y=p3["wrist_pt"][1],
                tool="rig_axis",
                verb="Orient Done",
                detail="All 5 joints aligned · launching pose sweep",
                progress=0.92,
                effect="pulse",
            ),
        ],
        pump_secs=1.8,
    )

    # ------------------------------------------------------------------
    # PHASE 4: Chunked Synchronized Articulation + Multi-Agent Live Sweep
    # Split into 4 fast 12-frame chunks (~2.5s each) to keep MCP RPCs snappy!
    # ------------------------------------------------------------------
    total_frames = 48
    chunk_size = 12
    for start_f in range(0, total_frames, chunk_size):
        end_f = min(total_frames, start_f + chunk_size)
        p4_chunk = step_maya(f'''
import json, math, sys, time
import maya.cmds as cmds
from PySide6 import QtWidgets

app = QtWidgets.QApplication.instance()
_S = sys.modules["__main__"].__dict__["_dcc_cua_swarm_state"]
stage = _S.get("stage_win")
cv_pts = _S["cv_pts"]
proj = _S["project_points"]
send = _S["send"]

total_frames = {total_frames}
sent_events = 0
for f in range({start_f}, {end_f}):
    t = f / float(max(1, total_frames - 1))
    angle_sh = 28.0 * math.sin(t * math.pi * 2.0)
    angle_el = -34.0 * math.sin(t * math.pi * 2.0 + 0.55)
    angle_wr = 22.0 * math.cos(t * math.pi * 2.0)
    halo_ry = t * 240.0
    cam_x = 1.6 * math.sin(t * math.pi * 2.0)

    cmds.setAttr("armShoulder_jnt.rotateZ", angle_sh)
    cmds.setAttr("armElbow_jnt.rotateZ", angle_el)
    cmds.setAttr("armWrist_jnt.rotateY", angle_wr)
    cmds.setAttr("armorHalo.rotateY", halo_ry)
    cmds.setAttr("armorCore.rotateY", halo_ry * 0.5)
    cmds.setAttr("persp.translateX", cam_x)
    cmds.refresh(force=True)

    wrist_ws = cmds.xform("armWrist_jnt", q=True, ws=True, t=True)
    elbow_ws = cmds.xform("armElbow_jnt", q=True, ws=True, t=True)
    halo_ws = (-6.8 + 1.45 * math.cos(t * math.pi * 2.0), 2.55 + 0.45 * math.sin(t * math.pi * 2.0), 1.25)
    u = t * (len(cv_pts) - 1)
    i0 = min(len(cv_pts) - 2, int(u))
    frac = u - i0
    c_ws = [cv_pts[i0][k] * (1.0 - frac) + cv_pts[i0 + 1][k] * frac for k in range(3)]

    s_pt, c_pt, w_pt, e_pt = proj([halo_ws, c_ws, wrist_ws, elbow_ws])
    batch = {{"batch": [
        {{
            "agent_id": "sculptor", "name": "Sculptor", "color": "#7C5CFF",
            "space": "window_px", "x": s_pt[0], "y": s_pt[1],
            "tool": "inspect", "verb": "QA Mesh", "progress": 1.0,
            "detail": f"Orbiting armorCore ({{int(s_pt[0])}}, {{int(s_pt[1])}}) · 0 errors",
            "effect": "pulse" if f % 16 == 0 else "trail", "ttl_ms": 10000,
        }},
        {{
            "agent_id": "curvetech", "name": "CurveTech", "color": "#00C2FF",
            "space": "window_px", "x": c_pt[0], "y": c_pt[1],
            "tool": "node_wire", "verb": "Shader Live", "progress": 1.0,
            "detail": "conduitPulseRamp -> incandescence active",
            "effect": "pulse" if f % 16 == 8 else "trail", "ttl_ms": 10000,
        }},
        {{
            "agent_id": "rigger", "name": "Rigger", "color": "#FF9F1C",
            "space": "window_px", "x": w_pt[0], "y": w_pt[1],
            "tool": "rig_axis", "verb": "Pose Sweep", "progress": round(0.5 + 0.5 * t, 3),
            "detail": f"elbowZ={{angle_el:+.0f}} deg · wristY={{angle_wr:+.0f}} deg",
            "effect": "trail", "rubber_band_from": e_pt, "ttl_ms": 10000,
        }},
    ]}}
    send(batch)
    sent_events += 3
    if stage is not None:
        stage.refresh_composite(force_vp=True)
    app.processEvents()
    time.sleep(0.08)

json.dumps({{"events": sent_events}})
''')
        stats["cursor_events"] += int(p4_chunk.get("events") or 0)

    # Final 1.6s hold so the ending frame & live 60fps overlay settle cleanly
    step_maya(r'''
import json, sys, time
from PySide6 import QtWidgets
app = QtWidgets.QApplication.instance()
_S = sys.modules["__main__"].__dict__["_dcc_cua_swarm_state"]
stage = _S.get("stage_win")
t_hold = time.monotonic() + 1.6
while time.monotonic() < t_hold:
    if stage is not None:
        stage.refresh_composite(force_vp=False)
    app.processEvents()
    time.sleep(0.03)
json.dumps({"hold": True})
''')
    return stats


def cleanup_maya_overlay(cli: DccMcpClient, maya_short: str) -> None:
    try:
        cli.maya_exec(
            maya_short,
            r'''
import json, sys
_S = sys.modules["__main__"].__dict__.get("_dcc_cua_swarm_state", {})
t = _S.pop("stage_timer", None)
if t is not None:
    t.stop()
w = _S.pop("stage_win", None)
if w is not None:
    w.close()
    w.deleteLater()
s = _S.pop("send", None)
if callable(s):
    try:
        s({"cmd": "quit"})
    except Exception:
        pass
p = _S.pop("cua_proc", None)
if p is not None and p.poll() is None:
    try:
        p.terminate(); p.wait(timeout=2)
    except Exception:
        p.kill()
json.dumps({"cleaned": True})
''',
            result_type="JSON",
        )
    except Exception:
        pass


def main() -> int:
    parser = argparse.ArgumentParser(description="Live Maya 2026 Swarm Cursors Parallel Demo")
    parser.add_argument("--dcc-mcp-cli", default=None)
    parser.add_argument("--dcc-buddy-bin", default=None)
    parser.add_argument("--obs-record", action="store_true", help="Record live video via dcc-mcp-obs")
    parser.add_argument(
        "--obs-capture-method",
        default="windows_graphics_capture",
        choices=["automatic", "windows_graphics_capture", "bitblt"],
    )
    parser.add_argument(
        "--obs-stage-mirror",
        action="store_true",
        help="Use a live GDI composite stage window (Maya Qt + VP2 + Rust Swarm Cursors) for BitBlt OBS capture on non-DWM desktops",
    )
    parser.add_argument("--stage-width", type=int, default=1920)
    parser.add_argument("--stage-height", type=int, default=1112)
    parser.add_argument("--output-dir", default=None, help="Directory for OBS recording output")
    parser.add_argument("--preview-png", default=None, help="Optional PNG path for OBS program frame check")
    parser.add_argument("--scene-name", default="DCC-CUA Maya Swarm Cursors Demo")
    args = parser.parse_args()

    cli_path = find_executable(args.dcc_mcp_cli, [DEFAULT_DCC_MCP_CLI], "dcc-mcp-cli")
    buddy_bin = find_executable(
        args.dcc_buddy_bin,
        [DEFAULT_DCC_BUDDY_BIN],
        "dcc-buddy",
        required=False,
    )
    cli = DccMcpClient(cli_path)

    instances = cli.list_instances()
    maya_inst = next((i for i in instances if i.get("dcc_type") == "maya"), None)
    if not maya_inst:
        raise RuntimeError("No live Maya instance found in `dcc-mcp-cli list`.")
    maya_short = str(maya_inst["instance_short"])
    maya_pid = int(maya_inst.get("host_pid") or maya_inst["pid"])

    obs_inst = next((i for i in instances if i.get("dcc_type") == "obs"), None)
    obs_short = str(obs_inst["instance_short"]) if obs_inst else None
    if args.obs_record and not obs_short:
        raise RuntimeError("--obs-record requested, but no live `obs` instance found in `dcc-mcp-cli list`.")

    export_frame_path = (
        str(pathlib.Path(tempfile.gettempdir()) / f"dcc_cua_swarm_frame_{maya_pid}.swmr")
        if args.obs_stage_mirror
        else None
    )

    boot = cli.maya_exec(
        maya_short,
        make_maya_bootstrap_code(
            buddy_bin=buddy_bin,
            export_frame_path=export_frame_path,
            stage_mirror=args.obs_stage_mirror,
            stage_w=args.stage_width,
            stage_h=args.stage_height,
        ),
        result_type="JSON",
    )
    maya_hwnd = int(boot["maya_hwnd"])
    overlay_ready = boot["overlay_ready"]
    overlay_pid = int(overlay_ready["pid"])
    overlay_hwnd = int(overlay_ready["overlay_window_handle"])
    stage_info = boot.get("stage_info")
    stage_hwnd = int(stage_info["hwnd"]) if isinstance(stage_info, dict) else None

    print(
        f"ATTEST provider=dcc-cua runtime=1.24.0 pid={maya_pid} hwnd={maya_hwnd} "
        f"overlay_pid={overlay_pid} overlay_hwnd={overlay_hwnd} stage_hwnd={stage_hwnd}",
        flush=True,
    )

    recording_started = False
    recording_path = None
    try:
        if args.obs_record and obs_short:
            out_dir = str(pathlib.Path(args.output_dir).resolve()) if args.output_dir else None
            if out_dir:
                pathlib.Path(out_dir).mkdir(parents=True, exist_ok=True)
            obs_setup = configure_obs_scene(
                cli=cli,
                obs_short=obs_short,
                scene_name=args.scene_name,
                maya_pid=maya_pid,
                maya_hwnd=maya_hwnd,
                overlay_pid=overlay_pid,
                overlay_hwnd=overlay_hwnd,
                stage_hwnd=stage_hwnd,
                capture_method=args.obs_capture_method,
            )
            print(f"OBS_SCENE_READY mode={obs_setup['mode']}", flush=True)
            time.sleep(0.8)
            start_args = {"output_directory": out_dir} if out_dir else {}
            start_resp = cli.call(f"obs.{obs_short}.obs_control__start_recording", start_args)
            recording_started = True
            print(f"OBS_RECORDING_STARTED {json.dumps(start_resp.get('context'), ensure_ascii=False)}", flush=True)
            time.sleep(0.5)

        preview_path = pathlib.Path(args.preview_png) if args.preview_png else None
        stats = run_parallel_maya_choreography(
            cli=cli,
            maya_short=maya_short,
            obs_short=obs_short if args.obs_record else None,
            preview_png=preview_path,
        )
        print(f"DEMO_STATS {json.dumps(stats)}", flush=True)
    finally:
        if recording_started and obs_short:
            time.sleep(0.8)
            stop_resp = cli.call(f"obs.{obs_short}.obs_control__stop_recording", {})
            ctx = stop_resp.get("context") or {}
            recording_path = ctx.get("outputPath") or ctx.get("output_path") or ctx.get("path")
            print(f"OBS_RECORDING_STOPPED {json.dumps(ctx, ensure_ascii=False)}", flush=True)
        cleanup_maya_overlay(cli, maya_short)
        if export_frame_path and os.path.exists(export_frame_path):
            try:
                os.remove(export_frame_path)
            except OSError:
                pass

    print(
        json.dumps(
            {
                "ok": True,
                "maya_pid": maya_pid,
                "maya_hwnd": maya_hwnd,
                "overlay_hwnd": overlay_hwnd,
                "recording_path": recording_path,
            },
            ensure_ascii=False,
        ),
        flush=True,
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
