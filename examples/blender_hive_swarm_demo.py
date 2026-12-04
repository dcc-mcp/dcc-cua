#!/usr/bin/env python3
"""Blender 5.1 / 5.2 — Voxy Swarm Cyber-Orbital Outpost (Live SubD + GeoNodes + EEVEE).

Upgraded to DCC-MCP's exclusive default mascot **B · Voxy** (`--cursor-style voxy`,
configurable via `--skin` / `DCC_CUA_SKIN_PATH`), with live DCC Signal Slots
(`subd_level 0..3`, `bevel`, `array`, `light`, `done`), `parent_id` Mother-to-Sub-Agent
split, real 3D->2D projection via `bpy_extras.view3d_utils.location_3d_to_region_2d`,
live per-frame Blender viewport redraws (`DRAW_WIN_SWAP`), and built-in OBS 32.2.1
recording via `scripts/voxy_obs_stage.py`.

Run live GUI showcase + OBS recording:
    "C:\\Program Files\\Blender Foundation\\Blender 5.1\\blender.exe" \\
      --python examples/blender_hive_swarm_demo.py -- \\
      --visual-mode showcase --obs-record --output-dir out/blender
"""

from __future__ import annotations

import argparse
import ctypes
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

REPO_ROOT = pathlib.Path(__file__).resolve().parents[1]
DEFAULT_DCC_BUDDY_BIN = (
    os.environ.get("DCC_BUDDY_BIN")
    or shutil.which("dcc-buddy")
    or shutil.which("dcc-buddy-daemon")
    or str(pathlib.Path.home() / "AppData" / "Local" / "dcc-mcp" / "bin" / ("dcc-buddy.exe" if os.name == "nt" else "dcc-buddy"))
)
DEFAULT_DCC_MCP_CLI = os.environ.get(
    "DCC_MCP_CLI",
    str(pathlib.Path.home() / "AppData" / "Local" / "dcc-mcp" / "bin" / "dcc-mcp-cli.exe"),
)
STAGE_SCRIPT = REPO_ROOT / "scripts" / "voxy_obs_stage.py"
DEFAULT_HOST_PY = os.environ.get("DCC_CUA_HOST_PYTHON", sys.executable)


def parse_args() -> argparse.Namespace:
    argv = sys.argv
    if "--" in argv:
        argv = argv[argv.index("--") + 1 :]
    else:
        argv = []
    parser = argparse.ArgumentParser(description="Blender Voxy Swarm Cyber-Outpost Showcase")
    parser.add_argument("--visual-mode", default="showcase", choices=["fast", "showcase"])
    parser.add_argument("--cursor-style", default="voxy", choices=["voxy", "hexie", "nody", "goop", "classic"])
    parser.add_argument("--skin", default=None, help="Optional dcc-buddy skin preset or JSON path")
    parser.add_argument("--dcc-buddy-bin", default=DEFAULT_DCC_BUDDY_BIN)
    parser.add_argument("--dcc-mcp-cli", default=DEFAULT_DCC_MCP_CLI)
    parser.add_argument("--host-python", default=DEFAULT_HOST_PY)
    parser.add_argument("--obs-record", action="store_true")
    parser.add_argument("--output-dir", default=None)
    parser.add_argument("--width", type=int, default=1920)
    parser.add_argument("--height", type=int, default=1080)
    parser.add_argument("--duration-secs", type=float, default=16.5)
    parser.add_argument("--render-png", default=None)
    parser.add_argument("--save-blend", default=None)
    parser.add_argument("--auto-quit", action="store_true", help="Exit Blender cleanly after showcase completes")
    return parser.parse_args(argv)


def _run_cli_file(cli_bin: str, args: list[str], timeout: float = 30.0) -> tuple[int, str, str]:
    out_tf = tempfile.NamedTemporaryFile(mode="w+b", prefix="dcc_bl_out_", delete=False)
    err_tf = tempfile.NamedTemporaryFile(mode="w+b", prefix="dcc_bl_err_", delete=False)
    op, ep = out_tf.name, err_tf.name
    try:
        with out_tf, err_tf:
            p = subprocess.run(
                [cli_bin, "--transport", "rest", *args],
                stdin=subprocess.DEVNULL, stdout=out_tf, stderr=err_tf, timeout=timeout,
            )
        return (
            p.returncode,
            pathlib.Path(op).read_text(encoding="utf-8", errors="replace"),
            pathlib.Path(ep).read_text(encoding="utf-8", errors="replace"),
        )
    finally:
        for f in (op, ep):
            try:
                os.remove(f)
            except OSError:
                pass


