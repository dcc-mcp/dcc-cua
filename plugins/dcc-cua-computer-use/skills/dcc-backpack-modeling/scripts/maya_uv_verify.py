"""Audit Maya topology, triangulated UV Jacobians, overlaps and UDIM bounds."""

from __future__ import annotations

import argparse
import hashlib
import json
import math
from pathlib import Path
from tempfile import NamedTemporaryFile

try:
    from maya import cmds
    from maya.api import OpenMaya as om
except ImportError:  # Pure helpers remain testable outside mayapy.
    cmds = None
    om = None


_EPSILON = 1e-10
_UDIM_COLUMNS = 10
_UDIM_ROWS = 100


def _subtract(a, b):
    return tuple(a[index] - b[index] for index in range(3))


def _cross(a, b):
    return (
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    )


def _dot(a, b):
    return sum(a[index] * b[index] for index in range(3))


def _length(vector):
    return math.sqrt(_dot(vector, vector))


def _triangle_area(points):
    return _length(_cross(_subtract(points[1], points[0]), _subtract(points[2], points[0]))) * 0.5


def _cross2(a, b, c):
    return (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])


def _polygon_area(polygon):
    return sum(
        polygon[index][0] * polygon[(index + 1) % len(polygon)][1]
        - polygon[(index + 1) % len(polygon)][0] * polygon[index][1]
        for index in range(len(polygon))
    ) * 0.5


def _weighted_percentile(samples, percentile):
    weighted = sorted((value, weight) for value, weight in samples if weight > _EPSILON)
    if not weighted:
        return None
    total = sum(weight for _, weight in weighted)
    target = total * percentile
    cumulative = 0.0
    for value, weight in weighted:
        cumulative += weight
        if cumulative >= target:
            return value
    return weighted[-1][0]


def _polygon_distance(first, second):
    """Return the minimum 2D distance between two disjoint convex polygons."""
    def point_segment(point, start, end):
        edge = (end[0] - start[0], end[1] - start[1])
        squared = edge[0] * edge[0] + edge[1] * edge[1]
        if squared <= _EPSILON:
            return math.dist(point, start)
        offset = (point[0] - start[0], point[1] - start[1])
        amount = max(0.0, min(1.0, (offset[0] * edge[0] + offset[1] * edge[1]) / squared))
        closest = (start[0] + edge[0] * amount, start[1] + edge[1] * amount)
        return math.dist(point, closest)

    distances = [
        point_segment(point, second[index], second[(index + 1) % len(second)])
        for point in first for index in range(len(second))
    ]
    distances.extend(
        point_segment(point, first[index], first[(index + 1) % len(first)])
        for point in second for index in range(len(first))
    )
    return min(distances)


def _clip_polygon(subject, clip):
    orientation = 1.0 if _polygon_area(clip) >= 0.0 else -1.0
    output = list(subject)
    for index, start in enumerate(clip):
        end = clip[(index + 1) % len(clip)]
        source = output
        output = []
        if not source:
            break
        previous = source[-1]
        previous_inside = _cross2(start, end, previous) * orientation >= -_EPSILON
        for current in source:
            current_inside = _cross2(start, end, current) * orientation >= -_EPSILON
            if current_inside != previous_inside:
                previous_cross = _cross2(start, end, previous)
                current_cross = _cross2(start, end, current)
                denominator = previous_cross - current_cross
                if abs(denominator) > _EPSILON:
                    amount = previous_cross / denominator
                    output.append((
                        previous[0] + (current[0] - previous[0]) * amount,
                        previous[1] + (current[1] - previous[1]) * amount,
                    ))
            if current_inside:
                output.append(current)
            previous, previous_inside = current, current_inside
    return output


def triangle_overlap_area(first, second):
    """Return the positive-area intersection of two UV triangles."""
    return abs(_polygon_area(_clip_polygon(first, second)))


