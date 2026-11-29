"""Native topology, materials and editability checks for 3ds Max."""

import json
import sys
from collections import Counter
from hashlib import sha256
from math import isclose
from pathlib import Path

HERE = Path(__file__).resolve().parent
RECIPE = json.loads((HERE / "recipe.json").read_text(encoding="utf-8"))["lanes"]


def _need(condition, message):
    if not condition:
        raise AssertionError(message)


def _point(point):
    return float(point.x), float(point.y), float(point.z)


def _digest(data):
    return sha256(json.dumps(data, sort_keys=True, separators=(",", ":")).encode()).hexdigest()


def _bounds(r, node):
    return tuple(_point(point) for point in r.nodeGetBoundingBox(node, r.matrix3(1)))


def _vertices(r, mesh):
    return [_point(r.getVert(mesh, index)) for index in range(1, mesh.numverts + 1)]


def _presentation_handles(r):
    camera = r.getNodeByName("Backpack presentation", exact=True)
    aim = r.getNodeByName("Camera aim", exact=True)
    if camera is None and aim is None:
        return set()
    _need(camera is not None and str(camera.name) == "Backpack presentation" and r.classOf(camera) == r.TargetCamera,
          "Backpack presentation must be the native TargetCamera")
    _need(aim is not None and str(aim.name) == "Camera aim" and r.classOf(aim) == r.TargetObject and camera.target == aim,
          "Camera aim must be the native target of Backpack presentation")
    return {r.getHandleByAnim(node) for node in (camera, aim)}


