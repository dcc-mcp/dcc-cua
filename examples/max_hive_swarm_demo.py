#!/usr/bin/env python3
"""3ds Max 2024 / 2027 — Voxy Swarm Parametric Spire & Live Modifier-Stack Showcase.

Upgraded to DCC-MCP's exclusive default mascot **B · Voxy** (`--cursor-style voxy`,
configurable via `--skin`), featuring:
  - Live 3ds Max Modifier Stack animation (`Twist 10°->82°`, `Chamfer`, `Shell`,
    `TurboSmooth SubD 0->2`, `Sweep` glowing cyan skybridges) + smooth camera orbit.
  - Maximized Nitrous viewport + live Command Panel Modify stack visible on the right.
  - Mother Voxy peeling off the top viewport bar -> splitting via `parent_id` into
    4 Specialist Mini-Voxys (`Voxy-Twist`, `Voxy-Smooth`, `Voxy-Bevel`, `Voxy-Sweep`)
    projecting live 3D coordinates via `rt.gw.wTransPoint` with live DCC Signal Slots!
  - Built-in `--obs-record` via `scripts/voxy_obs_stage.py` + `dcc-mcp-obs`, runnable
    either directly via `3dsmax.exe -U PythonHost <script>` (`--launch-direct`) or
    via `dcc-mcp-cli` against a live 3ds Max session!
"""

from __future__ import annotations

import argparse
import json
import os
import pathlib
import shutil
import subprocess
import sys
import tempfile
from typing import Any

REPO_ROOT = pathlib.Path(__file__).resolve().parents[1]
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
DEFAULT_MAX_EXE = os.environ.get("MAX_EXE", r"C:\Program Files\Autodesk\3ds Max 2024\3dsmax.exe")
DEFAULT_HOST_PY = os.environ.get("DCC_CUA_HOST_PYTHON", sys.executable)
STAGE_SCRIPT = str(REPO_ROOT / "scripts" / "voxy_obs_stage.py")