def jacobian_metrics(points, uvs):
    """Return determinant, singular-value anisotropy and UV scale per 3D unit."""
    edge_a = _subtract(points[1], points[0])
    edge_b = _subtract(points[2], points[0])
    edge_length = _length(edge_a)
    normal = _cross(edge_a, edge_b)
    normal_length = _length(normal)
    if edge_length <= _EPSILON or normal_length <= _EPSILON:
        return None
    axis_x = tuple(component / edge_length for component in edge_a)
    axis_plane = tuple(component / normal_length for component in normal)
    axis_y = _cross(axis_plane, axis_x)
    local_x = _dot(edge_b, axis_x)
    local_y = _dot(edge_b, axis_y)
    determinant_local = edge_length * local_y
    if abs(determinant_local) <= _EPSILON:
        return None

    uv_a = (uvs[1][0] - uvs[0][0], uvs[1][1] - uvs[0][1])
    uv_b = (uvs[2][0] - uvs[0][0], uvs[2][1] - uvs[0][1])
    j00 = uv_a[0] / edge_length
    j10 = uv_a[1] / edge_length
    j01 = (uv_b[0] - uv_a[0] * local_x / edge_length) / local_y
    j11 = (uv_b[1] - uv_a[1] * local_x / edge_length) / local_y
    determinant = j00 * j11 - j01 * j10
    scale = max(abs(j00), abs(j01), abs(j10), abs(j11))
    if scale == 0.0:
        anisotropy = math.inf
    else:
        scaled_determinant = determinant / (scale * scale)
        frobenius = ((j00 / scale) ** 2 + (j01 / scale) ** 2
                     + (j10 / scale) ** 2 + (j11 / scale) ** 2)
        discriminant = max(
            0.0,
            frobenius * frobenius - 4.0 * scaled_determinant * scaled_determinant,
        )
        largest_squared = (frobenius + math.sqrt(discriminant)) * 0.5
        if abs(scaled_determinant) <= _EPSILON:
            anisotropy = math.inf
        else:
            anisotropy = largest_squared / abs(scaled_determinant)
    return determinant, anisotropy, math.sqrt(abs(determinant))


def _tile(u_value, v_value):
    return 1001 + int(math.floor(u_value)) + 10 * int(math.floor(v_value))


def _tile_coordinates(u_value, v_value):
    return int(math.floor(u_value)), int(math.floor(v_value))


def _tile_uv_extent_is_valid(triangle_uvs):
    return (
        min(point[0] for point in triangle_uvs) >= -_EPSILON
        and max(point[0] for point in triangle_uvs) <= _UDIM_COLUMNS + _EPSILON
        and min(point[1] for point in triangle_uvs) >= -_EPSILON
        and max(point[1] for point in triangle_uvs) <= _UDIM_ROWS + _EPSILON
    )


def _tile_uv_triangles(triangle_uvs):
    """Return tiles occupied by positive UV area, excluding boundary contact."""
    if not _tile_uv_extent_is_valid(triangle_uvs):
        return []
    minimum_u = min(point[0] for point in triangle_uvs)
    maximum_u = max(point[0] for point in triangle_uvs)
    minimum_v = min(point[1] for point in triangle_uvs)
    maximum_v = max(point[1] for point in triangle_uvs)
    occupied = []
    first_u = max(0, math.floor(minimum_u))
    last_u = min(_UDIM_COLUMNS - 1, math.floor(maximum_u))
    first_v = max(0, math.floor(minimum_v))
    last_v = min(_UDIM_ROWS - 1, math.floor(maximum_v))
    for tile_v in range(first_v, last_v + 1):
        for tile_u in range(first_u, last_u + 1):
            tile = (
                (tile_u, tile_v),
                (tile_u + 1, tile_v),
                (tile_u + 1, tile_v + 1),
                (tile_u, tile_v + 1),
            )
            if abs(_polygon_area(_clip_polygon(triangle_uvs, tile))) > _EPSILON:
                occupied.append((tile_u, tile_v))
    return occupied


def _invalid_udim_bounds(bounds):
    return bool(
        bounds
        and (
            bounds[0] < -1e-6
            or bounds[1] > _UDIM_COLUMNS + 1e-6
            or bounds[2] < -1e-6
            or bounds[3] > _UDIM_ROWS + 1e-6
        )
    )


def _safe_json_number(value):
    if value is None or not math.isfinite(value):
        return None
    return value