def _scene_report(r):
    _need(r.xrefs.getXRefFileCount() == 0 and r.objXRefMgr.recordCount == 0, "Scene contains XRefs")
    presentation = _presentation_handles(r)
    objects = [node for node in r.geometry if r.getHandleByAnim(node) not in presentation]
    helpers = [node for node in r.helpers if r.getHandleByAnim(node) not in presentation]
    _need(len(objects) == 41 and len(helpers) == 3, f"Expected 41 parts and three helpers, got {len(objects)}/{len(helpers)}")
    modeled = {r.getHandleByAnim(node) for node in (*objects, *helpers)}
    _need({r.getHandleByAnim(node) for node in r.objects} == modeled | presentation, "Scene has additional nodes outside the three backpacks and presentation pair")
    base_handles = {r.getHandleByAnim(node.baseObject) for node in objects}
    _need(len(base_handles) == len(objects), "Found instanced base geometry")
    reports = {}
    for lane, bag in RECIPE.items():
        design = bag["name"]
        root = r.getNodeByName(f"{design}_Backpack", exact=True)
        _need(root is not None and r.classOf(root) == r.Point and root.parent is None, f"Invalid root for {lane}")
        _need(_point(root.pos) == (bag["center_x"], 0.0, 0.0) or isclose(float(root.pos.x), bag["center_x"], abs_tol=1e-6), f"Wrong lane center for {lane}")
        _need(abs(root.pos.y) < 1e-6 and abs(root.pos.z) < 1e-6, f"Wrong vertical or depth offset on {lane}")
        _need(int(r.getUserProp(root, "nextStage")) == 24, f"Incomplete stage sequence for {lane}")
        parts = {f"{design}_{stage['name']}": stage for stage in bag["stages"] if stage["kind"] == "part"}
        children = sorted(root.children, key=lambda node: str(node.name))
        _need(set(parts) == {str(node.name) for node in children}, f"Wrong part set for {lane}")
        extents, signatures = [], []
        material_counts, bases, modifiers = Counter(), Counter(), Counter()
        faces_total = 0
        for node in children:
            name = str(node.name)
            stage = parts[name]
            expected_material = f"{design}_{stage['material']}"
            material = node.material
            _need(material is not None and str(material.name) == expected_material, f"Wrong material on {name}")
            expected_rgb = tuple(round(channel * 255) for channel in bag["materials"][stage["material"]])
            rgb = tuple(round(getattr(material.diffuse, component)) for component in "rgb")
            _need(rgb == expected_rgb, f"Wrong diffuse color on {name}: {rgb}")
            material_counts[expected_material] += 1
            base = str(r.classOf(node.baseObject))
            _need(base.casefold() in {"box", "cylinder", "torus", "editable_poly"}, f"Unexpected native type {base} on {name}")
            bases[base] += 1
            stack = tuple((str(mod.name), str(r.classOf(mod)), round(float(mod.amount), 6)) for mod in node.modifiers)
            _need(all(kind.casefold() in {"chamfer", "chamfermod"} and amount > 0 for _, kind, amount in stack), f"Unexpected modifier stack on {name}")
            modifiers.update(kind for _, kind, _ in stack)
            mesh = r.snapshotAsMesh(node)
            vertices = _vertices(r, mesh)
            faces = [tuple(int(i) for i in _point(r.getFace(mesh, f))) for f in range(1, mesh.numfaces + 1)]
            incidence = Counter()
            for a, b, c in faces:
                _need(len({a, b, c}) == 3, f"Degenerate face indices on {name}")
                incidence.update(tuple(sorted(edge)) for edge in ((a, b), (b, c), (c, a)))
            _need(all(count == 2 for count in incidence.values()), f"Open or nonmanifold evaluated mesh on {name}")
            faces_total += len(faces)
            bounds = _bounds(r, node)
            extents.append(bounds)
            signatures.append((name, base, stack, rgb, [[round(x, 5) for x in point] for point in vertices], faces, bounds))
            if stage["name"] in {"Shield", "Keel", "Cassette"}:
                _need(bounds[0][1] < -.55, f"Main front panel faces the wrong direction on {name}")
        low = tuple(min(box[0][i] for box in extents) for i in range(3))
        high = tuple(max(box[1][i] for box in extents) for i in range(3))
        width, depth, height = (b - a for a, b in zip(low, high))
        _need(1.98 < width < 2.53 and 3.57 < height < 4.0 and 1.15 < depth < 1.76, f"Unexpected dimensions on {design}: {(width, depth, height)}")
        _need(.015 < low[2] < .10 and low[1] < -.65 and high[1] > .5, f"Unexpected floor or depth axes on {design}")
        reports[lane] = {
            "design": design, "parts": len(children), "triangles": faces_total,
            "width_depth_height": [round(value, 4) for value in (width, depth, height)],
            "bounds_min_max": [low, high], "materials": dict(material_counts),
            "base_types": dict(bases), "modifiers": dict(modifiers), "signature": _digest(signatures),
        }
    _need(len({bag["signature"] for bag in reports.values()}) == 3, "Repeated lane signature")
    return reports, bool(presentation)


def _reopen(r, scene):
    _need("max_steps" not in sys.modules and not list(r.objects), "Reopen did not start independently")
    original = sha256(scene.read_bytes()).hexdigest()
    _need(r.loadMaxFile(str(scene), quiet=True), "Max could not reopen the scene")
    reports, presentation = _scene_report(r)
    for lane, bag in RECIPE.items():
        shell = r.getNodeByName(f"{bag['name']}_Shell", exact=True)
        modifier, = shell.modifiers
        value = float(modifier.amount)
        points = _vertices(r, r.snapshotAsMesh(shell))
        try:
            modifier.amount = value * .73
            _need(abs(float(modifier.amount) - value) > 1e-5, f"Chamfer plug did not mutate for {lane}")
            _need(_vertices(r, r.snapshotAsMesh(shell)) != points, f"Saved chamfer no longer drives shell geometry for {lane}")
        finally:
            modifier.amount = value
        _need(_vertices(r, r.snapshotAsMesh(shell)) == points, f"Chamfer undo did not restore {lane}")
        reports[lane]["reopen_live_modifier"] = str(modifier.name)
    _need(original == sha256(scene.read_bytes()).hexdigest(), "Independent verifier wrote to the scene")
    return {"lanes": reports, "presentation_camera": presentation, "scene_sha256": original}
