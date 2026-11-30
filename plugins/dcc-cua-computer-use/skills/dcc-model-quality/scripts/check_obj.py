# /// script
# requires-python = ">=3.10"
# dependencies = ["numpy>=1.24,<3", "shapely>=2.0,<3"]
# ///
"""Inspect a triangulated OBJ snapshot of one unique UV atlas."""

import argparse
import hashlib
import json
import math
import sys
from collections import Counter
from pathlib import Path

try:
    import numpy as np
    import shapely
    from shapely import STRtree
except ImportError as error:
    print(
        f"Audit dependencies unavailable ({error}). Run with uv run --script.",
        file=sys.stderr,
    )
    raise SystemExit(2) from None


def obj_index(value, count):
    index = int(value)
    if index == 0 or not -count <= index <= count:
        raise ValueError("OBJ index outside the defined array")
    return index - 1 if index > 0 else count + index


def read_obj(path):
    vertices, uvs, faces, corners, lines = [], [], [], [], []
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for number, raw in enumerate(stream, 1):
            digest.update(raw)
            words = raw.partition(b"#")[0].split()
            if not words:
                continue
            kind, *values = words
            try:
                if kind in (b"v", b"vt"):
                    width = 3 if kind == b"v" else 2
                    point = tuple(float(x) for x in values[:width])
                    if len(point) != width or not all(map(math.isfinite, point)):
                        raise ValueError("incomplete or non-finite coordinate")
                    (vertices if kind == b"v" else uvs).append(point)
                elif kind == b"f":
                    if len(values) != 3:
                        raise ValueError(
                            "export triangles using the DCC's evaluated triangulation"
                        )
                    items = [item.split(b"/") for item in values]
                    faces.append([obj_index(item[0], len(vertices)) for item in items])
                    corners.append(
                        [
                            obj_index(item[1], len(uvs))
                            if len(item) >= 2 and item[1]
                            else -1
                            for item in items
                        ]
                    )
                    lines.append(number)
            except ValueError as error:
                raise ValueError(f"line {number}: {error}") from error
    if not faces:
        raise ValueError("OBJ contains no faces")
    return (
        digest.hexdigest(),
        np.asarray(vertices),
        np.asarray(uvs).reshape(-1, 2),
        np.asarray(faces),
        np.asarray(corners),
        np.asarray(lines),
    )


def shell_ids(faces, corners):
    """Join only faces sharing a complete geometric edge and both UV indices."""
    parent = list(range(len(faces)))

    def root(index):
        while parent[index] != index:
            parent[index] = parent[parent[index]]
            index = parent[index]
        return index

    owners = {}
    for idx, (face, uv) in enumerate(zip(faces.tolist(), corners.tolist())):
        loop = list(zip(face, uv))
        for start, end in zip(loop, loop[1:] + loop[:1]):
            key = (start, end) if start < end else (end, start)
            previous = owners.setdefault(key, idx)
            parent[root(idx)] = root(previous)
    return np.asarray([root(i) for i in range(len(faces))])


def overlap(polygons, lines, resolution):
    tree = STRtree(polygons)
    count, samples = 0, []
    largest_px2 = 0.0
    for start in range(0, len(polygons), 256):
        a, b = tree.query(polygons[start : start + 256], predicate="intersects")
        a = a + start
        distinct = a < b
        a, b = a[distinct], b[distinct]
        inside = shapely.relate_pattern(polygons[a], polygons[b], "T********")
        a, b = a[inside], b[inside]
        count += len(a)
        if len(a):
            areas = shapely.area(shapely.intersection(polygons[a], polygons[b]))
            largest_px2 = max(largest_px2, float(areas.max()) * resolution**2)
        for left, right in zip(a[: 8 - len(samples)], b[: 8 - len(samples)]):
            samples.append([int(lines[left]), int(lines[right])])
    return count, samples, largest_px2


def percentile95(values, weights):
    if not len(values):
        return None
    order = np.argsort(values)
    cumulative = np.cumsum(weights[order])
    return float(values[order[np.searchsorted(cumulative, cumulative[-1] * 0.95)]])