def _metric_status(value):
    if value is None:
        return "missing"
    if not math.isfinite(value):
        return "non_finite"
    return "ok"


def _dag_path_is_visible(shape):
    selection = om.MSelectionList()
    selection.add(shape)
    return bool(selection.getDagPath(0).isVisible())


def _shape_names(requested, all_visible):
    nodes = requested or (
        None if all_visible else cmds.ls(selection=True, long=True, allPaths=True)
    )
    if nodes is None:
        nodes = cmds.ls(type="mesh", long=True, allPaths=True, dagObjects=True)
    elif isinstance(nodes, str):
        nodes = [nodes]
    elif not nodes:
        raise ValueError("select at least one mesh transform, pass --meshes, or use --all-visible")

    shapes = set()
    for node in nodes:
        matches = cmds.ls(node, long=True, allPaths=True) or []
        if not matches:
            raise ValueError(f"mesh scope name did not resolve: {node!r}")
        node_shapes = set()
        for match in matches:
            if cmds.nodeType(match) == "mesh":
                node_shapes.add(match)
            else:
                descendants = cmds.listRelatives(
                    match,
                    allDescendents=True,
                    type="mesh",
                    noIntermediate=True,
                    fullPath=True,
                ) or []
                for descendant in descendants:
                    node_shapes.update(cmds.ls(descendant, long=True, allPaths=True) or [])
        if not node_shapes:
            raise ValueError(f"mesh scope name contains no polygon mesh: {node!r}")
        shapes.update(node_shapes)
    result = []
    for shape in sorted(shapes):
        if cmds.getAttr(shape + ".intermediateObject"):
            continue
        if all_visible:
            if not _dag_path_is_visible(shape):
                continue
        result.append(shape)
    if not result:
        raise ValueError("the selected scope contains no visible polygon mesh")
    return result


