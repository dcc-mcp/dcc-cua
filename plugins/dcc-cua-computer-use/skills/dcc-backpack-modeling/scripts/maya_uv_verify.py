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
_MANUAL_UV_CHECKS = (
    "checker at the intended resolution for every UDIM",
    "visible seam, stretch and small-hardware texel check",
    "saved-scene reopen and repeat audit",
)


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
    weighted = sorted(
        (value, weight)
        for value, weight in samples
        if value is not None and math.isfinite(value) and weight > _EPSILON
    )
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
        if squared == 0.0:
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


def _interval_crosses_tile_boundary(minimum, maximum, limit):
    first_boundary = max(1, math.floor(minimum) + 1)
    last_boundary = min(limit - 1, math.ceil(maximum) - 1)
    return first_boundary <= last_boundary


def _tile_uv_triangle_crosses_boundary(triangle_uvs):
    """Return whether a valid triangle spans an interior UDIM boundary."""
    if not _tile_uv_extent_is_valid(triangle_uvs):
        return False
    minimum_u = min(point[0] for point in triangle_uvs)
    maximum_u = max(point[0] for point in triangle_uvs)
    minimum_v = min(point[1] for point in triangle_uvs)
    maximum_v = max(point[1] for point in triangle_uvs)
    return (
        _interval_crosses_tile_boundary(minimum_u, maximum_u, _UDIM_COLUMNS)
        or _interval_crosses_tile_boundary(minimum_v, maximum_v, _UDIM_ROWS)
    )


def _uv_island_roots(face_uv_data):
    """Partition faces into UV islands through shared, UV-continuous edges."""
    parent = {face_index: face_index for face_index in face_uv_data}

    def find(face_index):
        while parent[face_index] != face_index:
            parent[face_index] = parent[parent[face_index]]
            face_index = parent[face_index]
        return face_index

    def union(first, second):
        first_root = find(first)
        second_root = find(second)
        if first_root != second_root:
            parent[max(first_root, second_root)] = min(first_root, second_root)

    edge_owners = {}
    for face_index, (face, face_uv_ids) in sorted(face_uv_data.items()):
        if len(face) != len(face_uv_ids):
            continue
        for index in range(len(face)):
            next_index = (index + 1) % len(face)
            first_vertex = face[index]
            second_vertex = face[next_index]
            if first_vertex == second_vertex:
                continue
            if first_vertex < second_vertex:
                edge = (first_vertex, second_vertex)
                uv_edge = (face_uv_ids[index], face_uv_ids[next_index])
            else:
                edge = (second_vertex, first_vertex)
                uv_edge = (face_uv_ids[next_index], face_uv_ids[index])
            owners = edge_owners.setdefault(edge, [])
            for other_face, other_uv_edge in owners:
                if other_uv_edge == uv_edge:
                    union(face_index, other_face)
            owners.append((face_index, uv_edge))
    return {face_index: find(face_index) for face_index in sorted(parent)}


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


def _texel_density_summary(triangles):
    samples = [
        (triangle["texel_density"], triangle["weight"])
        for triangle in triangles
        if triangle["texel_density"] is not None
    ]
    p05 = _weighted_percentile(samples, 0.05)
    p50 = _weighted_percentile(samples, 0.50)
    p95 = _weighted_percentile(samples, 0.95)
    relative_spread = (
        (p95 - p05) / p50
        if p50 is not None and p50 > 0.0 and p95 is not None and p05 is not None
        else None
    )
    return {
        "p05": _safe_json_number(p05),
        "p50": _safe_json_number(p50),
        "p95": _safe_json_number(p95),
        "relativeSpread": _safe_json_number(relative_spread),
        "status": "ok" if relative_spread is not None else "invalid",
    }


def _dag_path_is_visible(shape):
    selection = om.MSelectionList()
    selection.add(shape)
    return bool(selection.getDagPath(0).isVisible())


def _shape_names(requested, all_visible):
    requested_scope = requested is not None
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
        if len(matches) > 1:
            raise ValueError(
                f"mesh scope name is ambiguous and resolved to {len(matches)} DAG paths: {node!r}"
            )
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
                root_prefix = match + "|"
                for descendant in descendants:
                    for path in cmds.ls(descendant, long=True, allPaths=True) or []:
                        if path.startswith(root_prefix):
                            node_shapes.add(path)
        if not node_shapes:
            raise ValueError(f"mesh scope name contains no polygon mesh: {node!r}")
        if requested_scope:
            node_shapes = {
                shape
                for shape in node_shapes
                if not cmds.getAttr(shape + ".intermediateObject")
            }
        if not node_shapes:
            raise ValueError(f"mesh scope name contains no auditable polygon mesh: {node!r}")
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