def obs_call(cli_bin: str, slug: str, payload: dict[str, Any]) -> dict[str, Any]:
    rc, out, err = _run_cli_file(cli_bin, ["call", slug, "--json", json.dumps(payload, ensure_ascii=False)])
    if rc != 0:
        raise RuntimeError(f"OBS call {slug} failed: {out}\n{err}")
    data = json.loads(out.strip())
    return data.get("output") if isinstance(data, dict) and isinstance(data.get("output"), dict) else data


def find_obs_short(cli_bin: str) -> str:
    env_short = os.environ.get("VOXY_OBS_SHORT", "").strip()
    if env_short:
        return env_short
    rc, out, err = _run_cli_file(cli_bin, ["list"], timeout=15.0)
    if rc != 0:
        raise RuntimeError(f"dcc-mcp-cli list failed: {out}\n{err}")
    data = json.loads(out.strip())
    insts = data if isinstance(data, list) else data.get("instances", [])
    obs = next((i for i in insts if i.get("dcc_type") == "obs" and i.get("status") == "available"), None)
    if not obs:
        raise RuntimeError("No available OBS instance found")
    return str(obs["instance_short"])


def find_and_size_blender_hwnd(width: int, height: int) -> int:
    if os.name != "nt":
        return 0
    pid = os.getpid()
    found = [0]
    u32 = ctypes.windll.user32

    @ctypes.WINFUNCTYPE(ctypes.c_bool, ctypes.c_void_p, ctypes.c_void_p)
    def enum_cb(hwnd, _lp):
        if not u32.IsWindowVisible(hwnd):
            return True
        wpid = ctypes.c_ulong(0)
        u32.GetWindowThreadProcessId(hwnd, ctypes.byref(wpid))
        if wpid.value == pid:
            buf = ctypes.create_unicode_buffer(256)
            u32.GetWindowTextW(hwnd, buf, 256)
            if "Blender" in buf.value or len(buf.value) > 0:
                found[0] = int(hwnd)
                return False
        return True

    u32.EnumWindows(enum_cb, 0)
    return found[0]