def _mesh_report(shape, uv_set, resolution):
    selection = om.MSelectionList()
    selection.add(shape)
    mesh = om.MFnMesh(selection.getDagPath(0))
    set_names = list(mesh.getUVSetNames())
    active_set = uv_set or (cmds.polyUVSet(shape, query=True, currentUVSet=True) or [None])[0]
    if active_set not in set_names:
        raise ValueError(f"{shape} has no UV set named {active_set!r}")

    points = mesh.getPoints(om.MSpace.kWorld)
    face_counts, face_vertices = mesh.getVertices()
    uv_counts, uv_ids = mesh.getAssignedUVs(active_set)
    triangle_counts, triangle_vertices = mesh.getTriangles()
    all_u, all_v = mesh.getUVs(active_set)
    coordinates = [(float(all_u[index]), float(all_v[index])) for index in range(len(all_u))]
    face_offsets = [0]
    for count in face_counts:
        face_offsets.append(face_offsets[-1] + count)
    uv_offsets = [0]
    for count in uv_counts:
        uv_offsets.append(uv_offsets[-1] + count)
    triangle_offset = 0
    topology_aspects = []
    jacobians = []
    triangles = []
    used_uv_ids = set()
    occupied_tiles = set()
    missing_uv_faces = 0
    collapsed_topology_faces = 0
    non_finite_uv_triangles = 0
    degenerate_uv_triangles = 0
    degenerate_3d_triangles = 0
    cross_tile_triangles = 0
    invalid_udim_triangles = 0
    non_finite_jacobian_triangles = 0
    negative_triangles = 0

    for face_index in range(len(face_counts)):
        face = list(face_vertices[face_offsets[face_index]:face_offsets[face_index + 1]])
        face_uv_ids = list(uv_ids[uv_offsets[face_index]:uv_offsets[face_index + 1]])
        if uv_counts[face_index] != face_counts[face_index]:
            missing_uv_faces += 1

        face_points = [tuple(points[index]) for index in face]
        edges = [
            _length(_subtract(face_points[(index + 1) % len(face_points)], face_points[index]))
            for index in range(len(face_points))
        ]
        face_triangles = int(triangle_counts[face_index])
        triangle_faces = [
            list(triangle_vertices[triangle_offset + index * 3:triangle_offset + index * 3 + 3])
            for index in range(face_triangles)
        ]
        triangle_offset += face_triangles * 3
        face_area = sum(_triangle_area([tuple(points[index]) for index in triangle])
                        for triangle in triangle_faces)
        if (
            min(edges) > 0.0
            and math.isfinite(min(edges))
            and math.isfinite(face_area)
            and face_area > 0.0
        ):
            topology_aspects.append((max(edges) / min(edges), face_area))
        else:
            collapsed_topology_faces += 1

        if len(face_uv_ids) != len(face):
            continue
        used_uv_ids.update(face_uv_ids)
        uv_by_vertex = {vertex: coordinates[uv_id] for vertex, uv_id in zip(face, face_uv_ids)}
        for triangle in triangle_faces:
            triangle_points = [tuple(points[index]) for index in triangle]
            if any(index not in uv_by_vertex for index in triangle):
                continue
            triangle_uvs = [uv_by_vertex[index] for index in triangle]
            if not all(math.isfinite(value) for uv in triangle_uvs for value in uv):
                non_finite_uv_triangles += 1
                continue
            uv_area = abs(_polygon_area(triangle_uvs))
            if uv_area <= _EPSILON:
                degenerate_uv_triangles += 1
                continue
            tile_extent_valid = _tile_uv_extent_is_valid(triangle_uvs)
            triangle_tiles = _tile_uv_triangles(triangle_uvs)
            if not tile_extent_valid:
                invalid_udim_triangles += 1
            occupied_tiles.update(triangle_tiles)
            if len(triangle_tiles) > 1:
                cross_tile_triangles += 1
            metrics = jacobian_metrics(triangle_points, triangle_uvs)
            if len(triangle_tiles) != 1:
                triangle_tile = None
                tile_local_uvs = None
            else:
                triangle_tile = triangle_tiles[0]
                tile_local_uvs = [
                    (u_value - triangle_tile[0], v_value - triangle_tile[1])
                    for u_value, v_value in triangle_uvs
                ]
            texel_density = None
            if metrics is None:
                degenerate_3d_triangles += 1
            else:
                determinant, anisotropy, uv_scale = metrics
                if determinant < 0.0:
                    negative_triangles += 1
                if not math.isfinite(anisotropy) or not math.isfinite(uv_scale):
                    non_finite_jacobian_triangles += 1
                jacobians.append((anisotropy, _triangle_area(triangle_points)))
                texel_density = uv_scale * resolution
            triangles.append({
                "mesh": shape,
                "face": face_index,
                "tile": triangle_tile,
                "uv": tile_local_uvs,
                "global_uv": triangle_uvs,
                "tiles": triangle_tiles,
                "texel_density": texel_density,
                "weight": _triangle_area(triangle_points),
            })

    bounds = None
    used_coordinates = [
        coordinates[uv_id]
        for uv_id in sorted(used_uv_ids)
        if all(math.isfinite(value) for value in coordinates[uv_id])
    ]
    if used_coordinates:
        bounds = [min(value[0] for value in used_coordinates), max(value[0] for value in used_coordinates),
                  min(value[1] for value in used_coordinates), max(value[1] for value in used_coordinates)]
        tiles = sorted(1001 + tile_u + 10 * tile_v for tile_u, tile_v in occupied_tiles)
    else:
        tiles = []
    density = [
        (triangle["texel_density"], triangle["weight"])
        for triangle in triangles
        if triangle["texel_density"] is not None
    ]
    topology_p95 = _weighted_percentile(topology_aspects, 0.95)
    jacobian_p95 = _weighted_percentile(jacobians, 0.95)
    density_p05 = _weighted_percentile(density, 0.05)
    density_p50 = _weighted_percentile(density, 0.50)
    density_p95 = _weighted_percentile(density, 0.95)
    return {
        "mesh": shape,
        "uv_set": active_set,
        "faces": int(mesh.numPolygons),
        "triangles": len(triangles),
        "missing_uv_faces": missing_uv_faces,
        "collapsed_topology_faces": collapsed_topology_faces,
        "non_finite_uv_triangles": non_finite_uv_triangles,
        "degenerate_uv_triangles": degenerate_uv_triangles,
        "degenerate_3d_triangles": degenerate_3d_triangles,
        "cross_tile_uv_triangles": cross_tile_triangles,
        "invalid_udim_triangles": invalid_udim_triangles,
        "non_finite_jacobian_triangles": non_finite_jacobian_triangles,
        "negative_orientation_triangles": negative_triangles,
        "uv_bounds": bounds,
        "udim_tiles": tiles,
        "topology_aspect_area_weighted_p95": _safe_json_number(topology_p95),
        "topology_aspect_status": _metric_status(topology_p95),
        "jacobian_anisotropy_area_weighted_p95": _safe_json_number(jacobian_p95),
        "jacobian_anisotropy_status": _metric_status(jacobian_p95),
        "texel_density": {
            "p05": _safe_json_number(density_p05),
            "p50": _safe_json_number(density_p50),
            "p95": _safe_json_number(density_p95),
            "status": (
                "ok" if all(
                    value is not None and math.isfinite(value)
                    for value in (density_p05, density_p50, density_p95)
                ) else "invalid"
            ),
        },
    }, triangles


