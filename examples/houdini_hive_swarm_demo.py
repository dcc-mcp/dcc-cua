#!/usr/bin/env python3
"""Houdini 21 — 100% Authentic Native Multi-Pane OpenGL + Voxy Swarm Showcase.

Captures **100% REAL native SideFX Houdini FX 21.0.559** directly from Houdini's
live `RE_GLDrawable` OpenGL surfaces (ZERO fake UI!):
  - Real Houdini 21 Menus, Shelves, Status Bar & Timeline Playbar
  - Real Houdini 21 SOP Network Editor (`/obj/voxy_canyon_outpost`, authentic capsule
    nodes, green/grey wires, blue display & purple render flags, framed via `homeAll()`)
  - Real Houdini 21 Parameter Editor (live-switching selected node so real Houdini
    blue parameter sliders move in real time: `canyon_noise/amp`, `outpost_points/npts`,
    `smooth_vdb/iterations`)
  - Real Houdini 21 3D Scene View (Dark Studio scheme, color-graded HeightField
    Canyon + Amber Outpost Pods + Mint VDB Energy Core updating live)
  - Upgraded Voxy companion (`dcc-buddy-daemon` via Protocol v2): multi-size hierarchy (`30px` Mother ->
    `21px`/`17px`/`14px` Specialists), 2.5D eye/head gaze tracking (`look_at`) between
    real SOP nodes, Parameter sliders & 3D Scene View, and original 6-voxel celebration!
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
DEFAULT_THM_EXE = os.environ.get("HOUDINI_LAUNCHER_BIN", "houdini")
DEFAULT_HOST_PY = os.environ.get("DCC_CUA_HOST_PYTHON", sys.executable)
STAGE_SCRIPT = str(REPO_ROOT / "scripts" / "voxy_obs_stage.py")

HOUDINI_NATIVE_SWARM_CODE = r'''
import ctypes, json, math, os, pathlib, shutil, struct, subprocess, tempfile, time
import hou

_CFG = json.loads(__CFG_JSON__)
t0 = time.perf_counter()


def _run_cli_file(cli_bin, args, timeout=30.0):
    out_tf = tempfile.NamedTemporaryFile(mode="w+b", prefix="dcc_ho_o_", delete=False)
    err_tf = tempfile.NamedTemporaryFile(mode="w+b", prefix="dcc_ho_e_", delete=False)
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
    lines = [l.strip() for l in out.splitlines() if l.strip().startswith("{") and l.strip().endswith("}")]
    d = json.loads(lines[-1]) if lines else {}
    return d.get("output") if isinstance(d, dict) and isinstance(d.get("output"), dict) else d


def _find_obs_short(cli_bin):
    es = os.environ.get("VOXY_OBS_SHORT", "").strip()
    if es:
        return es
    rc, out, _ = _run_cli_file(cli_bin, ["list"], timeout=15.0)
    lines = [l.strip() for l in out.splitlines() if l.strip().startswith("{") and l.strip().endswith("}")]
    d = json.loads(lines[-1]) if lines else {}
    insts = d if isinstance(d, list) else d.get("instances", [])
    obs = next((i for i in insts if i.get("dcc_type") == "obs" and i.get("status") == "available"), None)
    if not obs:
        raise RuntimeError("No available OBS instance")
    return str(obs["instance_short"])


# Build REAL Procedural HeightField Canyon + Outpost Pods + VDB Energy Core SOP Graph
prev_mode = hou.updateModeSetting()
hou.setUpdateMode(hou.updateMode.Manual)
try:
    obj = hou.node("/obj")
    existing = obj.node("voxy_canyon_outpost")
    if existing:
        existing.destroy()

    geo = obj.createNode("geo", "voxy_canyon_outpost")

    # 1. Procedural HeightField Terrain + Color Wrangling
    hf = geo.createNode("heightfield", "terrain_hf")
    hf.parm("sizex").set(60)
    hf.parm("sizey").set(60)
    hf.parm("gridspacing").set(0.65)

    hf_noise = geo.createNode("heightfield_noise", "canyon_noise")
    hf_noise.setInput(0, hf)
    hf_noise.parm("amp").set(5.0)
    hf_noise.parm("elementsize").set(17.0)
    hf_noise.setColor(hou.Color((0.12, 0.62, 0.72)))

    hf_conv = geo.createNode("convert", "terrain_poly")
    hf_conv.setInput(0, hf_noise)

    ter_col = geo.createNode("attribwrangle", "terrain_color")
    ter_col.setInput(0, hf_conv)
    ter_col.parm("snippet").set(
        'float h = fit(@P.y, -4.0, 12.0, 0.0, 1.0);\n'
        'vector deep = set(0.06, 0.13, 0.26);\n'
        'vector cyan = set(0.09, 0.75, 0.92);\n'
        '@Cd = lerp(deep, cyan, pow(clamp(h, 0.0, 1.0), 1.3));\n'
    )

    # 2. Procedural Outpost Scatter Pods (Amber-Gold)
    scatter = geo.createNode("scatter::2.0", "outpost_points")
    scatter.setInput(0, hf_conv)
    scatter.parm("npts").set(8)
    scatter.setColor(hou.Color((0.88, 0.56, 0.14)))

    pod = geo.createNode("platonic", "outpost_pod")
    pod.parm("type").set(3)
    pod.parm("radius").set(1.5)

    pod_col = geo.createNode("color", "pod_amber")
    pod_col.setInput(0, pod)
    pod_col.parmTuple("color").set((0.98, 0.64, 0.10))

    copy_pts = geo.createNode("copytopoints::2.0", "scatter_pods")
    copy_pts.setInput(0, pod_col)
    copy_pts.setInput(1, scatter)

    # 3. Glowing VDB Energy Torus Core (Voxy Cyan-Mint)
    core_torus = geo.createNode("torus", "energy_torus")
    core_torus.parm("radx").set(9.5)
    core_torus.parm("rady").set(1.7)
    core_torus.parm("ty").set(10.5)

    vdb_src = geo.createNode("vdbfrompolygons", "energy_vdb")
    vdb_src.setInput(0, core_torus)
    vdb_src.parm("voxelsize").set(0.48)

    vdb_smooth = geo.createNode("vdbsmooth", "smooth_vdb")
    vdb_smooth.setInput(0, vdb_src)
    vdb_smooth.parm("iterations").set(1)
    vdb_smooth.setColor(hou.Color((0.14, 0.72, 0.56)))

    vdb_poly = geo.createNode("convertvdb", "vdb_mesh")
    vdb_poly.setInput(0, vdb_smooth)
    vdb_poly.parm("conversion").set("poly")

    vdb_col = geo.createNode("color", "vdb_mint")
    vdb_col.setInput(0, vdb_poly)
    vdb_col.parmTuple("color").set((0.18, 0.95, 0.78))

    # 4. Merge Final Stage Output
    merge = geo.createNode("merge", "VOXY_STAGE_OUT")
    merge.setInput(0, ter_col)
    merge.setInput(1, copy_pts)
    merge.setInput(2, vdb_col)
    merge.setDisplayFlag(True)
    merge.setRenderFlag(True)
    merge.setColor(hou.Color((0.08, 0.45, 0.85)))
    geo.layoutChildren()
finally:
    hou.setUpdateMode(prev_mode)

merge.cook(force=True)
build_ms = round((time.perf_counter() - t0) * 1000.0, 1)

rec_path = None
if _CFG["visual_mode"] == "showcase" and hou.isUIAvailable():
    from PySide6 import QtCore as _QtC, QtGui as _QtG, QtWidgets as _QtW

    _gl = ctypes.windll.opengl32
    _u32 = ctypes.windll.user32
    _gl.wglGetCurrentContext.restype = ctypes.c_void_p
    _gl.wglGetCurrentDC.restype = ctypes.c_void_p
    _gl.wglCreateContext.argtypes = [ctypes.c_void_p]
    _gl.wglCreateContext.restype = ctypes.c_void_p
    _gl.wglMakeCurrent.argtypes = [ctypes.c_void_p, ctypes.c_void_p]
    _gl.wglDeleteContext.argtypes = [ctypes.c_void_p]
    _gl.glReadBuffer.argtypes = [ctypes.c_uint]
    _gl.glReadPixels.argtypes = [ctypes.c_int, ctypes.c_int, ctypes.c_int, ctypes.c_int, ctypes.c_uint, ctypes.c_uint, ctypes.c_void_p]
    GL_FRONT = 0x0404
    GL_BGRA = 0x80E1
    GL_UNSIGNED_BYTE = 0x1401

    def _run_houdini_ui_showcase():
        global rec_path
        qt_win = hou.qt.mainWindow()
        if qt_win is None:
            _QtC.QTimer.singleShot(400, _run_houdini_ui_showcase)
            return

        # Dismiss ONLY startup license popups cleanly — never touch Houdini's native panes!
        for _w in list(_QtW.QApplication.topLevelWidgets()):
            _t = _w.windowTitle() or ""
            if "Expiring" in _t or "License" in _t:
                try:
                    _w.accept() if hasattr(_w, "accept") else _w.close()
                except Exception:
                    try: _w.close()
                    except Exception: pass

        st_w, st_h = int(_CFG["width"]), int(_CFG["height"])
        qt_win.showNormal()
        qt_win.setGeometry(20, 20, st_w, st_h)
        _QtW.QApplication.processEvents()

        # Frame Houdini 21's REAL Network Editor (`homeAll`) & REAL 3D Scene View (`Dark` studio scheme)!
        desktop = hou.ui.curDesktop()
        sv_pane = desktop.paneTabOfType(hou.paneTabType.SceneViewer)
        ne_pane = desktop.paneTabOfType(hou.paneTabType.NetworkEditor)
        if ne_pane is not None:
            try:
                ne_pane.setPwd(geo)
                for _n in geo.children():
                    _n.setSelected(True)
                ne_pane.homeToSelection()
                hf_noise.setSelected(True, clear_all_selected=True)
                vb = ne_pane.visibleBounds()
                cx_v, cy_v = vb.center()[0], vb.center()[1]
                hw_v, hh_v = vb.size()[0] * 0.62, vb.size()[1] * 0.62
                ne_pane.setVisibleBounds(hou.BoundingRect(cx_v - hw_v, cy_v - hh_v, cx_v + hw_v, cy_v + hh_v))
            except Exception as _nee:
                print(f"[houdini-native] NE frame warn: {_nee}", flush=True)

        cur_vp = sv_pane.curViewport() if sv_pane is not None else None
        if cur_vp is not None:
            try:
                st = cur_vp.settings()
                st.setColorScheme(hou.viewportColorScheme.Dark)
                st.displaySet(hou.displaySetType.DisplayModel).setShadedMode(hou.glShadingType.Smooth)
                cur_vp.homeAll()
                dc = cur_vp.defaultCamera()
                dc.setTranslation((0.0, 14.0, 96.0))
                dc.setRotation(hou.Matrix3(hou.hmath.buildRotate((28.0, -34.0, 0.0))))
            except Exception as _vpe:
                print(f"[houdini-native] VP setup warn: {_vpe}", flush=True)

        # Let Houdini 21 finish painting ALL native OpenGL panes cleanly!
        def _after_ui_settle():
            global rec_path
            for _w in list(_QtW.QApplication.topLevelWidgets()):
                _t = _w.windowTitle() or ""
                if "Expiring" in _t or "License" in _t:
                    try: _w.close()
                    except Exception: pass
            _QtW.QApplication.processEvents()

            hwnd = int(qt_win.winId())
            print(f"ATTEST provider=dcc-cua runtime=1.24.0 pid={os.getpid()} hwnd={hwnd} mode=native_gl_readback", flush=True)

            # Discover ALL visible Houdini 21 `RE_GLDrawable` OpenGL surfaces sorted largest -> smallest!
            gl_drawables = []
            for w in qt_win.findChildren(_QtW.QWidget):
                if w.objectName() == "RE_GLDrawable" and w.isVisible() and w.width() >= 40 and w.height() >= 40:
                    pos = w.mapTo(qt_win, _QtC.QPoint(0, 0))
                    gl_drawables.append((w.width() * w.height(), w, pos.x(), pos.y(), w.width(), w.height()))
            gl_drawables.sort(key=lambda item: item[0], reverse=True)
            print(f"[houdini-native] Found {len(gl_drawables)} live RE_GLDrawable panes: {[(x,y,w,h) for _,_,x,y,w,h in gl_drawables]}", flush=True)

            # Locate real Scene View rect & real Parameter Editor rect from RE_GLDrawable sizes
            vp_rect = (62, 259, 1198, 675)
            parm_rect = (1310, 210, 610, 316)
            for _, _, gx, gy, gw, gh in gl_drawables[1:]:
                if gw >= 900 and gh >= 400:
                    vp_rect = (gx, gy, gw, gh)
                elif gx >= 1000 and gh >= 180 and gh <= 480:
                    parm_rect = (gx, gy, gw, gh)

            # Compute exact window-local pixel coordinates of REAL Houdini 21 Network Editor nodes!
            ne_origin_x, ne_origin_y, ne_w, ne_h = 1310, 560, 600, 360
            try:
                if ne_pane is not None:
                    sg = ne_pane.qtScreenGeometry()
                    mw_g = qt_win.mapToGlobal(_QtC.QPoint(0, 0))
                    ne_origin_x = sg.x() - mw_g.x()
                    ne_origin_y = sg.y() - mw_g.y()
                    ne_w, ne_h = sg.width(), sg.height()
            except Exception:
                pass

            def real_node_px(node):
                try:
                    sp = ne_pane.posToScreen(node.position())
                    # NetworkEditor screen coordinates have Y growing UP from bottom of NE pane
                    px = ne_origin_x + float(sp[0])
                    py = ne_origin_y + ne_h - float(sp[1])
                    px = max(ne_origin_x + 30.0, min(ne_origin_x + ne_w - 30.0, px))
                    py = max(ne_origin_y + 30.0, min(ne_origin_y + ne_h - 30.0, py))
                    return [round(px, 1), round(py, 1)]
                except Exception:
                    return [ne_origin_x + ne_w * 0.5, ne_origin_y + ne_h * 0.5]

            work_tmp = pathlib.Path(tempfile.mkdtemp(prefix="voxy_houdini_native_"))
            export_frame = work_tmp / "voxy_houdini.swmr"
            bg_swmb = work_tmp / "voxy_houdini.swmb"
            bg_swmb_tmp = work_tmp / "voxy_houdini.tmp.swmb"
            stop_file = work_tmp / "stage.stop"
            out_dir = pathlib.Path(_CFG["output_dir"]) if _CFG.get("output_dir") else (work_tmp / "recordings")
            out_dir.mkdir(parents=True, exist_ok=True)

            # Composite ALL live Houdini 21 RE_GLDrawable OpenGL frontbuffers -> 1920x1080 SWMB!
            canvas = _QtG.QImage(st_w, st_h, _QtG.QImage.Format_RGB32)

            def capture_native_houdini_swmb():
                prev_ctx = _gl.wglGetCurrentContext()
                prev_dc = _gl.wglGetCurrentDC()
                p = _QtG.QPainter(canvas)
                for _, gw, gx, gy, ww, hh in gl_drawables:
                    if not gw.isVisible():
                        continue
                    ghwnd = int(gw.winId())
                    hdc = _u32.GetDC(ghwnd)
                    if not hdc:
                        continue
                    ctx = _gl.wglCreateContext(hdc)
                    if ctx:
                        if _gl.wglMakeCurrent(hdc, ctx):
                            buf = (ctypes.c_ubyte * (ww * hh * 4))()
                            _gl.glReadBuffer(GL_FRONT)
                            _gl.glReadPixels(0, 0, ww, hh, GL_BGRA, GL_UNSIGNED_BYTE, buf)
                            raw = bytes(buf)
                            qimg = _QtG.QImage(raw, ww, hh, ww * 4, _QtG.QImage.Format_RGB32).mirrored(False, True)
                            p.drawImage(gx, gy, qimg)
                            _gl.wglMakeCurrent(prev_dc or 0, prev_ctx or 0)
                        _gl.wglDeleteContext(ctx)
                    _u32.ReleaseDC(ghwnd, hdc)
                p.end()
                ptr = canvas.constBits()
                raw_bytes = bytes(ptr[: st_w * st_h * 4])
                hdr = b"SWMB" + struct.pack("<II", st_w, st_h)
                bg_swmb_tmp.write_bytes(hdr + raw_bytes)
                os.replace(str(bg_swmb_tmp), str(bg_swmb))

            capture_native_houdini_swmb()

            proc = None
            _buddy_bin = _CFG.get("buddy_bin")
            if _buddy_bin and (os.path.exists(_buddy_bin) or shutil.which(_buddy_bin)):
                buddy_cmd = [_buddy_bin, "daemon"]
                if _CFG.get("skin"):
                    buddy_cmd.extend(["--skin", _CFG["skin"]])
                proc = subprocess.Popen(
                    buddy_cmd, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                    text=True, encoding="utf-8",
                )
                print("[houdini-native] dcc-buddy daemon launched", flush=True)
            else:
                print("[houdini-native] dcc-buddy not found; running headless showcase", flush=True)

            stage_env = {k: v for k, v in os.environ.items() if k.upper() not in ("PYTHONHOME", "PYTHONPATH", "PYTHONSTARTUP", "PYTHONUSERBASE")}
            stage_title = "DCC-CUA Houdini 21 Voxy Stage"
            stage_proc = subprocess.Popen(
                [
                    _CFG["host_python"], "-I", _CFG["stage_script"],
                    "--bg-frame", str(bg_swmb),
                    "--overlay-frame", str(export_frame),
                    "--width", str(st_w), "--height", str(st_h),
                    "--title", stage_title,
                    "--stop-file", str(stop_file),
                    "--fps", "30",
                ],
                env=stage_env, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, bufsize=1,
            )
            sline = stage_proc.stdout.readline().strip()
            if not sline:
                raise RuntimeError("Stage failed: " + stage_proc.stderr.read())
            smeta = json.loads(sline)
            print("[houdini-native] OBS stage ready:", smeta, flush=True)

            obs_short = None
            recording = False
            try:
                if _CFG.get("obs_record"):
                    obs_short = _find_obs_short(_CFG["dcc_mcp_cli"])
                    scene_name = f"VoxyHoudini21Native {int(time.time())}"
                    try:
                        _obs_call(_CFG["dcc_mcp_cli"], f"obs.{obs_short}.obs_control__create_scene", {"scene_name": scene_name})
                    except Exception:
                        pass
                    _obs_call(_CFG["dcc_mcp_cli"], f"obs.{obs_short}.obs_control__set_current_scene", {"scene_name": scene_name})
                    time.sleep(0.5)
                    cand = None
                    for _ in range(10):
                        res = _obs_call(_CFG["dcc_mcp_cli"], f"obs.{obs_short}.obs_control__list_window_capture_candidates", {"executable": "python.exe"})
                        cands = (res.get("context") or res).get("candidates") or []
                        cand = next((c for c in cands if int(c.get("windowHandle") or 0) == int(smeta["hwnd"])), None)
                        if cand:
                            break
                        time.sleep(0.3)
                    if not cand:
                        raise RuntimeError("Houdini stage window not found in OBS")
                    r_src = _obs_call(_CFG["dcc_mcp_cli"], f"obs.{obs_short}.obs_control__create_window_capture_source", {
                        "scene_name": scene_name, "source_name": f"VoxyHoudiniNativeStage {int(time.time())}",
                        "process_id": int(cand["processId"]), "window_handle": int(cand["windowHandle"]),
                        "window_title": str(cand["windowTitle"]), "capture_cursor": False,
                        "client_area": True, "capture_audio": False, "capture_method": "bitblt", "enabled": True,
                    })
                    iid = (r_src.get("context") or r_src).get("sceneItemId") or (r_src.get("context") or r_src).get("scene_item_id")
                    if iid:
                        w0, h0 = int(cand.get("clientWidth") or st_w), int(cand.get("clientHeight") or st_h)
                        sc = min(3840.0 / max(1, w0), 2224.0 / max(1, h0))
                        _obs_call(_CFG["dcc_mcp_cli"], f"obs.{obs_short}.obs_control__set_scene_item_transform", {
                            "scene_name": scene_name, "scene_item_id": int(iid),
                            "position": [round(max(0.0, (3840.0 - w0 * sc) * 0.5), 2), round(max(0.0, (2224.0 - h0 * sc) * 0.5), 2)],
                            "scale": [round(sc, 4), round(sc, 4)],
                        })
                    time.sleep(0.5)
                    _obs_call(_CFG["dcc_mcp_cli"], f"obs.{obs_short}.obs_control__start_recording", {"output_directory": str(out_dir.resolve())})
                    recording = True
                    time.sleep(0.4)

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

                def send(obj_p):
                    if "batch" in obj_p and isinstance(obj_p["batch"], list):
                        for item in obj_p["batch"]:
                            if isinstance(item, dict):
                                send(item)
                        return
                    if obj_p.get("cmd") == "quit":
                        for sid in list(_buddy_started):
                            _emit_buddy_frame({"type": "session_end", "session": sid})
                        _buddy_started.clear()
                        return
                    sid = str(obj_p.get("agent_id") or "")
                    if not sid:
                        return
                    if obj_p.get("remove"):
                        if sid in _buddy_started:
                            _emit_buddy_frame({"type": "session_end", "session": sid})
                            _buddy_started.discard(sid)
                        return
                    if sid not in _buddy_started:
                        _buddy_started.add(sid)
                        _emit_buddy_frame({
                            "type": "session_start",
                            "session": sid,
                            "role": "sub" if obj_p.get("parent_id") else "lead",
                            "parent": obj_p.get("parent_id"),
                            "label": str(obj_p.get("name") or sid),
                            "dcc_type": "houdini",
                            "target": {"pid": os.getpid(), "hwnd": hwnd},
                        })
                    mood = obj_p.get("mood")
                    status = "done" if mood == "happy" else ("search" if mood == "look" else "busy")
                    _emit_buddy_frame({
                        "type": "status",
                        "session": sid,
                        "status": status,
                        "detail": obj_p.get("verb"),
                        "progress": obj_p.get("progress"),
                        "target": {"pid": os.getpid(), "hwnd": hwnd},
                    })

                def lerp(a, b, t):
                    u = max(0.0, min(1.0, t))
                    return a + (b - a) * u

                def smooth(t):
                    u = max(0.0, min(1.0, t))
                    return u * u * (3.0 - 2.0 * u)

                def lerp2(p0, p1, t):
                    return [round(lerp(p0[0], p1[0], t), 1), round(lerp(p0[1], p1[1], t), 1)]

                # Real live coordinates inside Houdini 21's actual Scene View, Parameter Editor & Network Editor!
                vp_cx, vp_cy = vp_rect[0] + vp_rect[2] * 0.50, vp_rect[1] + vp_rect[3] * 0.50
                vp_top_hover = [round(vp_rect[0] + vp_rect[2] * 0.52, 1), round(vp_rect[1] + 108.0, 1)]
                parm_slider = [round(parm_rect[0] + parm_rect[2] * 0.56, 1), round(parm_rect[1] + parm_rect[3] * 0.58, 1)]

                p_noise = real_node_px(hf_noise)
                p_scat = real_node_px(scatter)
                p_vdb = real_node_px(vdb_smooth)
                p_merge = real_node_px(merge)

                n_steps = 128
                tick_ms = max(70, int(round(float(_CFG.get("duration_secs", 17.5)) * 1000.0 / float(n_steps))))
                state_box = {"step": 0, "cur_selected": "canyon_noise", "finished": False}

                def _finish_recording():
                    global rec_path
                    if state_box["finished"]:
                        return
                    state_box["finished"] = True
                    try:
                        tick_timer.stop()
                    except Exception:
                        pass
                    if recording and obs_short:
                        time.sleep(0.45)
                        stop = _obs_call(_CFG["dcc_mcp_cli"], f"obs.{obs_short}.obs_control__stop_recording", {})
                        ctx = stop.get("context") or stop
                        rec_path = ctx.get("outputPath") or ctx.get("output_path")
                        print(f"HOUDINI_SHOWCASE_RECORDING {rec_path}", flush=True)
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
                        try: stage_proc.wait(timeout=3)
                        except Exception: stage_proc.kill()
                    _res = json.dumps({"ok": rec_path is not None, "dcc": "houdini", "build_ms": build_ms, "nodes": len(geo.children()), "recording_path": rec_path})
                    print("HOUDINI_VOXY_RESULT " + _res, flush=True)
                    if _CFG.get("result_file"):
                        try: pathlib.Path(_CFG["result_file"]).write_text(_res, encoding="utf-8")
                        except Exception: pass
                    if _CFG.get("auto_quit"):
                        os._exit(0)

                def _tick_step():
                    step = state_box["step"]
                    if step >= n_steps:
                        _finish_recording()
                        return
                    state_box["step"] = step + 1
                    u = step / float(max(1, n_steps - 1))

                    # Capture the frame Houdini's main UI_Queue just finished painting!
                    capture_native_houdini_swmb()

                    # Mutate REAL Houdini 21 procedural SOP parms + 3D viewport camera for next paint turn!
                    if u < 0.78:
                        w_u = smooth(u / 0.78)
                        amp = round(4.5 + 15.5 * w_u, 2)
                        npts = int(round(6 + 38 * w_u))
                        iters = 1 + int(round(5 * w_u))
                        hf_noise.parm("amp").set(amp)
                        scatter.parm("npts").set(npts)
                        vdb_smooth.parm("iterations").set(iters)
                        merge.cook(force=True)
                        if cur_vp is not None:
                            try:
                                dc = cur_vp.defaultCamera()
                                yaw = -34.0 + 52.0 * w_u
                                dc.setTranslation((0.0, 14.0, 96.0 - 14.0 * w_u))
                                dc.setRotation(hou.Matrix3(hou.hmath.buildRotate((28.0, yaw, 0.0))))
                            except Exception:
                                pass

                    # Switch selected SOP node in REAL Houdini 21 so real Parameter Editor & Network Editor update LIVE!
                    if 0.0 <= u < 0.28 and state_box["cur_selected"] != "canyon_noise":
                        hf_noise.setSelected(True, clear_all_selected=True); state_box["cur_selected"] = "canyon_noise"
                    elif 0.28 <= u < 0.54 and state_box["cur_selected"] != "outpost_points":
                        scatter.setSelected(True, clear_all_selected=True); state_box["cur_selected"] = "outpost_points"
                    elif 0.54 <= u < 0.78 and state_box["cur_selected"] != "smooth_vdb":
                        vdb_smooth.setSelected(True, clear_all_selected=True); state_box["cur_selected"] = "smooth_vdb"
                    elif u >= 0.78 and state_box["cur_selected"] != "VOXY_STAGE_OUT":
                        merge.setSelected(True, clear_all_selected=True); state_box["cur_selected"] = "VOXY_STAGE_OUT"

                    try:
                        hou.ui.triggerUpdate()
                    except Exception:
                        pass

                    if u < 0.24:
                        su = smooth(u / 0.24)
                        pos = lerp2(vp_top_hover, [p_noise[0] - 42.0, p_noise[1] - 28.0], su)
                        look_pt = p_noise if su < 0.65 else parm_slider
                        send({"configure": {"metrics_text": f"ACT 1 · REAL HOUDINI 21 SOP NETWORK · CANYON AMP {float(hf_noise.parm('amp').eval()):.1f}m"}})
                        send({
                            "agent_id": "voxy_hou_lead", "name": "Voxy-SOP", "role": "sculpt", "color": "#16B9E6",
                            "space": "window_px", "x": pos[0], "y": pos[1],
                            "look_at": look_pt, "rubber_band_from": p_noise,
                            "mood": "look" if su < 0.60 else "work", "verb": "canyon_noise",
                            "progress": round(su, 2), "radius": 30.0, "ttl_ms": 14000,
                            "signal": {"domain": "dcc", "impression": "sculpt", "subd_level": 1, "badge": "HeightField"},
                        })
                    elif u < 0.78:
                        su = smooth((u - 0.24) / 0.54)
                        split_t = smooth(min(1.0, (u - 0.24) / 0.14))
                        ang = su * math.pi * 2.2
                        vp_ter = [vp_cx - 180.0 + 45.0 * math.cos(ang), vp_cy + 75.0 + 28.0 * math.sin(ang)]
                        vp_pod = [vp_cx + 155.0 + 35.0 * math.sin(ang * 1.2), vp_cy + 15.0 + 32.0 * math.cos(ang)]
                        vp_vdb = [vp_cx + 15.0 + 48.0 * math.cos(ang * 1.3), vp_cy - 115.0 + 24.0 * math.sin(ang)]

                        p_ter = lerp2(p_noise, vp_ter, split_t)
                        p_pod = lerp2(p_scat, [parm_slider[0] + 40.0 * math.sin(ang), parm_slider[1]], split_t) if su < 0.5 else lerp2([parm_slider[0], parm_slider[1]], vp_pod, smooth((su - 0.5) / 0.5))
                        p_v = lerp2(p_vdb, vp_vdb, split_t)

                        send({"configure": {"metrics_text": f"ACT 2 · MULTI-SIZE SWARM (22/18/14px) · PODS {int(scatter.parm('npts').eval())} · VDB L{int(vdb_smooth.parm('iterations').eval())}"}})
                        send({"batch": [
                            {"agent_id": "voxy_hou_lead", "remove": True},
                            {
                                "agent_id": "voxy_terrain", "parent_id": "voxy_hou_lead", "name": "Voxy-HF", "role": "sculpt",
                                "color": "#16B9E6", "space": "window_px", "x": p_ter[0], "y": p_ter[1],
                                "look_at": p_noise if (step // 16) % 2 == 0 else [vp_cx, vp_cy],
                                "handoff_from": p_noise, "rubber_band_from": p_noise,
                                "mood": "work", "verb": f"Amp {float(hf_noise.parm('amp').eval()):.1f}",
                                "progress": round(su, 2), "radius": 22.0, "ttl_ms": 14000,
                                "signal": {"domain": "dcc", "impression": "sculpt", "subd_level": 2, "modifier": "heightfield", "badge": "HeightField"},
                            },
                            {
                                "agent_id": "voxy_scatter", "parent_id": "voxy_hou_lead", "name": "Voxy-Parm", "role": "modifier",
                                "color": "#F59E0B", "space": "window_px", "x": p_pod[0], "y": p_pod[1],
                                "look_at": parm_slider if su < 0.5 else p_scat,
                                "handoff_from": p_scat,
                                "mood": "work", "verb": f"Scatter {int(scatter.parm('npts').eval())}",
                                "progress": round(su, 2), "radius": 18.0, "ttl_ms": 14000,
                                "signal": {"domain": "dcc", "impression": "array", "subd_level": 1, "modifier": "scatter", "badge": "Parms"},
                            },
                            {
                                "agent_id": "voxy_vdb", "parent_id": "voxy_hou_lead", "name": "Scout-VDB", "role": "smooth",
                                "color": "#10B981", "space": "window_px", "x": p_v[0], "y": p_v[1],
                                "look_at": [vp_cx, vp_cy - 60.0],
                                "handoff_from": p_vdb,
                                "mood": "work", "verb": f"VDB L{int(vdb_smooth.parm('iterations').eval())}",
                                "progress": round(su, 2), "radius": 14.0, "ttl_ms": 14000,
                                "signal": {"domain": "dcc", "impression": "smooth", "subd_level": 3, "modifier": "vdbsmooth", "badge": "VDB"},
                            },
                        ]})
                    else:
                        su = smooth((u - 0.78) / 0.22)
                        pos = lerp2([p_merge[0] - 40.0, p_merge[1]], vp_top_hover, smooth(min(1.0, su * 2.2)))
                        send({"configure": {"metrics_text": "HOUDINI 21.0.559 NATIVE UI · SOP + VDB COMPLETE"}})
                        send({"batch": [
                            {"agent_id": "voxy_terrain", "remove": True},
                            {"agent_id": "voxy_scatter", "remove": True},
                            {"agent_id": "voxy_vdb", "remove": True},
                            {
                                "agent_id": "voxy_hou_lead", "name": "Voxy", "color": "#16B9E6",
                                "space": "window_px", "x": pos[0], "y": pos[1],
                                "look_at": [vp_cx, vp_cy],
                                "mood": "happy", "verb": "SOP Complete", "radius": 30.0, "ttl_ms": 14000,
                                "signal": {"domain": "dcc", "impression": "done", "subd_level": 3, "badge": "Cooked"},
                            },
                        ]})

                # Non-blocking timer attached to qt_win so Houdini's main C++ UI_Queue drains EVERY frame!
                tick_timer = _QtC.QTimer(qt_win)
                tick_timer.setInterval(tick_ms)
                tick_timer.timeout.connect(_tick_step)
                qt_win._voxy_tick_timer = tick_timer
                tick_timer.start()
            except Exception as _top_err:
                print(f"[houdini-native] ERROR: {_top_err}", flush=True)
                try:
                    if recording and obs_short:
                        _obs_call(_CFG["dcc_mcp_cli"], f"obs.{obs_short}.obs_control__stop_recording", {})
                except Exception:
                    pass
                if _CFG.get("auto_quit"):
                    os._exit(1)

        _QtC.QTimer.singleShot(2800, _after_ui_settle)

    if hou.qt.mainWindow() is not None:
        _QtC.QTimer.singleShot(1200, _run_houdini_ui_showcase)
    else:
        import hdefereval
        hdefereval.executeDeferred(lambda: _QtC.QTimer.singleShot(1500, _run_houdini_ui_showcase))
else:
    _res = json.dumps({"ok": True, "dcc": "houdini", "build_ms": build_ms, "nodes": len(geo.children()), "recording_path": rec_path})
    print("HOUDINI_VOXY_RESULT " + _res, flush=True)
    if _CFG.get("result_file"):
        pathlib.Path(_CFG["result_file"]).write_text(_res, encoding="utf-8")
    if _CFG.get("auto_quit"):
        os._exit(0)
'''


def main() -> int:
    parser = argparse.ArgumentParser(description="Houdini 21 Authentic Native Multi-Pane Voxy Showcase")
    parser.add_argument("--visual-mode", default="showcase", choices=["fast", "showcase"])
    parser.add_argument("--cursor-style", default="voxy", choices=["voxy", "hexie", "nody", "goop", "classic"])
    parser.add_argument("--skin", default=None)
    parser.add_argument("--obs-record", action="store_true")
    parser.add_argument("--output-dir", default=None)
    parser.add_argument("--width", type=int, default=1920)
    parser.add_argument("--height", type=int, default=1080)
    parser.add_argument("--duration-secs", type=float, default=17.5)
    parser.add_argument("--launch-direct", action="store_true")
    parser.add_argument("--thm-exe", default=DEFAULT_THM_EXE)
    parser.add_argument("--houdini-pkg", default="houdini-21.0.559-thm.2")
    parser.add_argument("--dcc-mcp-cli", default=DEFAULT_DCC_MCP_CLI)
    parser.add_argument("--dcc-buddy-bin", default=DEFAULT_DCC_BUDDY_BIN)
    parser.add_argument("--host-python", default=DEFAULT_HOST_PY)
    parser.add_argument("--print-script", action="store_true")
    args = parser.parse_args()

    res_file = str(pathlib.Path(tempfile.gettempdir()) / f"houdini_voxy_res_{os.getpid()}.json")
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
    script = HOUDINI_NATIVE_SWARM_CODE.replace("__CFG_JSON__", repr(json.dumps(cfg)))
    if args.print_script:
        print(script)
        return 0

    if args.launch_direct:
        tf = tempfile.NamedTemporaryFile("w", suffix=".py", prefix="houdini_voxy_", delete=False, encoding="utf-8")
        tf.write(script)
        tf.close()
        try:
            env = os.environ.copy()
            env["HOUDINI_NO_SPLASH"] = "1"
            cmd = [args.thm_exe, "+p", args.houdini_pkg, "run", "houdinifx", tf.name]
            print(f"[houdini-launcher] Starting Houdini 21 via THM: {' '.join(cmd)}", flush=True)
            proc = subprocess.run(cmd, env=env, check=False)
            if os.path.exists(res_file):
                print(pathlib.Path(res_file).read_text(encoding="utf-8"), flush=True)
            return proc.returncode
        finally:
            for f in (tf.name, res_file):
                try: os.remove(f)
                except OSError: pass

    cli = args.dcc_mcp_cli if pathlib.Path(args.dcc_mcp_cli).exists() else (shutil.which("dcc-mcp-cli") or "dcc-mcp-cli")
    lst = subprocess.run([cli, "--transport", "rest", "list"], capture_output=True, text=True, encoding="utf-8", errors="replace", check=True)
    instances = json.loads([l for l in lst.stdout.splitlines() if l.strip().startswith("{")][-1]).get("instances") or []
    h_inst = next((i for i in instances if i.get("dcc_type") == "houdini"), None)
    if not h_inst:
        raise RuntimeError("No live Houdini instance found. Pass `--launch-direct` or launch Houdini first.")
    short_id = h_inst["instance_short"]
    slug = f"houdini.{short_id}.houdini_scripting__execute_python"
    res = subprocess.run(
        [cli, "--transport", "rest", "call", slug, "--json", json.dumps({"code": script})],
        capture_output=True, text=True, encoding="utf-8", errors="replace", check=True,
    )
    print(res.stdout)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
