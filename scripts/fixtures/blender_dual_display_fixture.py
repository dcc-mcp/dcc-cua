"""Empty disposable scene, stock add-plane shortcut, and read-only input fences."""

import json
import os
from pathlib import Path
import time

import bpy
from bpy_extras.view3d_utils import location_3d_to_region_2d
from mathutils import Quaternion


ROOT = Path(os.environ["DCC_CUA_DUAL_LANE"])
FILE = ROOT / "manual.blend"
if FILE.exists() or bpy.data.filepath:
    raise RuntimeError("A fresh unsaved Blender instance is required")
for item in list(bpy.data.objects):
    bpy.data.objects.remove(item, do_unlink=True)
bpy.context.preferences.view.show_splash = False
bpy.context.preferences.view.language = "en_US"
bpy.context.preferences.filepaths.save_version = 0
for screen in bpy.data.screens:
    for area in screen.areas:
        if area.type == "VIEW_3D":
            view = area.spaces.active.region_3d
            view.view_rotation = Quaternion((2 ** -0.5, 2 ** -0.5, 0, 0))
            view.view_perspective = "ORTHO"
            view.view_distance = 18
            view.view_location = (5, 0, 1)
bpy.ops.wm.save_as_mainfile(filepath=str(FILE))


def viewport(context):
    area = max((area for area in context.window.screen.areas if area.type == "VIEW_3D"),
               key=lambda area: area.width * area.height)
    region = next(region for region in area.regions if region.type == "WINDOW")
    return area, region


def summary(context):
    active = context.view_layer.objects.active
    area, region = viewport(context)
    def pixel(x, y):
        return dict(x=round(region.x + x), y=round(context.window.height - region.y - y))
    state = dict(document=bpy.data.filepath, pid=os.getpid(),
                 objects=sorted(item.name for item in context.scene.objects),
                 selected_objects=sorted(item.name for item in context.selected_objects),
                 mode=context.mode, active=active.name if active else None,
                 saved_mtime_ns=FILE.stat().st_mtime_ns, vertices=0, faces=0,
                 pointer_targets=[pixel(region.width * f, region.height / 2) for f in (.3, .5, .7)])
    if active and active.type == "MESH":
        points = [active.matrix_world @ vertex.co for vertex in active.data.vertices]
        state.update(vertices=len(points), faces=len(active.data.polygons),
                     height=max(p.z for p in points) - min(p.z for p in points), active_x=active.location.x)
    points = []
    for item in context.scene.objects:
        if item.type == "MESH" and item.name.endswith("1"):
            points.extend(location_3d_to_region_2d(region, area.spaces.active.region_3d,
                          item.matrix_world @ vertex.co) for vertex in item.data.vertices)
    if points and all(point is not None for point in points):
        state["selection_box"] = [pixel(min(p.x for p in points) - 12, min(p.y for p in points) - 12),
                                  pixel(max(p.x for p in points) + 12, max(p.y for p in points) + 12)]
    return state


class Readback(bpy.types.Operator):
    bl_idname = "wm.dual_display_readback"
    bl_label = "Record native scene state"

    def execute(self, context):
        state = summary(context)
        state["request"] = (ROOT / "request").read_text(encoding="utf-8")
        temporary = ROOT / "scene.tmp"
        temporary.write_text(json.dumps(state), encoding="utf-8")
        temporary.replace(ROOT / "scene.json")
        return {"FINISHED"}


class PointerReadback(bpy.types.Operator):
    bl_idname = "wm.dual_display_pointer_readback"
    bl_label = "Observe native pointer events"
    held = False

    def invoke(self, context, event):
        context.window_manager.modal_handler_add(self)
        (ROOT / "pointer-ready").touch()
        return {"RUNNING_MODAL"}

    def modal(self, context, event):
        if event.type == "F4" and event.value == "PRESS":
            return {"FINISHED"}
        if event.type == "LEFTMOUSE" and event.value in {"PRESS", "RELEASE"}:
            self.held = event.value == "PRESS"
            kind = "down" if self.held else "up"
        elif event.type in {"MOUSEMOVE", "INBETWEEN_MOUSEMOVE"}:
            kind = "move"
        else:
            return {"PASS_THROUGH"}
        with (ROOT / "pointer.jsonl").open("a", encoding="utf-8") as stream:
            stream.write(json.dumps(dict(event=kind, held=self.held, t_ns=time.monotonic_ns(),
                x=event.mouse_x, y=context.window.height - event.mouse_y, pid=os.getpid())) + "\n")
        return {"RUNNING_MODAL"}


class SelectionFence(bpy.types.Operator):
    bl_idname = "wm.dual_display_deselect"
    bl_label = "Clear the native selection"

    def execute(self, context):
        for item in context.selected_objects:
            item.select_set(False)
        return {"FINISHED"}


bpy.utils.register_class(Readback)
bpy.utils.register_class(PointerReadback)
bpy.utils.register_class(SelectionFence)
keymap = bpy.context.window_manager.keyconfigs.addon.keymaps.new(name="3D View", space_type="VIEW_3D")
keymap.keymap_items.new("wm.dual_display_readback", "F5", "PRESS", head=True)
keymap.keymap_items.new("mesh.primitive_plane_add", "F6", "PRESS", head=True)
keymap.keymap_items.new("wm.dual_display_deselect", "F7", "PRESS", head=True)


def ready():
    (ROOT / "pid").write_text(str(os.getpid()), encoding="utf-8")
    (ROOT / "ready").touch()
    return None


def monitor():
    if (ROOT / "observe-pointer").exists():
        area, region = viewport(bpy.context)
        with bpy.context.temp_override(area=area, region=region):
            bpy.ops.wm.dual_display_pointer_readback("INVOKE_DEFAULT")
        return None
    return 0.05


bpy.app.timers.register(ready, first_interval=0.2)
bpy.app.timers.register(monitor, first_interval=0.5)