def _uv_relations(triangles, padding_pixels, resolution, sample_limit=40):
    padding_uv = padding_pixels / resolution
    comparable = []
    for triangle in triangles:
        if triangle["uv"] is not None:
            comparable.append(triangle)
            continue
        for tile_u, tile_v in triangle.get("tiles", []):
            tile = (
                (tile_u, tile_v),
                (tile_u + 1, tile_v),
                (tile_u + 1, tile_v + 1),
                (tile_u, tile_v + 1),
            )
            clipped = _clip_polygon(triangle["global_uv"], tile)
            if len(clipped) < 3 or abs(_polygon_area(clipped)) <= _EPSILON:
                continue
            comparable.append({
                **triangle,
                "tile": (tile_u, tile_v),
                "uv": [(u_value - tile_u, v_value - tile_v) for u_value, v_value in clipped],
            })
    ordered = sorted(
        comparable,
        key=lambda triangle: (triangle["tile"], min(point[0] for point in triangle["uv"])),
    )
    overlaps = []
    padding_violations = []
    within_count = 0
    cross_count = 0
    padding_violation_count = 0
    active = []
    current_tile = None
    for current in ordered:
        if current["tile"] != current_tile:
            active = []
            current_tile = current["tile"]
        current_bounds = (
            min(point[0] for point in current["uv"]), max(point[0] for point in current["uv"]),
            min(point[1] for point in current["uv"]), max(point[1] for point in current["uv"]),
        )
        active = [other for other in active if other[0][1] + padding_uv >= current_bounds[0]]
        for other_bounds, other in active:
            shared_mesh = other["mesh"] == current["mesh"]
            separation_x = max(other_bounds[0] - current_bounds[1], current_bounds[0] - other_bounds[1])
            separation_y = max(other_bounds[2] - current_bounds[3], current_bounds[2] - other_bounds[3])
            if separation_x > _EPSILON or separation_y > _EPSILON:
                if not shared_mesh and math.hypot(max(0.0, separation_x), max(0.0, separation_y)) < padding_uv:
                    if _polygon_distance(current["uv"], other["uv"]) < padding_uv:
                        padding_violation_count += 1
                        if len(padding_violations) < sample_limit:
                            padding_violations.append({"mesh": current["mesh"], "otherMesh": other["mesh"], "face": current["face"], "otherFace": other["face"]})
                continue
            area = triangle_overlap_area(current["uv"], other["uv"])
            if area <= _EPSILON:
                if not shared_mesh and _polygon_distance(current["uv"], other["uv"]) < padding_uv:
                    padding_violation_count += 1
                    if len(padding_violations) < sample_limit:
                        padding_violations.append({"mesh": current["mesh"], "otherMesh": other["mesh"], "face": current["face"], "otherFace": other["face"]})
                continue
            if shared_mesh:
                within_count += 1
            else:
                cross_count += 1
            if len(overlaps) < sample_limit:
                overlaps.append({"mesh": current["mesh"], "otherMesh": other["mesh"], "face": current["face"], "otherFace": other["face"], "area": area})
        active.append((current_bounds, current))
    return {
        "within_mesh_positive_area": within_count,
        "cross_mesh_positive_area": cross_count,
        "padding_pixels_required": padding_pixels,
        "cross_mesh_padding_violations": padding_violation_count,
        "overlap_samples": overlaps,
        "padding_samples": padding_violations,
    }