def inspect(path, resolution, padding):
    sha, vertices, uvs, faces, corners, lines = read_obj(path)
    edges = Counter(
        tuple(sorted((a, b)))
        for face in faces.tolist()
        for a, b in zip(face, face[1:] + face[:1])
    )
    missing = np.any(corners < 0, axis=1)
    points = vertices[faces]
    a = points[:, 1] - points[:, 0]
    b = points[:, 2] - points[:, 0]
    double_area = np.linalg.norm(np.cross(a, b), axis=1)
    valid = ~missing & (double_area > 0)
    tri = uvs[corners[valid]]
    delta = tri[:, 1:] - tri[:, :1]
    signed_area = delta[:, 0, 0] * delta[:, 1, 1] - delta[:, 0, 1] * delta[:, 1, 0]
    mapped = signed_area != 0
    indices = np.flatnonzero(valid)[mapped]
    tri = tri[mapped]
    delta = delta[mapped]
    edge_length = np.linalg.norm(a[indices], axis=1)
    first = delta[:, 0] / edge_length[:, None]
    proj = np.einsum("ij,ij->i", a[indices], b[indices]) / edge_length
    second = (delta[:, 1] - first * proj[:, None]) / (
        double_area[indices] / edge_length
    )[:, None]
    singular = np.linalg.svd(np.stack([first, second], axis=2), compute_uv=False)
    if not np.all(np.isfinite(singular)) or np.any(singular[:, 1] <= 0):
        raise ValueError("surface-to-UV derivative exceeds numeric range")
    polygons = shapely.polygons(tri)
    overlaps, samples, largest_overlap = overlap(polygons, lines[indices], resolution)
    islands = shell_ids(faces[indices], corners[indices])
    # Tiles are assigned by the triangle interior, allowing exact border contact.
    tile_origins = np.floor(tri.mean(axis=1))
    local = tri - tile_origins[:, None, :]
    crossed = np.any((local < 0) | (local > 1), axis=(1, 2))
    outside = (
        (tile_origins[:, 0] < 0)
        | (tile_origins[:, 0] >= 10)
        | (tile_origins[:, 1] < 0)
        | (tile_origins[:, 1] >= 100)
    )
    margins = (
        np.minimum(local.min(axis=(1, 2)), 1 - local.max(axis=(1, 2))) * resolution
    )
    bad_margin = margins < padding
    shortest_gaps = []
    narrow_gaps = 0
    for tile in np.unique(tile_origins[~crossed & ~outside], axis=0):
        on_tile = np.all(tile_origins == tile, axis=1) & ~crossed & ~outside
        groups = {}
        for index in np.flatnonzero(on_tile):
            groups.setdefault(islands[index], []).append(index)
        shells = np.asarray(
            [shapely.union_all(polygons[group]) for group in groups.values()]
        )
        tree = STRtree(shells)
        _, nearest = tree.query_nearest(shells, exclusive=True, return_distance=True)
        if len(nearest):
            shortest_gaps.append(float(nearest.min()) * resolution)
        left, right = tree.query(
            shells, predicate="dwithin", distance=padding / resolution
        )
        unique = left < right
        gap = shapely.distance(shells[left[unique]], shells[right[unique]]) * resolution
        if len(gap):
            shortest_gaps.append(float(gap.min()))
        narrow_gaps += int(np.count_nonzero(gap < padding))
    problems = {
        "missing_uv_faces": int(missing.sum()),
        "degenerate_3d_faces": int((double_area == 0).sum()),
        "zero_area_uv_faces": int((~mapped).sum()),
        "reversed_uv_faces": int((signed_area < 0).sum()),
        "cross_tile_faces": int(crossed.sum()),
        "invalid_udim_faces": int(outside.sum()),
        "tile_margin_faces": int(bad_margin.sum()),
        "short_chart_gaps": narrow_gaps,
        "uv_overlap_pairs": overlaps,
    }
    return {
        "scope": "evaluated triangles in one unique UDIM atlas",
        "sha256": sha,
        "resolution": resolution,
        "padding_pixels": padding,
        "triangles": len(faces),
        "charts": len(set(islands)),
        "boundary_edges": sum(n == 1 for n in edges.values()),
        "edges_over_two_faces": sum(n > 2 for n in edges.values()),
        "stretch_area_weighted_p95": percentile95(
            singular[:, 0] / singular[:, 1], double_area[indices]
        ),
        "minimum_tile_margin_px": float(margins.min()) if len(margins) else None,
        "minimum_chart_gap_px": min(shortest_gaps, default=None),
        "overlap_obj_lines": samples,
        "largest_pair_overlap_px2": largest_overlap,
        "findings": problems,
        "unique_atlas_passed": not any(problems.values()),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("obj", type=Path)
    parser.add_argument("--resolution", required=True, type=int)
    parser.add_argument("--padding-pixels", required=True, type=float)
    args = parser.parse_args()
    if (
        args.resolution < 1
        or not math.isfinite(args.padding_pixels)
        or args.padding_pixels < 0
    ):
        parser.error("use a positive resolution and a finite nonnegative padding")
    try:
        report = inspect(args.obj, args.resolution, args.padding_pixels)
        print(json.dumps(report, indent=2, allow_nan=False))
    except (
        ValueError,
        OSError,
        np.linalg.LinAlgError,
        shapely.errors.GEOSException,
    ) as error:
        parser.exit(2, f"audit failed: {error}\n")
    return 0 if report["unique_atlas_passed"] else 1


if __name__ == "__main__":
    sys.exit(main())