MAX_BUILD_AND_SWARM_CODE = r'''
import ctypes, json, math, os, pathlib, shutil, subprocess, tempfile, time
import pymxs
rt = pymxs.runtime

_CFG = json.loads(__CFG_JSON__)
t0 = time.perf_counter()


def _run_cli_file(cli_bin, args, timeout=30.0):
    out_tf = tempfile.NamedTemporaryFile(mode="w+b", prefix="dcc_mx_o_", delete=False)
    err_tf = tempfile.NamedTemporaryFile(mode="w+b", prefix="dcc_mx_e_", delete=False)
    op, ep = out_tf.name, err_tf.name
    try:
        with out_tf, err_tf:
            p = subprocess.run([cli_bin, "--transport", "rest", *args], stdin=subprocess.DEVNULL, stdout=out_tf, stderr=err_tf, timeout=timeout)
        return p.returncode, pathlib.Path(op).read_text(encoding="utf-8", errors="replace"), pathlib.Path(ep).read_text(encoding="utf-8", errors="replace")
    finally:
        for f in (op, ep):
            try: os.remove(f)
            except OSError: pass


def _obs_call(cli_bin, slug, payload):
    rc, out, err = _run_cli_file(cli_bin, ["call", slug, "--json", json.dumps(payload, ensure_ascii=False)])
    if rc != 0:
        raise RuntimeError(f"OBS call {slug} failed: {out}\n{err}")
    d = json.loads(out.strip())
    return d.get("output") if isinstance(d, dict) and isinstance(d.get("output"), dict) else d


def _find_obs_short(cli_bin):
    es = os.environ.get("VOXY_OBS_SHORT", "").strip()
    if es:
        return es
    rc, out, _ = _run_cli_file(cli_bin, ["list"], timeout=15.0)
    d = json.loads(out.strip())
    insts = d if isinstance(d, list) else d.get("instances", [])
    obs = next((i for i in insts if i.get("dcc_type") == "obs" and i.get("status") == "available"), None)
    if not obs:
        raise RuntimeError("No available OBS instance")
    return str(obs["instance_short"])


# Position 3ds Max cleanly at 1920x1080 & switch to clean single-viewport layout
hwnd = int(rt.windows.getMAXHWND())
if os.name == "nt" and hwnd:
    u32 = ctypes.windll.user32
    u32.ShowWindow(hwnd, 9)
    u32.MoveWindow(hwnd, 20, 20, int(_CFG["width"]), int(_CFG["height"]), True)

with pymxs.undo(False), pymxs.redraw(False):
    rt.resetMaxFile(rt.Name("noPrompt"))
    try:
        rt.viewport.setLayout(rt.Name("layout_1"))
        rt.viewport.setGridVisibility(1, False)
    except Exception:
        pass

    rt.backgroundColor = rt.Color(10, 18, 32)
    rt.ambientColor = rt.Color(26, 38, 56)

    mat_deck = rt.PhysicalMaterial(name="DeckTitanium", Base_Color=rt.Color(28, 40, 62), metalness=0.80, roughness=0.30)
    mat_cobalt = rt.PhysicalMaterial(name="VoxySpireCobalt", Base_Color=rt.Color(18, 128, 224), metalness=0.78, roughness=0.20, emit_color=rt.Color(22, 185, 230), emission=0.45)
    mat_cyan = rt.PhysicalMaterial(name="VoxyCyanGlow", Base_Color=rt.Color(22, 198, 240), metalness=0.35, roughness=0.14, emit_color=rt.Color(22, 215, 255), emission=1.65)
    mat_amber = rt.PhysicalMaterial(name="HangarAmber", Base_Color=rt.Color(245, 158, 11), metalness=0.75, roughness=0.24, emit_color=rt.Color(245, 165, 24), emission=0.55)
    mat_teal = rt.PhysicalMaterial(name="RingTeal", Base_Color=rt.Color(20, 156, 156), metalness=0.68, roughness=0.22, emit_color=rt.Color(52, 211, 153), emission=0.65)

    # 0. Hexagonal Platform Deck + Glowing Cyan Rim
    deck = rt.Cylinder(name="OrbitalDeck", radius=115.0, height=7.0, sides=48, pos=rt.Point3(0, 0, -7.0))
    deck.material = mat_deck
    deck_rim = rt.Torus(name="DeckCyanRim", radius1=114.0, radius2=2.0, segs=64, sides=16, pos=rt.Point3(0, 0, 0.5))
    deck_rim.material = mat_cyan

    # 1. Parametric Twisted Core Tower (Cylinder -> Twist -> Chamfer -> TurboSmooth!)
    tower = rt.Cylinder(name="VoxyParametricSpire", radius=26.0, height=136.0, heightsegs=24, sides=12, pos=rt.Point3(0, 0, 0))
    tower.material = mat_cobalt
    twist = rt.Twist(angle=12.0, bias=0.0)
    chamfer = rt.Chamfer(amount=0.5, segments=2)
    tsmooth = rt.TurboSmooth(iterations=0)
    rt.addModifier(tower, twist)
    rt.addModifier(tower, chamfer)
    rt.addModifier(tower, tsmooth)

    # 2. 4 Concentric Parametric Facade Louver Rings (Shell)
    rings = []
    for idx, z_h in enumerate([24.0, 54.0, 84.0, 114.0]):
        r = rt.Tube(name=f"FacadeRing_{idx}", radius1=36.0 - idx * 3.0, radius2=30.0 - idx * 3.0, height=6.5, sides=40, pos=rt.Point3(0, 0, z_h))
        r.material = mat_cyan if idx % 2 == 0 else mat_teal
        rt.addModifier(r, rt.Shell(innerAmount=1.4, outerAmount=1.4))
        rings.append(r)

    # 3. 4 Surrounding Mech Hangar Bays + Swept Glowing Cyan Skybridge Splines
    bay_anchors = []
    for i in range(4):
        ang = i * (math.pi * 0.5) + math.pi * 0.25
        bx, by = 78.0 * math.cos(ang), 78.0 * math.sin(ang)
        bay_anchors.append((bx, by, 28.0))
        bay = rt.Box(name=f"MechHangar_{i}", length=30.0, width=30.0, height=36.0, pos=rt.Point3(bx, by, 0))
        bay.material = mat_amber if i % 2 == 0 else mat_cobalt
        rt.addModifier(bay, rt.Chamfer(amount=1.8, segments=2))

        sp = rt.SplineShape(name=f"SkyBridgeSpline_{i}")
        s_idx = rt.addNewSpline(sp)
        rt.addKnot(sp, s_idx, rt.Name("smooth"), rt.Name("curve"), rt.Point3(bx * 0.82, by * 0.82, 32.0))
        rt.addKnot(sp, s_idx, rt.Name("smooth"), rt.Name("curve"), rt.Point3(bx * 0.46, by * 0.46, 66.0))
        rt.addKnot(sp, s_idx, rt.Name("smooth"), rt.Name("curve"), rt.Point3(bx * 0.22, by * 0.22, 50.0))
        rt.updateShape(sp)
        sp.material = mat_cyan
        sw = rt.Sweep()
        sw.CurrentBuiltInShape = 2
        rt.addModifier(sp, sw)

    # 4. Studio Target Camera + 3-Point Neon Studio Lighting
    cam_target = rt.Targetobject(pos=rt.Point3(0, 0, 62))
    cam = rt.Targetcamera(name="VoxyCam", pos=rt.Point3(0, -320, 178), target=cam_target, fov=42.0)
    rt.viewport.setCamera(cam)
    rt.OmniLight(name="KeyLight", pos=rt.Point3(165, -185, 240), rgb=rt.Color(255, 248, 236))
    rt.OmniLight(name="CyanFill", pos=rt.Point3(-195, -120, 145), rgb=rt.Color(32, 205, 255))
    rt.OmniLight(name="CobaltRim", pos=rt.Point3(0, 210, 185), rgb=rt.Color(85, 155, 255))

    # Select VoxyParametricSpire
    rt.select(tower)

# Switch Nitrous viewport to Smooth Shaded + Edged Faces & open Modify tab so live Modifier Stack shows!
try:
    rt.select(tower)
    rt.setCommandPanelTaskMode(rt.Name("modify"))
except Exception:
    pass
try:
    vps = rt.NitrousGraphicsManager.GetActiveViewportSetting()
    vps.VisualStyleMode = rt.Name("Realistic")
    vps.ShowEdgedFacesEnabled = True
    vps.ShadowsEnabled = True
    vps.AmbientOcclusionEnabled = True
except Exception:
    try:
        rt.viewport.SetRenderLevel(rt.Name("smoothhighlights"))
    except Exception:
        pass
rt.completeRedraw()
build_ms = round((time.perf_counter() - t0) * 1000.0, 1)

# Measure viewport rect inside 3ds Max Qt MainWindow & prepare direct Qt + Nitrous SWMB capture!
vp_off_x, vp_off_y, vp_w, vp_h = 80.0, 145.0, 1380.0, 810.0
mw_qt = None
mw_w, mw_h = float(_CFG["width"]), float(_CFG["height"])
try:
    import qtmax
    from PySide2 import QtCore, QtGui, QtWidgets
    mw_qt = qtmax.GetQMaxMainWindow()
    mw_qt.showNormal()
    mw_qt.setGeometry(20, 20, int(_CFG["width"]), int(_CFG["height"]))
    QtWidgets.QApplication.processEvents()
    mw_w, mw_h = float(max(1, mw_qt.width())), float(max(1, mw_qt.height()))
    vp_w_cur = float(rt.gw.getWinSizeX())
    vp_h_cur = float(rt.gw.getWinSizeY())
    if vp_w_cur > 200 and vp_h_cur > 200:
        vp_w, vp_h = vp_w_cur, vp_h_cur
    # Locate the central viewport container inside 3ds Max Qt window (client-relative coords!)
    best_area = 0
    for w in mw_qt.findChildren(QtWidgets.QWidget):
        if not w.isVisible():
            continue
        ww, wh = float(w.width()), float(w.height())
        if abs(ww - vp_w) < 60 and abs(wh - vp_h) < 60 and ww * wh > best_area:
            pt = w.mapTo(mw_qt, QtCore.QPoint(0, 0))
            vp_off_x, vp_off_y = float(pt.x()), float(pt.y())
            best_area = ww * wh
except Exception as _qexc:
    print(f"[max-showcase] qt probe warn: {_qexc}", flush=True)

rec_path = None
if _CFG["visual_mode"] == "showcase":
    import struct
    print(f"ATTEST provider=dcc-cua runtime=1.24.0 pid={os.getpid()} hwnd={hwnd}", flush=True)
    work_tmp = pathlib.Path(tempfile.mkdtemp(prefix="voxy_max_"))
    export_frame = work_tmp / "voxy_max.swmr"
    bg_swmb = work_tmp / "voxy_max_bg.swmb"
    bg_swmb_tmp = work_tmp / "voxy_max_bg.tmp.swmb"
    vp_bmp_path = str(work_tmp / "max_vp.bmp")
    stop_file = work_tmp / "stage.stop"
    out_dir = pathlib.Path(_CFG["output_dir"]) if _CFG.get("output_dir") else (work_tmp / "recordings")
    out_dir.mkdir(parents=True, exist_ok=True)

    _u32_m = ctypes.windll.user32
    _g32_m = ctypes.windll.gdi32

    def _grab_hwnd_qimage(target_hwnd):
        import ctypes.wintypes as _wt
        rc = _wt.RECT()
        _u32_m.GetWindowRect(target_hwnd, ctypes.byref(rc))
        w, h = rc.right - rc.left, rc.bottom - rc.top
        if w <= 100 or h <= 100:
            return None
        hdc = _u32_m.GetWindowDC(target_hwnd)
        mdc = _g32_m.CreateCompatibleDC(hdc)
        bmi = struct.pack("<IiiHHIIiiII", 40, w, -h, 1, 32, 0, 0, 0, 0, 0, 0)
        bits = ctypes.c_void_p()
        hbmp = _g32_m.CreateDIBSection(mdc, bmi, 0, ctypes.byref(bits), None, 0)
        old = _g32_m.SelectObject(mdc, hbmp)
        ok = _u32_m.PrintWindow(target_hwnd, mdc, 2)
        buf = ctypes.string_at(bits.value, w * h * 4) if ok and bits.value else b""
        _g32_m.SelectObject(mdc, old)
        _g32_m.DeleteObject(hbmp)
        _g32_m.DeleteDC(mdc)
        _u32_m.ReleaseDC(target_hwnd, hdc)
        if not buf:
            return None
        return QtGui.QImage(buf, w, h, w * 4, QtGui.QImage.Format_ARGB32).copy()

    def capture_max_swmb():
        if mw_qt is None:
            return
        try:
            QtWidgets.QApplication.processEvents()
            # Use PrintWindow so Win32 Modify Stack & Rollout child HWNDs render crisply (zero black boxes!)
            pw_img = _grab_hwnd_qimage(int(mw_qt.winId()))
            if pw_img is not None and pw_img.width() >= mw_qt.width():
                # Crop client area from PrintWindow frame
                dpr = float(mw_qt.devicePixelRatioF())
                fg = mw_qt.frameGeometry()
                mtl = mw_qt.mapToGlobal(QtCore.QPoint(0, 0))
                cx0 = max(0, int(round((mtl.x() - fg.x()) * dpr)))
                cy0 = max(0, int(round((mtl.y() - fg.y()) * dpr)))
                cw0 = min(pw_img.width() - cx0, int(round(mw_qt.width() * dpr)))
                ch0 = min(pw_img.height() - cy0, int(round(mw_qt.height() * dpr)))
                chrome_img = pw_img.copy(cx0, cy0, cw0, ch0)
            else:
                chrome_img = mw_qt.grab().toImage().convertToFormat(QtGui.QImage.Format_ARGB32)
            # Sanitize ALL internal studio menus (MotionBlink/LSR/Lightbox/LightAI) & local C:\Users\... path box
            try:
                p_clean = QtGui.QPainter(chrome_img)
                cw_i, ch_i = chrome_img.width(), chrome_img.height()
                p_clean.fillRect(int(cw_i * 0.525), 0, int(cw_i * 0.34), 26, QtGui.QColor(46, 46, 46))
                p_clean.fillRect(int(cw_i * 0.700), 25, int(cw_i * 0.120), 26, QtGui.QColor(56, 56, 56))
                p_clean.end()
            except Exception:
                pass
            # Composite live Nitrous D3D11 viewport directly from rt.gw.getViewportDib()!
            try:
                dib = rt.gw.getViewportDib()
                if dib is not None:
                    dib.filename = vp_bmp_path
                    rt.save(dib, quiet=True)
                    rt.close(dib)
                    vp_img = QtGui.QImage(vp_bmp_path)
                    if not vp_img.isNull():
                        dpr = float(mw_qt.devicePixelRatioF())
                        p = QtGui.QPainter(chrome_img)
                        p.drawImage(
                            QtCore.QRectF(vp_off_x * dpr, vp_off_y * dpr, vp_w * dpr, vp_h * dpr),
                            vp_img,
                        )
                        p.end()
            except Exception as _vpe:
                print(f"[max-showcase] vp dib warn: {_vpe}", flush=True)
            cw, ch = chrome_img.width(), chrome_img.height()
            if cw > 0 and ch > 0:
                ptr = chrome_img.constBits()
                raw_bytes = bytes(ptr[: cw * ch * 4]) if not isinstance(ptr, memoryview) else ptr.tobytes()[: cw * ch * 4]
                with open(bg_swmb_tmp, "wb") as fh:
                    fh.write(b"SWMB" + struct.pack("<II", cw, ch) + raw_bytes)
                os.replace(str(bg_swmb_tmp), str(bg_swmb))
        except Exception as _ce:
            print(f"[max-showcase] capture warn: {_ce}", flush=True)

    capture_max_swmb()

    stage_proc = None
    obs_short = None
    recording = False
    proc = None
    overlay_target_hwnd = hwnd
    try:
        if _CFG.get("obs_record"):
            stage_title = f"DCC-CUA 3dsMax Voxy Stage {int(time.time())}"
            stage_proc = subprocess.Popen(
                [
                    _CFG["host_python"], _CFG["stage_script"],
                    "--bg-frame", str(bg_swmb),
                    "--overlay-frame", str(export_frame),
                    "--title", stage_title,
                    "--width", str(int(_CFG["width"])),
                    "--height", str(int(_CFG["height"])),
                    "--fps", "30",
                    "--stop-file", str(stop_file),
                    "--snapshot-bmp", str(out_dir / "max_stage_probe.bmp"),
                ],
                stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                text=True, encoding="utf-8", bufsize=1,
            )
            st_ready = json.loads(stage_proc.stdout.readline().strip())
            stage_hwnd = int(st_ready["hwnd"])
            overlay_target_hwnd = stage_hwnd
            print(f"[max-showcase] stage ready hwnd={stage_hwnd}", flush=True)
            time.sleep(0.45)

        _buddy_bin = _CFG.get("buddy_bin")
        if _buddy_bin and (os.path.exists(_buddy_bin) or shutil.which(_buddy_bin)):
            buddy_cmd = [_buddy_bin, "daemon"]
            if _CFG.get("skin"):
                buddy_cmd.extend(["--skin", _CFG["skin"]])
            proc = subprocess.Popen(
                buddy_cmd, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                text=True, encoding="utf-8",
            )
            print("[max-showcase] dcc-buddy daemon launched", flush=True)
        else:
            print("[max-showcase] dcc-buddy not found; running headless showcase", flush=True)

        if _CFG.get("obs_record"):
            obs_short = _find_obs_short(_CFG["dcc_mcp_cli"])
            ts_tag = int(time.time())
            scene_name = f"Voxy 3dsMax Showcase {ts_tag}"
            try:
                _obs_call(_CFG["dcc_mcp_cli"], f"obs.{obs_short}.obs_control__create_scene", {"scene_name": scene_name})
            except Exception:
                pass
            _obs_call(_CFG["dcc_mcp_cli"], f"obs.{obs_short}.obs_control__set_current_scene", {"scene_name": scene_name})

            cand = None
            for _ in range(10):
                cands = (_obs_call(_CFG["dcc_mcp_cli"], f"obs.{obs_short}.obs_control__list_window_capture_candidates", {"executable": "python.exe"}).get("context") or {}).get("candidates") or []
                cand = next((c for c in cands if int(c.get("windowHandle") or 0) == stage_hwnd), None)
                if cand:
                    break
                time.sleep(0.3)
            if not cand:
                raise RuntimeError(f"OBS candidate not found for stage_hwnd={stage_hwnd}")

            r = _obs_call(
                _CFG["dcc_mcp_cli"],
                f"obs.{obs_short}.obs_control__create_window_capture_source",
                {
                    "scene_name": scene_name,
                    "source_name": f"Voxy 3dsMax Stage {ts_tag}",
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
            iid = (r.get("context") or {}).get("sceneItemId") or (r.get("context") or {}).get("scene_item_id")
            if iid:
                time.sleep(0.3)
                cw, ch = int(cand.get("clientWidth") or _CFG["width"]), int(cand.get("clientHeight") or _CFG["height"])
                s = min(3840.0 / max(1, cw), 2224.0 / max(1, ch))
                try:
                    _obs_call(
                        _CFG["dcc_mcp_cli"],
                        f"obs.{obs_short}.obs_control__set_scene_item_transform",
                        {
                            "scene_name": scene_name,
                            "scene_item_id": int(iid),
                            "position": [round(max(0.0, (3840.0 - cw * s) * 0.5), 2), round(max(0.0, (2224.0 - ch * s) * 0.5), 2)],
                            "scale": [round(s, 4), round(s, 4)],
                        },
                    )
                except Exception as exc:
                    print(f"[max-showcase] transform warn: {exc}", flush=True)

            time.sleep(0.4)
            _obs_call(_CFG["dcc_mcp_cli"], f"obs.{obs_short}.obs_control__start_recording", {"output_directory": str(out_dir.resolve())})
            recording = True
            print(f"[max-showcase] OBS recording started -> {out_dir}", flush=True)
            time.sleep(0.3)

        st_w, st_h = float(_CFG["width"]), float(_CFG["height"])
        sx, sy = st_w / max(1.0, mw_w), st_h / max(1.0, mw_h)

        def proj(pt3):
            rt.gw.setTransform(rt.Matrix3(1))
            p = rt.gw.wTransPoint(rt.Point3(float(pt3[0]), float(pt3[1]), float(pt3[2])))
            return [
                round(max(40.0, min(st_w - 40.0, (vp_off_x + float(p.x)) * sx)), 1),
                round(max(40.0, min(st_h - 40.0, (vp_off_y + float(p.y)) * sy)), 1),
            ]

        latch_x = round((vp_off_x + vp_w * 0.50) * sx, 1)
        latch_y = round(max(110.0, (vp_off_y + 18.0) * sy), 1)
        vp_cx = round((vp_off_x + vp_w * 0.50) * sx, 1)
        vp_cy = round((vp_off_y + vp_h * 0.50) * sy, 1)

        _buddy_started = set()
        _buddy_endpoint = os.environ.get("DCC_BUDDY_ENDPOINT") or (
            r"\\.\pipe\dcc-buddy-v1" if os.name == "nt" else str(pathlib.Path.home() / ".dcc-mcp" / "buddy.sock")
        )

        def _emit_buddy_frame(event):
            line = json.dumps({"cmd": "emit", "protocol_version": 2, "event": event}, ensure_ascii=False) + "\n"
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

        def send(obj):
            if "batch" in obj and isinstance(obj["batch"], list):
                for item in obj["batch"]:
                    if isinstance(item, dict):
                        send(item)
                return
            if obj.get("cmd") == "quit":
                for sid in list(_buddy_started):
                    _emit_buddy_frame({"type": "session_end", "session": sid})
                _buddy_started.clear()
                return
            sid = str(obj.get("agent_id") or "")
            if not sid:
                return
            if obj.get("remove"):
                if sid in _buddy_started:
                    _emit_buddy_frame({"type": "session_end", "session": sid})
                    _buddy_started.discard(sid)
                return
            if sid not in _buddy_started:
                _buddy_started.add(sid)
                _emit_buddy_frame({
                    "type": "session_start",
                    "session": sid,
                    "role": "sub" if obj.get("parent_id") else "lead",
                    "parent": obj.get("parent_id"),
                    "label": str(obj.get("name") or sid),
                    "dcc_type": "3dsmax",
                    "target": {"pid": os.getpid(), "hwnd": overlay_target_hwnd},
                })
            mood = obj.get("mood")
            status = "done" if mood == "happy" else ("search" if mood == "look" else "busy")
            _emit_buddy_frame({
                "type": "status",
                "session": sid,
                "status": status,
                "detail": obj.get("verb"),
                "progress": obj.get("progress"),
                "target": {"pid": os.getpid(), "hwnd": overlay_target_hwnd},
            })

        dur = float(_CFG.get("duration_secs") or 16.5)
        steps = 48
        step_dt = dur / float(steps)

        for s in range(steps):
            t_s0 = time.perf_counter()
            u = s / float(max(1, steps - 1))

            # Live Modifier Stack animation + smooth camera orbit!
            ang = -0.35 + u * 1.15
            cam.pos = rt.Point3(320.0 * math.sin(ang), -320.0 * math.cos(ang), 174.0 + 22.0 * math.sin(u * math.pi))
            twist.angle = 10.0 + 74.0 * min(1.0, u * 1.25)
            chamfer.amount = 0.4 + 1.4 * min(1.0, u * 1.2)
            subd_lvl = 0 if u < 0.25 else (1 if u < 0.52 else 2)
            tsmooth.iterations = subd_lvl
            for idx, r in enumerate(rings):
                r.rotation.z_rotation = u * 180.0 * (1 if idx % 2 == 0 else -1)
            try:
                rt.NitrousGraphicsManager.GetActiveViewportSetting().ShowEdgedFacesEnabled = (u < 0.30)
            except Exception:
                pass
            rt.completeRedraw()
            if _CFG.get("obs_record"):
                capture_max_swmb()

            p_top = proj((0, 0, 118))
            p_mid = proj((24 * math.cos(u * 6), 24 * math.sin(u * 6), 68))
            p_bay = proj(bay_anchors[s % 4])
            p_swp = proj((38 * math.cos(u * 4 + 1.1), 38 * math.sin(u * 4 + 1.1), 54))

            if u < 0.22:
                if s == 2:
                    try:
                        rt.select(tower)
                        rt.setCommandPanelTaskMode(rt.Name("modify"))
                    except Exception:
                        pass
                k = u / 0.22
                mx = latch_x + (p_top[0] - latch_x) * k
                my = (latch_y + 42.0) + (p_top[1] - (latch_y + 42.0)) * k
                send({"configure": {"metrics_text": f"ACT 1 · MOTHER VOXY (30px) · MODIFIER STACK INIT ({int(k*100)}%)"}})
                send({
                    "agent_id": "voxy_mother", "name": "Voxy-Lead", "color": "#16B9E6", "space": "window_px",
                    "x": round(mx, 1), "y": round(my, 1), "look_at": p_top,
                    "mood": "look" if k < 0.5 else "work", "verb": "Init Spire", "radius": 30.0, "ttl_ms": 10000,
                    "signal": {"domain": "dcc", "impression": "extrude", "subd_level": 0, "wireframe": True, "badge": "Twist Cage"},
                })
            elif u < 0.82:
                wu = (u - 0.22) / 0.60
                send({"configure": {"metrics_text": f"ACT 2-3 · MULTI-SIZE VOXY SWARM (23/20/16/13px) · TWIST {int(twist.angle)}° · TURBOSMOOTH L{subd_lvl}"}})
                batch = [
                    {"agent_id": "voxy_mother", "remove": True},
                    {
                        "agent_id": "voxy_twist", "parent_id": "voxy_mother", "name": "Voxy-Twist", "role": "modifier",
                        "color": "#0A74DA", "space": "window_px",
                        "x": round(max(150.0, vp_cx - 280.0 + 22.0 * math.cos(wu * 7.0)), 1),
                        "y": round(max(170.0, vp_cy - 175.0 + 18.0 * math.sin(wu * 7.0)), 1),
                        "look_at": p_top, "rubber_band_from": p_top,
                        "mood": "work", "verb": f"Twist {int(twist.angle)}°", "progress": round(wu, 3),
                        "radius": 23.0, "ttl_ms": 10000,
                        "signal": {"domain": "dcc", "impression": "extrude", "subd_level": 1, "modifier": "twist", "badge": f"Twist {int(twist.angle)}°"},
                    },
                    {
                        "agent_id": "voxy_smooth", "parent_id": "voxy_mother", "name": "Voxy-Smooth", "role": "smooth",
                        "color": "#16B9E6", "space": "window_px",
                        "x": round(min(st_w * 0.72, vp_cx + 275.0 + 20.0 * math.sin(wu * 6.5)), 1),
                        "y": round(max(170.0, vp_cy - 165.0 + 18.0 * math.cos(wu * 6.5)), 1),
                        "look_at": p_mid, "rubber_band_from": p_mid,
                        "mood": "work", "verb": f"TurboSmooth L{subd_lvl}", "progress": round(wu, 3),
                        "radius": 20.0, "ttl_ms": 10000,
                        "signal": {"domain": "dcc", "impression": "smooth", "subd_level": subd_lvl + 1, "modifier": "turbosmooth", "badge": f"TurboSmooth L{subd_lvl}"},
                    },
                    {
                        "agent_id": "voxy_bevel", "parent_id": "voxy_mother", "name": "Voxy-Bevel", "role": "sculpt",
                        "color": "#149C9C", "space": "window_px",
                        "x": round(min(st_w * 0.72, vp_cx + 280.0 + 18.0 * math.cos(wu * 6.0)), 1),
                        "y": round(min(st_h - 150.0, vp_cy + 185.0 + 16.0 * math.sin(wu * 6.0)), 1),
                        "look_at": p_bay, "rubber_band_from": p_bay,
                        "mood": "work", "verb": "Chamfer+Shell", "progress": round(wu, 3),
                        "radius": 16.5, "ttl_ms": 10000,
                        "signal": {"domain": "dcc", "impression": "bevel", "subd_level": 1, "modifier": "chamfer", "badge": "Chamfer 1.8"},
                    },
                    {
                        "agent_id": "voxy_sweep", "parent_id": "voxy_mother", "name": "Scout-Sweep", "role": "light",
                        "color": "#F59E0B", "space": "window_px",
                        "x": round(max(150.0, vp_cx - 275.0 + 18.0 * math.sin(wu * 6.0)), 1),
                        "y": round(min(st_h - 150.0, vp_cy + 180.0 + 16.0 * math.cos(wu * 6.0)), 1),
                        "look_at": p_swp, "rubber_band_from": p_swp,
                        "mood": "look" if s % 6 < 2 else "work", "verb": "Spline Sweep", "progress": round(wu, 3),
                        "radius": 13.5, "ttl_ms": 10000,
                        "signal": {"domain": "dcc", "impression": "light", "subd_level": 2, "modifier": "sweep", "badge": "Cyan Sweep"},
                    },
                ]
                send({"batch": batch})
            else:
                send({"configure": {"metrics_text": "ACT 4 · 3DS MAX PARAMETRIC SPIRE LOCKED · MODIFIER STACK CLEAN"}})
                send({"batch": [
                    {"agent_id": "voxy_twist", "remove": True},
                    {"agent_id": "voxy_smooth", "remove": True},
                    {"agent_id": "voxy_bevel", "remove": True},
                    {"agent_id": "voxy_sweep", "remove": True},
                    {
                        "agent_id": "voxy_mother", "name": "Voxy", "color": "#16B9E6", "space": "window_px",
                        "x": latch_x, "y": latch_y + 62.0, "look_at": p_top,
                        "mood": "happy", "verb": "Spire Ready", "radius": 30.0, "ttl_ms": 10000,
                        "signal": {"domain": "dcc", "impression": "done", "subd_level": 3, "badge": "Stack Ready"},
                    },
                ]})

            rem = step_dt - (time.perf_counter() - t_s0)
            if rem > 0.004:
                time.sleep(rem)
    finally:
        if recording and obs_short:
            time.sleep(0.4)
            stop = _obs_call(_CFG["dcc_mcp_cli"], f"obs.{obs_short}.obs_control__stop_recording", {})
            ctx = stop.get("context") or {}
            rec_path = ctx.get("outputPath") or ctx.get("output_path")
            print(f"MAX_SHOWCASE_RECORDING {rec_path}", flush=True)
        try:
            stop_file.write_text("stop", encoding="utf-8")
        except Exception:
            pass
        send({"cmd": "quit"})
        if proc and proc.poll() is None:
            try:
                proc.terminate(); proc.wait(timeout=3)
            except Exception:
                proc.kill()
        if stage_proc and stage_proc.poll() is None:
            try:
                stage_proc.wait(timeout=3)
            except Exception:
                stage_proc.kill()

_res = json.dumps({"ok": True, "dcc": "3dsmax", "build_ms": build_ms, "objects": len(rt.objects), "recording_path": rec_path})
print("MAX_VOXY_RESULT " + _res, flush=True)
if _CFG.get("result_file"):
    pathlib.Path(_CFG["result_file"]).write_text(_res, encoding="utf-8")
if _CFG.get("auto_quit"):
    try:
        rt.quitMAX(quiet=True)
    except Exception:
        os._exit(0)
'''