def _unavailable_uv_mesh_report(shape, uv_set, face_count, uv_set_available, error):
    return {
        "mesh": shape,
        "uv_set": uv_set,
        "uv_set_available": uv_set_available,
        "native_overlap_checkable": False,
        "uv_set_error": error,
        "faces": face_count,
        "triangles": 0,
        "missing_uv_faces": face_count,
        "collapsed_topology_faces": 0,
        "non_finite_uv_triangles": 0,
        "degenerate_uv_triangles": 0,
        "degenerate_3d_triangles": 0,
        "cross_tile_uv_triangles": 0,
        "invalid_udim_triangles": 0,
        "non_finite_jacobian_triangles": 0,
        "negative_orientation_triangles": 0,
        "uv_bounds": None,
        "udim_tiles": [],
        "topology_aspect_area_weighted_p95": None,
        "topology_aspect_status": "missing",
        "jacobian_anisotropy_area_weighted_p95": None,
        "jacobian_anisotropy_status": "missing",
        "texel_density": {
            "p05": None,
            "p50": None,
            "p95": None,
            "status": "invalid",
        },
    }


def _mesh_report(shape, uv_set, resolution):
    selection = om.MSelectionList()
    selection.add(shape)
    mesh = om.MFnMesh(selection.getDagPath(0))
    face_count = int(mesh.numPolygons)
    set_names = list(mesh.getUVSetNames())
    active_set = uv_set or (cmds.polyUVSet(shape, query=True, currentUVSet=True) or [None])[0]
    if active_set not in set_names:
        return _unavailable_uv_mesh_report(
            shape,
            active_set,
            face_count,
            False,
            f"UV set {active_set!r} is missing",
        ), []

    points = mesh.getPoints(om.MSpace.kWorld)
    face_counts, face_vertices = mesh.getVertices()
    triangle_counts, triangle_vertices = mesh.getTriangles()
    try:
        uv_counts, uv_ids = mesh.getAssignedUVs(active_set)
        all_u, all_v = mesh.getUVs(active_set)
    except RuntimeError as error:
        return _unavailable_uv_mesh_report(
            shape,
            active_set,
            face_count,
            True,
            f"UV set {active_set!r} could not be read: {error}",
        ), []
    if len(uv_counts) != len(face_counts):
        return _unavailable_uv_mesh_report(
            shape,
            active_set,
            face_count,
            True,
            f"UV set {active_set!r} has no complete face assignments",
        ), []
    if len(all_u) != len(all_v):
        return _unavailable_uv_mesh_report(
            shape,
            active_set,
            face_count,
            True,
            f"UV set {active_set!r} has mismatched coordinate arrays",
        ), []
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
    valid_face_uv_data = {}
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
        if any(uv_id < 0 or uv_id >= len(coordinates) for uv_id in face_uv_ids):
            missing_uv_faces += 1
            continue
        used_uv_ids.update(face_uv_ids)
        uv_by_vertex = {vertex: coordinates[uv_id] for vertex, uv_id in zip(face, face_uv_ids)}
        valid_face_uv_data[face_index] = (face, face_uv_ids)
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
            if _tile_uv_triangle_crosses_boundary(triangle_uvs):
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

    island_roots = _uv_island_roots(valid_face_uv_data)
    for triangle in triangles:
        triangle["uv_island"] = f"{shape}:{island_roots[triangle['face']]}"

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
    topology_p95 = _weighted_percentile(topology_aspects, 0.95)
    jacobian_p95 = _weighted_percentile(jacobians, 0.95)
    texel_density = _texel_density_summary(triangles)
    return {
        "mesh": shape,
        "uv_set": active_set,
        "uv_set_available": True,
        "native_overlap_checkable": bool(triangles),
        "uv_set_error": None,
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
        "texel_density": texel_density,
    }, triangles


def _bounds_may_be_within_padding(first, second, padding):
    separation_u = max(first[0] - second[1], second[0] - first[1])
    separation_v = max(first[2] - second[3], second[2] - first[3])
    return separation_u <= padding + _EPSILON and separation_v <= padding + _EPSILON