def _native_overlap_faces(shapes, uv_set=None):
    previous = cmds.ls(selection=True, flatten=True) or []
    previous_uv_sets = {}
    try:
        if uv_set:
            for shape in shapes:
                current_set = (cmds.polyUVSet(shape, query=True, currentUVSet=True) or [None])[0]
                if current_set is None:
                    raise ValueError(f"{shape} has no current UV set")
                previous_uv_sets[shape] = current_set
                if current_set != uv_set:
                    cmds.polyUVSet(shape, currentUVSet=True, uvSet=uv_set)
        cmds.select([shape + ".map[*]" for shape in shapes], replace=True)
        return sorted(cmds.polyUVOverlap(overlappingComponents=True) or [])
    finally:
        try:
            for shape, previous_set in previous_uv_sets.items():
                cmds.polyUVSet(shape, currentUVSet=True, uvSet=previous_set)
        finally:
            if previous:
                cmds.select(previous, replace=True)
            else:
                cmds.select(clear=True)


def audit(shapes, resolution=2048, padding_pixels=16, uv_set=None, aspect_limit=None,
          jacobian_limit=None, texel_spread_limit=None, sample_limit=40):
    if cmds is None or om is None:
        raise RuntimeError("Run this verifier with mayapy")
    if not shapes:
        raise ValueError("audit requires at least one polygon mesh")
    if resolution <= 0 or padding_pixels < 0 or sample_limit <= 0:
        raise ValueError("resolution and sample limit must be positive and padding cannot be negative")
    if aspect_limit is not None and (not math.isfinite(aspect_limit) or aspect_limit <= 0.0):
        raise ValueError("aspect limit must be finite and positive")
    if jacobian_limit is not None and (not math.isfinite(jacobian_limit) or jacobian_limit <= 0.0):
        raise ValueError("Jacobian limit must be finite and positive")
    if texel_spread_limit is not None and (
        not math.isfinite(texel_spread_limit) or texel_spread_limit < 0.0
    ):
        raise ValueError("texel spread limit must be finite and non-negative")
    reports = []
    triangles = []
    for shape in shapes:
        report, mesh_triangles = _mesh_report(shape, uv_set, resolution)
        reports.append(report)
        triangles.extend(mesh_triangles)

    bounds = [min(report["uv_bounds"][0] for report in reports if report["uv_bounds"]),
              max(report["uv_bounds"][1] for report in reports if report["uv_bounds"]),
              min(report["uv_bounds"][2] for report in reports if report["uv_bounds"]),
              max(report["uv_bounds"][3] for report in reports if report["uv_bounds"])] \
        if any(report["uv_bounds"] for report in reports) else None
    udims = sorted({tile for report in reports for tile in report["udim_tiles"]})
    invalid_udim = _invalid_udim_bounds(bounds)
    missing_uv = sum(report["missing_uv_faces"] for report in reports)
    collapsed_topology = sum(report["collapsed_topology_faces"] for report in reports)
    non_finite_uv = sum(report["non_finite_uv_triangles"] for report in reports)
    degenerate_uv = sum(report["degenerate_uv_triangles"] for report in reports)
    degenerate_3d = sum(report["degenerate_3d_triangles"] for report in reports)
    cross_tile_uv = sum(report["cross_tile_uv_triangles"] for report in reports)
    invalid_udim_triangles = sum(report["invalid_udim_triangles"] for report in reports)
    non_finite_jacobian = sum(report["non_finite_jacobian_triangles"] for report in reports)
    negative_orientation = sum(report["negative_orientation_triangles"] for report in reports)
    density_samples = [(triangle["texel_density"], triangle["weight"]) for triangle in triangles]
    p05 = _weighted_percentile(density_samples, 0.05)
    p50 = _weighted_percentile(density_samples, 0.50)
    p95 = _weighted_percentile(density_samples, 0.95)
    texel_spread = (
        (p95 - p05) / p50
        if p50 is not None and p50 > 0.0 and p95 is not None and p05 is not None
        and all(math.isfinite(value) for value in (p05, p50, p95))
        else None
    )
    relations = _uv_relations(triangles, padding_pixels, resolution, sample_limit)
    native_overlaps = _native_overlap_faces(shapes, uv_set)
    topology_values = [report["topology_aspect_area_weighted_p95"] for report in reports]
    jacobian_values = [report["jacobian_anisotropy_area_weighted_p95"] for report in reports]
    automated_pass = (
        missing_uv == 0 and collapsed_topology == 0
        and degenerate_uv == 0 and degenerate_3d == 0
        and non_finite_uv == 0
        and cross_tile_uv == 0 and invalid_udim_triangles == 0
        and non_finite_jacobian == 0
        and negative_orientation == 0 and not invalid_udim and not native_overlaps
        and relations["within_mesh_positive_area"] == 0
        and relations["cross_mesh_positive_area"] == 0
        and relations["cross_mesh_padding_violations"] == 0
        and (aspect_limit is None or all(value is not None and value <= aspect_limit for value in topology_values))
        and (jacobian_limit is None or all(value is not None and value <= jacobian_limit for value in jacobian_values))
        and (texel_spread_limit is None or texel_spread is not None and texel_spread <= texel_spread_limit)
    )
    return {
        "schemaVersion": 1,
        "automated_audit_passed": automated_pass,
        "final_uv_verified": False,
        "manual_checks_required": [
            "checker at the intended resolution for every UDIM",
            "visible seam, stretch and small-hardware texel check",
            "saved-scene reopen and repeat audit",
        ],
        "settings": {
            "resolution": resolution,
            "paddingPixels": padding_pixels,
            "uvSet": uv_set,
            "aspectLimit": aspect_limit,
            "jacobianAnisotropyLimit": jacobian_limit,
            "texelSpreadLimit": texel_spread_limit,
        },
        "summary": {
            "meshes": len(reports),
            "triangles": len(triangles),
            "uvBounds": bounds,
            "udimTiles": udims,
            "missingUvFaces": missing_uv,
            "collapsedTopologyFaces": collapsed_topology,
            "nonFiniteUvTriangles": non_finite_uv,
            "degenerateUvTriangles": degenerate_uv,
            "crossTileUvTriangles": cross_tile_uv,
            "negativeOrientationTriangles": negative_orientation,
            "texelDensity": {
                "p05": _safe_json_number(p05),
                "p50": _safe_json_number(p50),
                "p95": _safe_json_number(p95),
                "relativeSpread": _safe_json_number(texel_spread),
                "status": "ok" if texel_spread is not None else "invalid",
            },
            "nativePolyUvOverlapFaces": native_overlaps,
            "degenerate3dTriangles": degenerate_3d,
            "invalidUdimTriangles": invalid_udim_triangles,
            "nonFiniteJacobianTriangles": non_finite_jacobian,
            **relations,
        },
        "meshes": reports,
    }