def main() -> int:
    parser = argparse.ArgumentParser(description="3ds Max 2024 Voxy Swarm Parametric Spire Showcase")
    parser.add_argument("--visual-mode", default="showcase", choices=["fast", "showcase"])
    parser.add_argument("--cursor-style", default="voxy", choices=["voxy", "hexie", "nody", "goop", "classic"])
    parser.add_argument("--skin", default=None)
    parser.add_argument("--obs-record", action="store_true")
    parser.add_argument("--output-dir", default=None)
    parser.add_argument("--width", type=int, default=1920)
    parser.add_argument("--height", type=int, default=1080)
    parser.add_argument("--duration-secs", type=float, default=16.5)
    parser.add_argument("--launch-direct", action="store_true", help="Launch 3ds Max 2024 directly with -U PythonHost")
    parser.add_argument("--max-exe", default=DEFAULT_MAX_EXE)
    parser.add_argument("--dcc-mcp-cli", default=DEFAULT_DCC_MCP_CLI)
    parser.add_argument("--dcc-buddy-bin", default=DEFAULT_DCC_BUDDY_BIN)
    parser.add_argument("--host-python", default=DEFAULT_HOST_PY)
    parser.add_argument("--print-script", action="store_true")
    args = parser.parse_args()

    res_file = str(pathlib.Path(tempfile.gettempdir()) / f"max_voxy_res_{os.getpid()}.json")
    cfg = {
        "visual_mode": args.visual_mode,
        "cursor_style": args.cursor_style,
        "skin": args.skin,
        "obs_record": args.obs_record,
        "output_dir": args.output_dir,
        "width": args.width,
        "height": args.height,
        "duration_secs": args.duration_secs,
        "buddy_bin": args.dcc_buddy_bin,
        "dcc_mcp_cli": args.dcc_mcp_cli,
        "host_python": args.host_python,
        "stage_script": STAGE_SCRIPT,
        "result_file": res_file,
        "auto_quit": args.launch_direct,
    }
    script = MAX_BUILD_AND_SWARM_CODE.replace("__CFG_JSON__", repr(json.dumps(cfg)))
    if args.print_script:
        print(script)
        return 0

    if args.launch_direct:
        tf = tempfile.NamedTemporaryFile("w", suffix=".py", prefix="max_voxy_", delete=False, encoding="utf-8")
        tf.write(script)
        tf.close()
        try:
            print(f"[max-launcher] Starting 3ds Max 2024 directly: {args.max_exe} -U PythonHost {tf.name}", flush=True)
            proc = subprocess.run([args.max_exe, "-U", "PythonHost", tf.name], check=False)
            if os.path.exists(res_file):
                print(pathlib.Path(res_file).read_text(encoding="utf-8"), flush=True)
            return proc.returncode
        finally:
            for f in (tf.name, res_file):
                try:
                    os.remove(f)
                except OSError:
                    pass

    cli = args.dcc_mcp_cli if pathlib.Path(args.dcc_mcp_cli).exists() else (shutil.which("dcc-mcp-cli") or "dcc-mcp-cli")
    lst = subprocess.run([cli, "--transport", "rest", "list"], capture_output=True, text=True, encoding="utf-8", errors="replace", check=True)
    instances = json.loads([l for l in lst.stdout.splitlines() if l.strip().startswith("{")][-1]).get("instances") or []
    max_inst = next((i for i in instances if i.get("dcc_type") == "3dsmax"), None)
    if not max_inst:
        raise RuntimeError("No live 3ds Max instance found in `dcc-mcp-cli list`. Pass `--launch-direct` or launch 3ds Max 2024 first.")
    short_id = max_inst["instance_short"]
    slug = f"3dsmax.{short_id}.max_scripting__execute_python"
    res = subprocess.run(
        [cli, "--transport", "rest", "call", slug, "--json", json.dumps({"code": script})],
        capture_output=True, text=True, encoding="utf-8", errors="replace", check=True,
    )
    print(res.stdout)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