def run_in_blender(args: argparse.Namespace) -> int:
    import bmesh
    import bpy
    from mathutils import Euler, Vector

    t0 = time.perf_counter()
    # Keep default GUI layout when running in showcase mode; only clear default objects!
    if bpy.app.background:
        bpy.ops.wm.read_factory_settings(use_empty=True)
    else:
        for obj in list(bpy.data.objects):
            bpy.data.objects.remove(obj, do_unlink=True)
        for col in list(bpy.data.collections):
            if col.name != "Collection":
                bpy.data.collections.remove(col)

    scene = bpy.context.scene
    engines = [e.identifier for e in bpy.types.RenderSettings.bl_rna.properties["engine"].enum_items]
    scene.render.engine = "BLENDER_EEVEE" if "BLENDER_EEVEE" in engines else "BLENDER_EEVEE_NEXT"
    scene.render.resolution_x = args.width
    scene.render.resolution_y = args.height

    world = scene.world or bpy.data.worlds.new("VoxyStudioWorld")
    scene.world = world
    world.use_nodes = True
    bg = world.node_tree.nodes.get("Background")
    if bg:
        bg.inputs[0].default_value = (0.008, 0.014, 0.028, 1.0)
        bg.inputs[1].default_value = 0.75

    def make_pbr_mat(
        name: str,
        base_rgba: tuple[float, float, float, float],
        metallic: float = 0.72,
        rough: float = 0.26,
        emit_rgba: tuple[float, float, float, float] | None = None,
        emit_strength: float = 0.0,
    ):
        mat = bpy.data.materials.new(name)
        mat.use_nodes = True
        nt = mat.node_tree
        bsdf = nt.nodes.get("Principled BSDF")
        bsdf.inputs["Base Color"].default_value = base_rgba
        bsdf.inputs["Metallic"].default_value = metallic
        bsdf.inputs["Roughness"].default_value = rough
        if emit_rgba and "Emission Color" in bsdf.inputs:
            bsdf.inputs["Emission Color"].default_value = emit_rgba
            bsdf.inputs["Emission Strength"].default_value = emit_strength
        return mat, bsdf

    mat_deck, _ = make_pbr_mat("DeckTitanium", (0.06, 0.09, 0.16, 1.0), metallic=0.78, rough=0.32)
    mat_core, bsdf_core = make_pbr_mat("CoreVoxyCobalt", (0.04, 0.45, 0.86, 1.0), metallic=0.80, rough=0.18, emit_rgba=(0.08, 0.65, 0.96, 1.0), emit_strength=1.2)
    mat_cyan, bsdf_cyan = make_pbr_mat("ConduitVoxyCyan", (0.08, 0.73, 0.90, 1.0), metallic=0.35, rough=0.14, emit_rgba=(0.09, 0.85, 1.0, 1.0), emit_strength=4.5)
    mat_amber, _ = make_pbr_mat("PylonAmber", (0.94, 0.56, 0.08, 1.0), metallic=0.78, rough=0.22, emit_rgba=(1.0, 0.64, 0.12, 1.0), emit_strength=1.4)
    mat_mint, bsdf_mint = make_pbr_mat("GeoPodMint", (0.08, 0.78, 0.56, 1.0), metallic=0.45, rough=0.18, emit_rgba=(0.15, 0.98, 0.68, 1.0), emit_strength=3.6)

    def add_bmesh_obj(name: str, builder_fn, loc=(0.0, 0.0, 0.0), mat=None):
        mesh = bpy.data.meshes.new(name + "_Mesh")
        bm = bmesh.new()
        builder_fn(bm)
        bmesh.ops.recalc_face_normals(bm, faces=bm.faces)
        bm.to_mesh(mesh)
        bm.free()
        for poly in mesh.polygons:
            poly.use_smooth = True
        obj = bpy.data.objects.new(name, mesh)
        obj.location = loc
        scene.collection.objects.link(obj)
        if mat:
            obj.data.materials.append(mat)
        return obj

    # 1. Orbital Landing Deck + Concentric Tech Ring
    deck = add_bmesh_obj(
        "OutpostDeck",
        lambda bm: bmesh.ops.create_cone(bm, cap_ends=True, cap_tris=False, segments=48, radius1=8.8, radius2=8.3, depth=0.48),
        loc=(0, 0, -0.24),
        mat=mat_deck,
    )
    bpy.ops.mesh.primitive_torus_add(major_radius=8.45, minor_radius=0.12, major_segments=64, minor_segments=16, location=(0, 0, 0.02))
    deck_rim = bpy.context.active_object
    deck_rim.name = "DeckCyanRim"
    deck_rim.data.materials.append(mat_cyan)

    # 2. Central SubD Voxy Command Core (live animated SUBSURF + BEVEL modifiers!)
    core = add_bmesh_obj(
        "VoxyCommandCore",
        lambda bm: (
            bmesh.ops.create_cube(bm, size=3.2),
            bmesh.ops.scale(bm, vec=(1.0, 1.0, 1.48), verts=bm.verts),
        ),
        loc=(0, 0, 2.55),
        mat=mat_core,
    )
    mod_bevel = core.modifiers.new("VoxyBevel", type="BEVEL")
    mod_bevel.width = 0.06
    mod_bevel.segments = 2
    mod_subd = core.modifiers.new("VoxySubSurf", type="SUBSURF")
    mod_subd.levels = 0
    mod_subd.render_levels = 3

    # 3. 3 Rotating Neon Cyan Reactor Rings
    rings = []
    for i, (r_maj, z_h, tilt) in enumerate([(3.15, 1.45, 11), (2.65, 2.85, -14), (2.10, 4.25, 12)]):
        bpy.ops.mesh.primitive_torus_add(major_radius=r_maj, minor_radius=0.12, major_segments=56, minor_segments=16, location=(0, 0, z_h))
        ring = bpy.context.active_object
        ring.name = f"ReactorRing_{i}"
        ring.rotation_euler = Euler((math.radians(tilt), math.radians(-tilt * 0.55), 0), "XYZ")
        ring.data.materials.append(mat_cyan)
        rings.append(ring)

    # 4. 4 Surrounding Defense/Docking Pylons + Curved Neon Energy Conduits
    pylons = []
    pylon_anchors = []
    for i in range(4):
        ang = i * (math.pi * 0.5) + math.pi * 0.25
        px, py = 5.4 * math.cos(ang), 5.4 * math.sin(ang)
        pylon_anchors.append((px, py, 2.3))
        pylon = add_bmesh_obj(
            f"DefensePylon_{i}",
            lambda bm: (
                bmesh.ops.create_cube(bm, size=1.45),
                bmesh.ops.scale(bm, vec=(1.0, 1.0, 2.5), verts=bm.verts),
            ),
            loc=(px, py, 1.8),
            mat=mat_amber if i % 2 == 0 else mat_core,
        )
        p_bev = pylon.modifiers.new("PylonBevel", type="BEVEL")
        p_bev.width = 0.08
        p_bev.segments = 2
        pylon.rotation_euler = Euler((0, 0, ang), "XYZ")
        pylons.append((pylon, p_bev))

        crv_data = bpy.data.curves.new(f"EnergyConduit_{i}", type="CURVE")
        crv_data.dimensions = "3D"
        crv_data.bevel_depth = 0.10
        crv_data.bevel_resolution = 6
        spline = crv_data.splines.new("BEZIER")
        spline.bezier_points.add(2)
        pts = [(px * 0.85, py * 0.85, 2.8), (px * 0.48, py * 0.48, 4.6), (px * 0.20, py * 0.20, 3.5)]
        for bp, co in zip(spline.bezier_points, pts):
            bp.co = Vector(co)
            bp.handle_left_type = "AUTO"
            bp.handle_right_type = "AUTO"
        crv_obj = bpy.data.objects.new(f"EnergyConduit_{i}", crv_data)
        crv_obj.data.materials.append(mat_cyan)
        scene.collection.objects.link(crv_obj)

    # 5. Geometry Nodes Procedural 24-Drone Scatter Ring
    scatter_base = add_bmesh_obj(
        "GeoNodesScatterRing",
        lambda bm: bmesh.ops.create_circle(bm, cap_ends=False, segments=24, radius=7.0),
        loc=(0, 0, 0.55),
        mat=mat_mint,
    )
    gn_mod = scatter_base.modifiers.new("VoxyDroneScatter", type="NODES")
    gn_tree = bpy.data.node_groups.new("VoxyDroneScatterTree", "GeometryNodeTree")
    gn_mod.node_group = gn_tree
    gn_tree.interface.new_socket(name="Geometry", in_out="INPUT", socket_type="NodeSocketGeometry")
    gn_tree.interface.new_socket(name="Geometry", in_out="OUTPUT", socket_type="NodeSocketGeometry")
    n_in = gn_tree.nodes.new("NodeGroupInput")
    n_out = gn_tree.nodes.new("NodeGroupOutput")
    n_ico = gn_tree.nodes.new("GeometryNodeMeshIcoSphere")
    n_ico.inputs["Radius"].default_value = 0.28
    n_ico.inputs["Subdivisions"].default_value = 2
    n_inst = gn_tree.nodes.new("GeometryNodeInstanceOnPoints")
    n_setmat = gn_tree.nodes.new("GeometryNodeSetMaterial")
    n_setmat.inputs["Material"].default_value = mat_mint
    gn_tree.links.new(n_in.outputs["Geometry"], n_inst.inputs["Points"])
    gn_tree.links.new(n_ico.outputs["Mesh"], n_inst.inputs["Instance"])
    gn_tree.links.new(n_inst.outputs["Instances"], n_setmat.inputs["Geometry"])
    gn_tree.links.new(n_setmat.outputs["Geometry"], n_out.inputs["Geometry"])

    # 6. 3-Point Studio Neon Lights + Orbiting Camera Rig
    lights = []
    for lname, energy, color, loc, rot in [
        ("KeyLight", 2400, (1.0, 0.96, 0.90), (11, -11, 13), (48, 0, 44)),
        ("FillCyan", 1600, (0.14, 0.80, 1.0), (-12, -9, 9), (58, 0, -54)),
        ("RimCobalt", 2000, (0.38, 0.55, 1.0), (0, 14, 10), (-55, 0, 0)),
    ]:
        ldata = bpy.data.lights.new(lname, type="AREA")
        ldata.energy = energy
        ldata.color = color
        ldata.size = 6.5
        lobj = bpy.data.objects.new(lname, ldata)
        lobj.location = loc
        lobj.rotation_euler = Euler([math.radians(a) for a in rot], "XYZ")
        scene.collection.objects.link(lobj)
        lights.append(ldata)

    cam_pivot = bpy.data.objects.new("CamOrbitPivot", None)
    cam_pivot.location = (0, 0, 2.1)
    scene.collection.objects.link(cam_pivot)

    cam_data = bpy.data.cameras.new("VoxyCam")
    cam_data.lens = 35.0
    cam_obj = bpy.data.objects.new("VoxyCam", cam_data)
    cam_obj.parent = cam_pivot
    cam_obj.location = (0.0, -16.2, 8.0)
    direction = Vector((0, 0, 0.5)) - cam_obj.location
    cam_obj.rotation_euler = direction.to_track_quat("-Z", "Y").to_euler()
    scene.collection.objects.link(cam_obj)
    scene.camera = cam_obj

    # Select VoxyCommandCore so Blender's Properties -> Modifiers panel displays live SubD/Bevel stack!
    bpy.context.view_layer.objects.active = core
    core.select_set(True)

    # Configure Blender 3D Viewport to crisp EEVEE Rendered view through VoxyCam!
    v3d_area = None
    if not bpy.app.background:
        for area in bpy.context.screen.areas:
            if area.type == "VIEW_3D":
                v3d_area = area
                space = area.spaces.active
                space.shading.type = "RENDERED"
                space.shading.use_scene_lights_render = True
                space.shading.use_scene_world_render = True
                space.region_3d.view_perspective = "CAMERA"
                space.overlay.show_floor = False
                space.overlay.show_axis_x = False
                space.overlay.show_axis_y = False
                space.overlay.show_cursor = False
                space.overlay.show_relationship_lines = False
                space.overlay.show_extras = False
                space.overlay.show_wireframes = True
            elif area.type == "PROPERTIES":
                try:
                    area.spaces.active.context = "MODIFIER"
                except Exception:
                    pass

    build_ms = round((time.perf_counter() - t0) * 1000.0, 1)
    summary: dict[str, Any] = {
        "ok": True,
        "dcc": "blender",
        "blender_version": bpy.app.version_string,
        "visual_mode": args.visual_mode,
        "cursor_style": args.cursor_style,
        "build_ms": build_ms,
        "objects": len(bpy.data.objects),
        "geo_nodes_groups": len(bpy.data.node_groups),
        "materials": len(bpy.data.materials),
    }

    if args.visual_mode == "showcase" and not bpy.app.background:
        hwnd = find_and_size_blender_hwnd(args.width, args.height)
        bpy.ops.wm.redraw_timer(type="DRAW_WIN_SWAP", iterations=2)
        if hwnd:
            print(f"ATTEST provider=dcc-cua runtime=1.24.0 pid={os.getpid()} hwnd={hwnd}", flush=True)
            import struct
            import numpy as np

            work_tmp = pathlib.Path(tempfile.mkdtemp(prefix="voxy_blender_"))
            export_frame = work_tmp / "voxy_blender.swmr"
            bg_swmb = work_tmp / "voxy_blender_bg.swmb"
            bg_swmb_tmp = work_tmp / "voxy_blender_bg.tmp.swmb"
            shot_png = work_tmp / "voxy_blender_shot.png"
            stop_file = work_tmp / "stage.stop"
            out_dir = pathlib.Path(args.output_dir) if args.output_dir else (work_tmp / "recordings")
            out_dir.mkdir(parents=True, exist_ok=True)

            # Capture full Blender 5.1.1 GUI (3D EEVEE Viewport + Outliner + Modifiers) -> atomic SWMB BGRA32!
            def capture_blender_swmb() -> None:
                try:
                    bpy.ops.screen.screenshot(filepath=str(shot_png))
                    if not shot_png.exists():
                        return
                    img = bpy.data.images.load(str(shot_png), check_existing=False)
                    w, h = int(img.size[0]), int(img.size[1])
                    if w > 0 and h > 0:
                        buf = np.empty(w * h * 4, dtype=np.float32)
                        img.pixels.foreach_get(buf)
                        rgba = (np.clip(buf.reshape((h, w, 4)), 0.0, 1.0) * 255.0).astype(np.uint8)
                        bgra = np.ascontiguousarray(rgba[::-1, :, [2, 1, 0, 3]])
                        with open(bg_swmb_tmp, "wb") as fh:
                            fh.write(b"SWMB" + struct.pack("<II", w, h) + bgra.tobytes())
                        os.replace(str(bg_swmb_tmp), str(bg_swmb))
                    bpy.data.images.remove(img)
                except Exception as exc:
                    print(f"[blender-showcase] capture warn: {exc}", flush=True)

            capture_blender_swmb()

            stage_proc = None
            obs_short = None
            recording = False
            proc = None
            overlay_target_hwnd = hwnd
            try:
                if args.obs_record:
                    host_py = args.host_python if pathlib.Path(args.host_python).exists() else sys.executable
                    stage_title = f"DCC-CUA Blender Voxy Stage {int(time.time())}"
                    stage_proc = subprocess.Popen(
                        [
                            host_py, str(STAGE_SCRIPT),
                            "--bg-frame", str(bg_swmb),
                            "--overlay-frame", str(export_frame),
                            "--title", stage_title,
                            "--width", str(args.width),
                            "--height", str(args.height),
                            "--fps", "30",
                            "--stop-file", str(stop_file),
                            "--snapshot-bmp", str(out_dir / "blender_stage_probe.bmp"),
                        ],
                        stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                        text=True, encoding="utf-8", bufsize=1,
                    )
                    stage_ready = json.loads(stage_proc.stdout.readline().strip())
                    stage_hwnd = int(stage_ready["hwnd"])
                    overlay_target_hwnd = stage_hwnd
                    print(f"[blender-showcase] stage ready hwnd={stage_hwnd}", flush=True)
                    time.sleep(0.45)

                buddy_bin = args.dcc_buddy_bin if pathlib.Path(args.dcc_buddy_bin).exists() else (shutil.which("dcc-buddy") or shutil.which("dcc-buddy-daemon"))
                if buddy_bin:
                    buddy_cmd = [buddy_bin, "daemon"]
                    if args.skin:
                        buddy_cmd.extend(["--skin", args.skin])
                    proc = subprocess.Popen(
                        buddy_cmd, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                        text=True, encoding="utf-8",
                    )
                    print("[blender-showcase] dcc-buddy daemon launched", flush=True)
                else:
                    print("[blender-showcase] dcc-buddy not found; running headless showcase", flush=True)

                if args.obs_record:
                    obs_short = find_obs_short(args.dcc_mcp_cli)
                    ts_tag = int(time.time())
                    scene_name = f"Voxy Blender Showcase {ts_tag}"
                    try:
                        obs_call(args.dcc_mcp_cli, f"obs.{obs_short}.obs_control__create_scene", {"scene_name": scene_name})
                    except Exception:
                        pass
                    obs_call(args.dcc_mcp_cli, f"obs.{obs_short}.obs_control__set_current_scene", {"scene_name": scene_name})

                    cand = None
                    for _ in range(10):
                        cands = (obs_call(args.dcc_mcp_cli, f"obs.{obs_short}.obs_control__list_window_capture_candidates", {"executable": "python.exe"}).get("context") or {}).get("candidates") or []
                        cand = next((c for c in cands if int(c.get("windowHandle") or 0) == stage_hwnd), None)
                        if cand:
                            break
                        time.sleep(0.3)
                    if not cand:
                        raise RuntimeError(f"OBS candidate not found for stage_hwnd={stage_hwnd}")

                    r = obs_call(
                        args.dcc_mcp_cli,
                        f"obs.{obs_short}.obs_control__create_window_capture_source",
                        {
                            "scene_name": scene_name,
                            "source_name": f"Voxy Blender Stage {ts_tag}",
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
                        cw, ch = int(cand.get("clientWidth") or args.width), int(cand.get("clientHeight") or args.height)
                        s = min(3840.0 / max(1, cw), 2224.0 / max(1, ch))
                        try:
                            obs_call(
                                args.dcc_mcp_cli,
                                f"obs.{obs_short}.obs_control__set_scene_item_transform",
                                {
                                    "scene_name": scene_name,
                                    "scene_item_id": int(iid),
                                    "position": [round(max(0.0, (3840.0 - cw * s) * 0.5), 2), round(max(0.0, (2224.0 - ch * s) * 0.5), 2)],
                                    "scale": [round(s, 4), round(s, 4)],
                                },
                            )
                        except Exception as exc:
                            print(f"[blender-showcase] transform warn: {exc}", flush=True)

                    time.sleep(0.4)
                    obs_call(args.dcc_mcp_cli, f"obs.{obs_short}.obs_control__start_recording", {"output_directory": str(out_dir.resolve())})
                    recording = True
                    print(f"[blender-showcase] OBS recording started -> {out_dir}", flush=True)
                    time.sleep(0.3)

                from bpy_extras.view3d_utils import location_3d_to_region_2d
                region = next((r for r in v3d_area.regions if r.type == "WINDOW"), None) if v3d_area else None
                rv3d = v3d_area.spaces.active.region_3d if v3d_area else None
                win = bpy.context.window

                def proj(pt3) -> list[float]:
                    if region and rv3d and win.width > 0 and win.height > 0:
                        p2 = location_3d_to_region_2d(region, rv3d, Vector(pt3))
                        if p2:
                            nx = (region.x + p2.x) / float(win.width)
                            ny = (win.height - (region.y + p2.y)) / float(win.height)
                            return [
                                round(max(40.0, min(args.width - 40.0, nx * args.width)), 1),
                                round(max(40.0, min(args.height - 40.0, ny * args.height)), 1),
                            ]
                    return [args.width * 0.42, args.height * 0.52]

                latch_x = round((((region.x + region.width * 0.50) / max(1.0, float(win.width))) * args.width) if region else args.width * 0.42, 1)
                latch_y = round((((win.height - (region.y + region.height)) / max(1.0, float(win.height))) * args.height + 24.0) if region else 68.0, 1)

                _buddy_started: set[str] = set()
                _buddy_endpoint = os.environ.get("DCC_BUDDY_ENDPOINT") or (
                    r"\\.\pipe\dcc-buddy-v1" if os.name == "nt" else str(pathlib.Path.home() / ".dcc-mcp" / "buddy.sock")
                )

                def _emit_buddy_frame(event: dict[str, Any]) -> None:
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

                def send(obj: dict[str, Any]) -> None:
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
                            "dcc_type": "blender",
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

                steps = 44
                step_dt = args.duration_secs / float(steps)

                for s in range(steps):
                    t_step0 = time.perf_counter()
                    u = s / float(max(1, steps - 1))

                    # Live 3D Outpost Animation: SubD 0->3 morph, Bevel ramp, GeoNodes pulse, Camera Orbit!
                    subd_lvl = 0 if u < 0.22 else (1 if u < 0.40 else (2 if u < 0.58 else 3))
                    mod_subd.levels = subd_lvl
                    mod_bevel.width = 0.05 + 0.16 * min(1.0, u * 1.4)
                    for pylon, pbev in pylons:
                        pbev.width = 0.06 + 0.14 * min(1.0, u * 1.3)
                    n_ico.inputs["Radius"].default_value = 0.16 + 0.18 * (0.5 + 0.5 * math.sin(u * math.pi * 3.0))
                    scatter_base.rotation_euler.z = u * math.pi * 1.2
                    for idx, ring in enumerate(rings):
                        ring.rotation_euler.z = u * math.pi * (2.5 if idx % 2 == 0 else -2.0)
                    bsdf_cyan.inputs["Emission Strength"].default_value = 2.0 + 4.0 * min(1.0, u * 1.3)
                    bsdf_core.inputs["Emission Strength"].default_value = 0.8 + 1.4 * min(1.0, u * 1.2)
                    cam_pivot.rotation_euler.z = math.radians(-22.0 + 72.0 * u)
                    if v3d_area:
                        v3d_area.spaces.active.overlay.show_wireframes = u < 0.26

                    bpy.context.view_layer.update()
                    bpy.ops.wm.redraw_timer(type="DRAW_WIN_SWAP", iterations=1)
                    if args.obs_record:
                        capture_blender_swmb()

                    p_core = proj((0.0, 0.0, 3.2))
                    p_ring = proj((2.9 * math.cos(u * 5.0), 2.9 * math.sin(u * 5.0), 2.6))
                    p_pylon = proj(pylon_anchors[s % 4])
                    p_geo = proj((6.8 * math.cos(u * 3.5), 6.8 * math.sin(u * 3.5), 0.7))

                    if u < 0.22:
                        k = u / 0.22
                        mx = latch_x + (p_core[0] - latch_x) * k
                        my = (latch_y + 42.0) + (p_core[1] - (latch_y + 42.0)) * k
                        send({"configure": {"metrics_text": f"ACT 1 · MOTHER VOXY (30px) · SUBD 0 CAGE SCAN ({int(k*100)}%)"}})
                        send({
                            "agent_id": "voxy_mother", "name": "Voxy-Lead", "color": "#16B9E6", "space": "window_px",
                            "x": round(mx, 1), "y": round(my, 1), "look_at": p_core,
                            "mood": "look" if k < 0.5 else "work", "verb": "Scan Core", "radius": 30.0, "ttl_ms": 10000,
                            "signal": {"domain": "dcc", "impression": "sculpt", "subd_level": 0, "wireframe": True, "badge": "SubD 0 Cage"},
                        })
                    elif u < 0.82:
                        w_u = (u - 0.22) / 0.60
                        send({"configure": {"metrics_text": f"ACT 2-3 · MULTI-SIZE VOXY SWARM (23/20/16/13px) · SUBD L{subd_lvl} + GEONODES"}})
                        # Spread 4 varied-size Mini-Voxys across 4 clean quadrants around the 3D outpost!
                        batch = [
                            {"agent_id": "voxy_mother", "remove": True},
                            {
                                "agent_id": "voxy_subd", "parent_id": "voxy_mother", "name": "Voxy-SubD", "role": "smooth",
                                "color": "#16B9E6", "space": "window_px",
                                "x": round(max(140.0, p_core[0] - 250.0 + 22.0 * math.cos(w_u * 8.0)), 1),
                                "y": round(max(130.0, p_core[1] - 140.0 + 18.0 * math.sin(w_u * 8.0)), 1),
                                "look_at": p_core, "rubber_band_from": p_core,
                                "mood": "work", "verb": f"SubSurf L{subd_lvl}", "progress": round(w_u, 3),
                                "radius": 23.0, "ttl_ms": 10000,
                                "signal": {"domain": "dcc", "impression": "smooth", "subd_level": subd_lvl, "modifier": "subsurf", "badge": f"SubD L{subd_lvl}"},
                            },
                            {
                                "agent_id": "voxy_bevel", "parent_id": "voxy_mother", "name": "Voxy-Bevel", "role": "modifier",
                                "color": "#0A74DA", "space": "window_px",
                                "x": round(min(args.width * 0.72, p_core[0] + 250.0 + 18.0 * math.sin(w_u * 7.0)), 1),
                                "y": round(max(130.0, p_core[1] - 135.0 + 16.0 * math.cos(w_u * 7.0)), 1),
                                "look_at": p_ring, "rubber_band_from": p_ring,
                                "mood": "work", "verb": "Bevel+Rings", "progress": round(w_u, 3),
                                "radius": 20.0, "ttl_ms": 10000,
                                "signal": {"domain": "dcc", "impression": "bevel", "subd_level": 1, "modifier": "bevel", "badge": "Bevel 0.20"},
                            },
                            {
                                "agent_id": "voxy_geo", "parent_id": "voxy_mother", "name": "Voxy-Geo", "role": "rig",
                                "color": "#149C9C", "space": "window_px",
                                "x": round(min(args.width * 0.72, p_core[0] + 260.0 + 20.0 * math.cos(w_u * 6.0)), 1),
                                "y": round(min(args.height - 140.0, p_core[1] + 185.0 + 16.0 * math.sin(w_u * 6.0)), 1),
                                "look_at": p_geo, "rubber_band_from": p_geo,
                                "mood": "work", "verb": "GeoNodes 24x", "progress": round(w_u, 3),
                                "radius": 16.5, "ttl_ms": 10000,
                                "signal": {"domain": "dcc", "impression": "array", "subd_level": 2, "modifier": "geonodes", "badge": "GeoNodes 24x"},
                            },
                            {
                                "agent_id": "voxy_lux", "parent_id": "voxy_mother", "name": "Scout-Lux", "role": "light",
                                "color": "#F59E0B", "space": "window_px",
                                "x": round(max(140.0, p_core[0] - 255.0 + 18.0 * math.sin(w_u * 6.5)), 1),
                                "y": round(min(args.height - 140.0, p_core[1] + 180.0 + 16.0 * math.cos(w_u * 6.5)), 1),
                                "look_at": p_pylon, "rubber_band_from": p_pylon,
                                "mood": "look" if s % 6 < 2 else "work", "verb": "EEVEE Neon", "progress": round(w_u, 3),
                                "radius": 13.5, "ttl_ms": 10000,
                                "signal": {"domain": "dcc", "impression": "light", "subd_level": 2, "modifier": "eevee", "badge": "EEVEE Bloom"},
                            },
                        ]
                        send({"batch": [{k: v for k, v in ev.items() if v is not None} for ev in batch]})
                    else:
                        send({"configure": {"metrics_text": "ACT 4 · OUTPOST LOCKED · SUBD L3 + GEONODES + EEVEE READY"}})
                        send({"batch": [
                            {"agent_id": "voxy_subd", "remove": True},
                            {"agent_id": "voxy_bevel", "remove": True},
                            {"agent_id": "voxy_geo", "remove": True},
                            {"agent_id": "voxy_lux", "remove": True},
                            {
                                "agent_id": "voxy_mother", "name": "Voxy", "color": "#16B9E6", "space": "window_px",
                                "x": latch_x, "y": latch_y + 62.0, "look_at": p_core,
                                "mood": "happy", "verb": "Outpost OK", "radius": 30.0, "ttl_ms": 10000,
                                "signal": {"domain": "dcc", "impression": "done", "subd_level": 3, "badge": "SubD 3 Ready"},
                            },
                        ]})

                    rem = step_dt - (time.perf_counter() - t_step0)
                    if rem > 0.004:
                        time.sleep(rem)
            finally:
                if recording and obs_short:
                    time.sleep(0.4)
                    stop = obs_call(args.dcc_mcp_cli, f"obs.{obs_short}.obs_control__stop_recording", {})
                    ctx = stop.get("context") or {}
                    rec_path = ctx.get("outputPath") or ctx.get("output_path")
                    summary["recording_path"] = rec_path
                    print(f"BLENDER_SHOWCASE_RECORDING {rec_path}", flush=True)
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

    if args.save_blend:
        pathlib.Path(args.save_blend).parent.mkdir(parents=True, exist_ok=True)
        bpy.ops.wm.save_as_mainfile(filepath=args.save_blend)
        summary["saved_blend"] = args.save_blend

    if args.render_png:
        pathlib.Path(args.render_png).parent.mkdir(parents=True, exist_ok=True)
        scene.render.filepath = args.render_png
        scene.render.image_settings.file_format = "PNG"
        bpy.ops.render.render(write_still=True)
        summary["render_png"] = args.render_png

    print("BLENDER_HIVE_RESULT " + json.dumps(summary), flush=True)
    if args.auto_quit and not bpy.app.background:
        os._exit(0)
    return 0


if __name__ == "__main__":
    raise SystemExit(run_in_blender(parse_args()))