def _write_report(path, report):
    payload = json.dumps(report, indent=2, sort_keys=True, allow_nan=False) + "\n"
    if path is None:
        print(payload, end="")
        return
    path = Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    temporary_path = None
    try:
        with NamedTemporaryFile(
            mode="w",
            encoding="utf-8",
            dir=path.parent,
            prefix=f".{path.name}.",
            suffix=".tmp",
            delete=False,
            newline="\n",
        ) as temporary:
            temporary_path = Path(temporary.name)
            temporary.write(payload)
        temporary_path.replace(path)
    finally:
        if temporary_path is not None and temporary_path.exists():
            temporary_path.unlink()


def _positive_finite_argument(value):
    number = float(value)
    if not math.isfinite(number) or number <= 0.0:
        raise argparse.ArgumentTypeError("expected a finite positive number")
    return number


def _nonnegative_finite_argument(value):
    number = float(value)
    if not math.isfinite(number) or number < 0.0:
        raise argparse.ArgumentTypeError("expected a finite non-negative number")
    return number


def _resolve_scene_and_output(scene_path, output_path):
    scene = scene_path.resolve(strict=True) if scene_path is not None else None
    output = output_path.resolve(strict=False) if output_path is not None else None
    if scene is not None and scene == output:
        raise ValueError("scene and report output must use different paths")
    return scene, output