def _padding_scope(first, second):
    if first["mesh"] != second["mesh"]:
        return "cross_mesh"
    first_island = first.get("uv_island", (first["mesh"], first["face"]))
    second_island = second.get("uv_island", (second["mesh"], second["face"]))
    if first_island != second_island:
        return "same_mesh_islands"
    return None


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
    tile_margin_violations = []
    tile_margin_violation_count = 0
    if padding_uv > 0.0:
        for triangle in comparable:
            margin = min(
                point[0] for point in triangle["uv"]
            )
            margin = min(
                margin,
                1.0 - max(point[0] for point in triangle["uv"]),
                min(point[1] for point in triangle["uv"]),
                1.0 - max(point[1] for point in triangle["uv"]),
            )
            if margin + _EPSILON < padding_uv:
                tile_margin_violation_count += 1
                if len(tile_margin_violations) < sample_limit:
                    tile_margin_violations.append({
                        "mesh": triangle["mesh"],
                        "face": triangle["face"],
                        "tile": triangle["tile"],
                        "marginPixels": margin * resolution,
                    })
    ordered = sorted(
        comparable,
        key=lambda triangle: (triangle["tile"], min(point[0] for point in triangle["uv"])),
    )
    overlaps = []
    padding_violations = []
    within_count = 0
    cross_count = 0
    cross_padding_count = 0
    same_island_padding_count = 0

    def record_padding(scope, current, other):
        nonlocal cross_padding_count, same_island_padding_count
        if scope == "cross_mesh":
            cross_padding_count += 1
        else:
            same_island_padding_count += 1
        if len(padding_violations) < sample_limit:
            padding_violations.append({
                "scope": scope,
                "mesh": current["mesh"],
                "otherMesh": other["mesh"],
                "face": current["face"],
                "otherFace": other["face"],
            })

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
        # A Y-separated candidate can meet a later triangle after the current
        # one, so only the monotonic X sweep may expire active entries here.
        active = [
            other
            for other in active
            if other[0][1] + padding_uv >= current_bounds[0] - _EPSILON
        ]
        for other_bounds, other in active:
            if not _bounds_may_be_within_padding(other_bounds, current_bounds, padding_uv):
                continue
            shared_mesh = other["mesh"] == current["mesh"]
            padding_scope = _padding_scope(current, other)
            separation_x = max(other_bounds[0] - current_bounds[1], current_bounds[0] - other_bounds[1])
            separation_y = max(other_bounds[2] - current_bounds[3], current_bounds[2] - other_bounds[3])
            if separation_x > _EPSILON or separation_y > _EPSILON:
                if (
                    padding_scope is not None
                    and math.hypot(max(0.0, separation_x), max(0.0, separation_y)) < padding_uv
                ):
                    if _polygon_distance(current["uv"], other["uv"]) < padding_uv:
                        record_padding(padding_scope, current, other)
                continue
            area = triangle_overlap_area(current["uv"], other["uv"])
            if area <= _EPSILON:
                if (
                    padding_scope is not None
                    and _polygon_distance(current["uv"], other["uv"]) < padding_uv
                ):
                    record_padding(padding_scope, current, other)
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
        "padding_violations": cross_padding_count + same_island_padding_count,
        "cross_mesh_padding_violations": cross_padding_count,
        "same_mesh_island_padding_violations": same_island_padding_count,
        "udim_tile_margin_violations": tile_margin_violation_count,
        "overlap_samples": overlaps,
        "padding_samples": padding_violations,
        "tile_margin_samples": tile_margin_violations,
    }


