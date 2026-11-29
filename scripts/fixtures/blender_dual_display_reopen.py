"""Fresh Blender-process validation of baseline and pointer-modified scenes."""

import hashlib
import json
from pathlib import Path
import sys

import bpy


lane = Path(sys.argv[sys.argv.index("--") + 1])
worker = lane.name
height = {"alpha": 1, "bravo": 2}[worker]
expected = {f"{worker[0]}{r}{p}" for r in range(4) for p in range(3)}


def geometry(path):
    bpy.ops.wm.open_mainfile(filepath=str(path), load_ui=False, use_scripts=False)
    parts = {}
    for item in bpy.context.scene.objects:
        if item.type != "MESH" or len(item.data.vertices) != 8 or len(item.data.polygons) != 6:
            raise RuntimeError("Unexpected mesh topology")
        parts[item.name] = dict(points=[list(item.matrix_world @ v.co) for v in item.data.vertices],
                               faces=[list(face.vertices) for face in item.data.polygons])
    return parts


baseline = geometry(lane / "baseline.blend")
if set(baseline) != expected:
    raise RuntimeError("Baseline mesh inventory differs")
for name, part in baseline.items():
    points = part["points"]
    x = 3 * (int(name[-1]) + 1)
    bounds = [[min(p[i] for p in points), max(p[i] for p in points)] for i in range(3)]
    if any(abs(a - b) > 1e-5 for a, b in zip(sum(bounds, []), [x - 1, x + 1, -1, 1, 0, height])):
        raise RuntimeError("Baseline native extrusion or placement differs")
final = geometry(lane / "manual.blend")
result = json.loads((lane.parent / f"pointer-{worker}.result").read_text())
selection = result["pointer"]["box_selected"]
copies = result["pointer"]["copies"]
if len(copies) != 4 or set(final) != expected | set(copies) or expected & set(copies):
    raise RuntimeError("Pointer-modified scene inventory differs")
if any(final[name] != baseline[name] for name in expected):
    raise RuntimeError("Pointer actions changed an original mesh")
for name in copies:
    source = name.removesuffix(".001")
    if source not in selection or final[name]["faces"] != baseline[source]["faces"]:
        raise RuntimeError("Unexpected pointer duplicate")
    for before, after in zip(baseline[source]["points"], final[name]["points"]):
        if any(abs(a - b - delta) > 1e-5 for a, b, delta in zip(after, before, (0, 0, 3))):
            raise RuntimeError("Native duplicate world-space movement differs")
report = dict(passed=True, worker=worker, original_meshes=12, unchanged_originals=12,
              pointer_copies=4, world_z_delta=3, native_height=height,
              baseline_geometry_sha256=hashlib.sha256(json.dumps(baseline, sort_keys=True).encode()).hexdigest(),
              baseline_file_sha256=hashlib.sha256((lane / "baseline.blend").read_bytes()).hexdigest(),
              final_file_sha256=hashlib.sha256((lane / "manual.blend").read_bytes()).hexdigest())
(lane / "reopened.json").write_text(json.dumps(report, indent=2), encoding="utf-8")
print(json.dumps(report))