def _reference_status():
    references = sorted(cmds.ls(type="reference") or [])
    return {
        reference: bool(cmds.referenceQuery(reference, isLoaded=True))
        for reference in references
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--scene", type=Path, help="Open this saved Maya scene before auditing")
    scope = parser.add_mutually_exclusive_group()
    scope.add_argument("--meshes", nargs="+", help="Mesh transform or shape names. Defaults to the current selection")
    scope.add_argument("--all-visible", action="store_true", help="Audit every visible polygon mesh")
    parser.add_argument("--uv-set", help="UV set name. Defaults to each mesh's current set")
    parser.add_argument("--resolution", type=int, default=2048, help="Pixels per UDIM tile")
    parser.add_argument("--padding-pixels", type=int, default=16)
    parser.add_argument("--aspect-limit", type=_positive_finite_argument)
    parser.add_argument("--jacobian-limit", type=_positive_finite_argument)
    parser.add_argument("--texel-spread-limit", type=_nonnegative_finite_argument)
    parser.add_argument(
        "--load-references",
        action="store_true",
        help="Load the complete referenced assembly before auditing all-visible meshes",
    )
    parser.add_argument("--output", type=Path, help="Write the JSON report beside the asset workspace")
    args = parser.parse_args()
    if cmds is None or om is None:
        parser.error("run this verifier with mayapy or Maya's Python interpreter")
    if args.load_references and args.scene is None:
        parser.error("--load-references requires --scene")

    try:
        scene, args.output = _resolve_scene_and_output(args.scene, args.output)
    except ValueError as error:
        parser.error(str(error))
    if scene is not None:
        scene_before = hashlib.sha256(scene.read_bytes()).hexdigest()
        cmds.file(
            str(scene),
            open=True,
            force=True,
            loadReferenceDepth="all" if args.load_references else "none",
            executeScriptNodes=False,
        )
        scene_after = hashlib.sha256(scene.read_bytes()).hexdigest()
        if scene_after != scene_before:
            raise RuntimeError("Opening the scene changed the saved file")
    else:
        scene_before = scene_after = None

    references = _reference_status()
    shapes = _shape_names(args.meshes, args.all_visible)
    report = audit(
        shapes, args.resolution, args.padding_pixels, args.uv_set, args.aspect_limit,
        args.jacobian_limit, args.texel_spread_limit,
    )
    scene_after_audit = hashlib.sha256(scene.read_bytes()).hexdigest() if scene else None
    unchanged_by_audit = (
        scene_before == scene_after == scene_after_audit if scene else True
    )
    all_references_loaded = all(references.values())
    unloaded_references = sorted(
        reference for reference, loaded in references.items() if not loaded
    )
    report["scene"] = {
        "path": str(scene) if scene else None,
        "opened": scene is not None,
        "sha256": scene_after,
        "sha256AfterAudit": scene_after_audit,
        "unchangedByAudit": unchanged_by_audit,
        "referencesLoaded": all_references_loaded,
        "allReferencesLoaded": all_references_loaded,
        "unloadedReferences": unloaded_references,
        "referenceCount": len(references),
        "allVisibleScopeComplete": not args.all_visible or all_references_loaded,
    }
    if not unchanged_by_audit or not report["scene"]["allVisibleScopeComplete"]:
        report["automated_audit_passed"] = False
    _write_report(args.output, report)
    return 0 if report["automated_audit_passed"] else 1


if __name__ == "__main__":
    if cmds is None or om is None:
        raise SystemExit(main())
    from maya import standalone

    standalone.initialize(name="python")
    try:
        exit_code = main()
    finally:
        standalone.uninitialize()
    raise SystemExit(exit_code)