def _native_overlap_faces(shapes, uv_set=None):
    if not shapes:
        return []
    previous = cmds.ls(selection=True, flatten=True) or []
    previous_uv_sets = {}
    overlaps = []
    audit_error = None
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
        overlaps = sorted(cmds.polyUVOverlap(overlappingComponents=True) or [])
    except Exception as error:
        audit_error = error

    restore_errors = []
    for shape, previous_set in previous_uv_sets.items():
        try:
            cmds.polyUVSet(shape, currentUVSet=True, uvSet=previous_set)
        except Exception as error:
            restore_errors.append(f"{shape}: {error}")
    try:
        if previous:
            cmds.select(previous, replace=True)
        else:
            cmds.select(clear=True)
    except Exception as error:
        restore_errors.append(f"selection: {error}")

    if restore_errors:
        details = "; ".join(restore_errors)
        if audit_error is not None:
            details = f"native overlap: {audit_error}; restore: {details}"
        raise RuntimeError(f"UV audit state restoration failed: {details}") from audit_error
    if audit_error is not None:
        raise RuntimeError(str(audit_error)) from audit_error
    return overlaps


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
    missing_uv_sets = sum(1 for report in reports if not report["uv_set_available"])
    missing_uv = sum(report["missing_uv_faces"] for report in reports)
    collapsed_topology = sum(report["collapsed_topology_faces"] for report in reports)
    non_finite_uv = sum(report["non_finite_uv_triangles"] for report in reports)
    degenerate_uv = sum(report["degenerate_uv_triangles"] for report in reports)
    degenerate_3d = sum(report["degenerate_3d_triangles"] for report in reports)
    cross_tile_uv = sum(report["cross_tile_uv_triangles"] for report in reports)
    invalid_udim_triangles = sum(report["invalid_udim_triangles"] for report in reports)
    non_finite_jacobian = sum(report["non_finite_jacobian_triangles"] for report in reports)
    negative_orientation = sum(report["negative_orientation_triangles"] for report in reports)
    texel_density = _texel_density_summary(triangles)
    texel_spread = texel_density["relativeSpread"]
    relations = _uv_relations(triangles, padding_pixels, resolution, sample_limit)
    native_shapes = [
        report["mesh"] for report in reports if report["native_overlap_checkable"]
    ]
    native_overlaps = []
    native_overlap_error = None
    if native_shapes:
        try:
            native_overlaps = _native_overlap_faces(native_shapes, uv_set)
        except RuntimeError as error:
            native_overlap_error = str(error)
    topology_values = [report["topology_aspect_area_weighted_p95"] for report in reports]
    jacobian_values = [report["jacobian_anisotropy_area_weighted_p95"] for report in reports]
    automated_pass = (
        missing_uv_sets == 0 and missing_uv == 0 and collapsed_topology == 0
        and degenerate_uv == 0 and degenerate_3d == 0
        and non_finite_uv == 0
        and cross_tile_uv == 0 and invalid_udim_triangles == 0
        and non_finite_jacobian == 0
        and negative_orientation == 0 and not invalid_udim
        and native_overlap_error is None and not native_overlaps
        and relations["within_mesh_positive_area"] == 0
        and relations["cross_mesh_positive_area"] == 0
        and relations["padding_violations"] == 0
        and relations["udim_tile_margin_violations"] == 0
        and (aspect_limit is None or all(value is not None and value <= aspect_limit for value in topology_values))
        and (jacobian_limit is None or all(value is not None and value <= jacobian_limit for value in jacobian_values))
        and (texel_spread_limit is None or texel_spread is not None and texel_spread <= texel_spread_limit)
    )
    return {
        "schemaVersion": 2,
        "automated_audit_passed": automated_pass,
        "final_uv_verified": False,
        "manual_checks_required": list(_MANUAL_UV_CHECKS),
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
            "missingUvSets": missing_uv_sets,
            "missingUvFaces": missing_uv,
            "collapsedTopologyFaces": collapsed_topology,
            "nonFiniteUvTriangles": non_finite_uv,
            "degenerateUvTriangles": degenerate_uv,
            "crossTileUvTriangles": cross_tile_uv,
            "negativeOrientationTriangles": negative_orientation,
            "texelDensity": texel_density,
            "nativePolyUvOverlapFaces": native_overlaps,
            "nativePolyUvOverlapError": native_overlap_error,
            "degenerate3dTriangles": degenerate_3d,
            "invalidUdimTriangles": invalid_udim_triangles,
            "nonFiniteJacobianTriangles": non_finite_jacobian,
            **relations,
        },
        "meshes": reports,
    }


def _incomplete_scope_report(error, resolution, padding_pixels, uv_set, aspect_limit,
                             jacobian_limit, texel_spread_limit):
    return {
        "schemaVersion": 2,
        "automated_audit_passed": False,
        "final_uv_verified": False,
        "manual_checks_required": list(_MANUAL_UV_CHECKS),
        "scopeError": error,
        "settings": {
            "resolution": resolution,
            "paddingPixels": padding_pixels,
            "uvSet": uv_set,
            "aspectLimit": aspect_limit,
            "jacobianAnisotropyLimit": jacobian_limit,
            "texelSpreadLimit": texel_spread_limit,
        },
        "summary": {
            "meshes": 0,
            "triangles": 0,
            "uvBounds": None,
            "udimTiles": [],
            "missingUvSets": 0,
            "missingUvFaces": 0,
            "collapsedTopologyFaces": 0,
            "nonFiniteUvTriangles": 0,
            "degenerateUvTriangles": 0,
            "crossTileUvTriangles": 0,
            "negativeOrientationTriangles": 0,
            "texelDensity": _texel_density_summary([]),
            "nativePolyUvOverlapFaces": [],
            "nativePolyUvOverlapError": None,
            "degenerate3dTriangles": 0,
            "invalidUdimTriangles": 0,
            "nonFiniteJacobianTriangles": 0,
            "within_mesh_positive_area": 0,
            "cross_mesh_positive_area": 0,
            "padding_pixels_required": padding_pixels,
            "padding_violations": 0,
            "cross_mesh_padding_violations": 0,
            "same_mesh_island_padding_violations": 0,
            "udim_tile_margin_violations": 0,
            "overlap_samples": [],
            "padding_samples": [],
            "tile_margin_samples": [],
        },
        "meshes": [],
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


def _ensure_output_is_not_input(output, input_paths):
    if output is None:
        return
    resolved_output = output.resolve(strict=False)
    if any(
        input_path is not None
        and resolved_output == Path(input_path).resolve(strict=False)
        for input_path in input_paths
    ):
        raise ValueError("report output must not overwrite the scene or a referenced file")


def _reference_status():
    references = sorted(cmds.ls(references=True) or [])
    return {
        reference: bool(cmds.referenceQuery(reference, isLoaded=True))
        for reference in references
        if reference != "sharedReferenceNode"
    }


def _reference_file_paths(references):
    paths = set()
    for reference in references:
        filename = cmds.referenceQuery(reference, filename=True, withoutCopyNumber=True)
        if filename:
            paths.add(Path(filename).resolve(strict=False))
    return sorted(paths, key=str)


def _attach_scene_status(report, scene, scene_before, scene_after, scene_after_audit,
                         references, all_visible):
    all_references_loaded = all(references.values())
    report["scene"] = {
        "path": str(scene) if scene else None,
        "opened": scene is not None,
        "sha256": scene_after,
        "sha256AfterAudit": scene_after_audit,
        "unchangedByAudit": (
            scene_before == scene_after == scene_after_audit if scene else True
        ),
        "referencesLoaded": all_references_loaded,
        "allReferencesLoaded": all_references_loaded,
        "unloadedReferences": sorted(
            reference for reference, loaded in references.items() if not loaded
        ),
        "referenceCount": len(references),
        "allVisibleScopeComplete": not all_visible or all_references_loaded,
    }
    if (
        not report["scene"]["unchangedByAudit"]
        or not report["scene"]["allVisibleScopeComplete"]
    ):
        report["automated_audit_passed"] = False
    return report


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
    except (OSError, ValueError) as error:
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
    reference_files = _reference_file_paths(references)
    open_scene = None
    if scene is None:
        open_scene_name = cmds.file(query=True, sceneName=True)
        if open_scene_name:
            open_scene = Path(open_scene_name)
    try:
        _ensure_output_is_not_input(args.output, [scene or open_scene, *reference_files])
    except ValueError as error:
        parser.error(str(error))

    try:
        shapes = _shape_names(args.meshes, args.all_visible)
    except ValueError as error:
        if args.all_visible and any(not loaded for loaded in references.values()):
            report = _incomplete_scope_report(
                str(error),
                args.resolution,
                args.padding_pixels,
                args.uv_set,
                args.aspect_limit,
                args.jacobian_limit,
                args.texel_spread_limit,
            )
        else:
            raise
    else:
        report = audit(
            shapes, args.resolution, args.padding_pixels, args.uv_set, args.aspect_limit,
            args.jacobian_limit, args.texel_spread_limit,
        )
    scene_after_audit = hashlib.sha256(scene.read_bytes()).hexdigest() if scene else None
    report = _attach_scene_status(
        report,
        scene,
        scene_before,
        scene_after,
        scene_after_audit,
        references,
        args.all_visible,
    )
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
