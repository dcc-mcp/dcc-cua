"""Regression cases for a unique-atlas audit on independent OBJ exports."""

import importlib.util
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPT = (
    Path(__file__).resolve().parents[1]
    / "plugins/dcc-cua-computer-use/skills/dcc-model-quality/scripts/check_obj.py"
)
SQUARE = """v 0 0 0
v 1 0 0
v 1 1 0
v 0 1 0
vt .2 .2
vt .8 .2
vt .8 .8
vt .2 .8
f 1/1 2/2 3/3
f -4/-4 -2/-2 -1/-1
"""
TETRA = """v 0 0 0
v 1 0 0
v 0 1 0
v 0 0 1
vt .1 .1
vt .3 .1
vt .2 .3
vt .5 .1
vt .7 .1
vt .6 .3
vt .1 .5
vt .3 .5
vt .2 .7
vt .5 .5
vt .7 .5
vt .6 .7
f 1/1 3/2 2/3
f 1/4 2/5 4/6
f 2/7 3/8 4/9
f 1/10 4/11 3/12
"""
INWARD_TETRA = (
    TETRA.replace("f 1/1 3/2 2/3", "f 1/1 2/3 3/2")
    .replace("f 1/4 2/5 4/6", "f 1/4 4/6 2/5")
    .replace("f 2/7 3/8 4/9", "f 2/7 4/9 3/8")
    .replace("f 1/10 4/11 3/12", "f 1/10 3/12 4/11")
)
OPEN_TRIANGLE = """v 3 0 0
v 4 0 0
v 3 1 0
vt .8 .8
vt .95 .8
vt .8 .95
f 5/13 6/14 7/15
"""


class AtlasTests(unittest.TestCase):
    def check(self, text, status, padding="8", extra_args=(), resolution="512"):
        with tempfile.TemporaryDirectory() as tmp:
            obj = Path(tmp) / "sample model.obj"
            obj.write_text(text, encoding="utf-8")
            result = subprocess.run(
                [
                    sys.executable,
                    str(SCRIPT),
                    str(obj),
                    "--resolution",
                    resolution,
                    "--padding-pixels",
                    padding,
                    *extra_args,
                ],
                capture_output=True,
                text=True,
                check=False,
            )
        self.assertEqual(status, result.returncode, result.stderr or result.stdout)
        return json.loads(result.stdout) if status != 2 else result.stderr

    def test_shared_edge_and_relative_indices(self):
        report = self.check(SQUARE, 0)
        self.assertEqual(
            (2, 1, 4), (report["triangles"], report["charts"], report["boundary_edges"])
        )
        self.assertAlmostEqual(report["stretch_area_weighted_p95"], 1)
        self.assertEqual(report["largest_pair_overlap_px2"], 0)

    def test_uv_chart_connectivity_uses_matching_coordinates_across_vt_indices(self):
        split_indices = """v 0 0 0
v 1 0 0
v 1 1 0
v 0 1 0
vt .2 .2
vt .8 .2
vt .8 .8
vt .2 .8
vt .2 .2
vt .8 .2
vt .8 .8
vt .2 .8
f 1/1 2/2 3/3
f 1/5 3/7 4/8
"""
        report = self.check(split_indices, 0)
        self.assertEqual(1, report["charts"])
        self.assertEqual(0, report["findings"]["short_chart_gaps"])

        mismatched_endpoint = split_indices.replace(
            "vt .8 .8\nvt .2 .8\nf 1/1",
            "vt .81 .8\nvt .2 .8\nf 1/1",
        )
        report = self.check(mismatched_endpoint, 1)
        self.assertEqual(2, report["charts"])

    def test_coincident_faces_and_negative_orientation(self):
        report = self.check(SQUARE + "f 3/3 2/2 1/1\n", 1)
        self.assertEqual(1, report["findings"]["uv_overlap_pairs"])
        self.assertEqual(1, report["findings"]["reversed_uv_faces"])
        self.assertAlmostEqual(
            report["largest_pair_overlap_px2"], 0.5 * (0.6 * 512) ** 2
        )
        self.assertIn(
            sorted(report["largest_pair_overlap_obj_lines"]),
            ([10, 11], [9, 11]),
        )

    def test_missing_uvs_and_zero_area_stay_visible(self):
        report = self.check("v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n", 1)
        self.assertEqual(1, report["findings"]["missing_uv_faces"])
        self.assertIsNone(report["stretch_area_weighted_p95"])
        report = self.check(SQUARE.replace("vt .8 .8", "vt .8 .2"), 1)
        self.assertEqual(1, report["findings"]["zero_area_uv_faces"])

    def test_clearance_and_cross_tile(self):
        near = SQUARE.replace(".2 .2", ".001 .2")
        self.assertGreater(self.check(near, 1)["findings"]["tile_margin_faces"], 0)
        crossing = SQUARE.replace("vt .8 .8", "vt 1.1 .8")
        self.assertGreater(self.check(crossing, 1)["findings"]["cross_tile_faces"], 0)
        outside_row = (
            SQUARE.replace("vt .2 .2", "vt .2 100.2")
            .replace("vt .8 .2", "vt .8 100.2")
            .replace("vt .8 .8", "vt .8 100.8")
            .replace("vt .2 .8", "vt .2 100.8")
        )
        self.assertGreater(
            self.check(outside_row, 1)["findings"]["invalid_udim_faces"], 0
        )

    def test_distinct_islands_need_clearance(self):
        obj = (
            SQUARE
            + "v 2 1 0\nv 2 2 0\nv 1 2 0\nvt .801 .8\nvt .9 .8\nvt .9 .9\nf 5/5 6/6 7/7\n"
        )
        report = self.check(obj, 1)
        self.assertEqual(1, report["findings"]["short_chart_gaps"])
        self.assertEqual(0, report["findings"]["uv_overlap_pairs"])

    def test_chart_gap_query_offsets_batched_islands(self):
        positions = [
            (0.04 + (index % 16) * 0.024, 0.04 + (index // 16) * 0.024)
            for index in range(256)
        ]
        positions.extend(((0.7, 0.7), (0.707, 0.7)))
        obj = []
        for index, (x, y) in enumerate(positions, 1):
            obj.extend(
                (
                    f"v {x} {y} 0",
                    f"v {x + 0.005} {y} 0",
                    f"v {x} {y + 0.005} 0",
                    f"vt {x} {y}",
                    f"vt {x + 0.005} {y}",
                    f"vt {x} {y + 0.005}",
                    f"f {index * 3 - 2}/{index * 3 - 2} "
                    f"{index * 3 - 1}/{index * 3 - 1} {index * 3}/{index * 3}",
                )
            )

        report = self.check("\n".join(obj) + "\n", 1, padding="8")
        self.assertEqual(258, report["charts"])
        self.assertEqual(1, report["findings"]["short_chart_gaps"])
        self.assertLess(report["minimum_chart_gap_px"], 2)

    def test_incomplete_export_is_an_input_error(self):
        self.assertIn("triangles", self.check(SQUARE + "f 1/1 2/2 3/3 4/4\n", 2))
        self.assertIn("index", self.check(SQUARE + "f 0/1 2/2 3/3\n", 2))
        self.assertIn(
            "non-finite", self.check(SQUARE.replace("v 0 0 0", "v nan 0 0"), 2)
        )
        self.assertIn(
            "supported numeric range",
            self.check(SQUARE, 2, resolution=str(10**200)),
        )

    def test_nonmanifold_edges_and_bow_tie_vertices(self):
        shared_edge = """v 0 0 0
v 1 0 0
v 0 1 0
v 0 -1 0
v 0 0 1
vt .1 .1
vt .3 .1
vt .2 .3
vt .5 .5
vt .7 .5
vt .6 .7
vt .5 .1
vt .7 .1
vt .6 .3
f 1/1 2/2 3/3
f 2/4 1/5 4/6
f 1/7 2/8 5/9
"""
        report = self.check(shared_edge, 1, padding="0")
        self.assertEqual(1, report["topology"]["nonmanifold_edges"])
        self.assertGreater(report["topology"]["nonmanifold_vertices"], 0)

        bow_tie = """v 0 0 0
v 1 0 0
v 1 1 0
v 2 0 0
v 2 1 0
vt .1 .1
vt .3 .1
vt .2 .3
vt .5 .1
vt .7 .1
vt .6 .3
f 1/1 2/2 3/3
f 1/4 4/5 5/6
"""
        report = self.check(bow_tie, 1, padding="0")
        self.assertEqual(0, report["topology"]["nonmanifold_edges"])
        self.assertEqual(1, report["topology"]["nonmanifold_vertices"])

    def test_closed_winding_and_outward_normals(self):
        report = self.check(TETRA, 0, padding="0")
        self.assertTrue(report["topology"]["closed_manifold"])
        self.assertEqual("outward", report["face_normal_orientation"]["status"])
        self.assertGreater(
            report["face_normal_orientation"]["shell_signed_volumes"][0], 0
        )

        translated_tetra = (
            TETRA.replace(
                "v 0 0 0",
                "v -1073741824 -1073741824 -1073741824",
            )
            .replace(
                "v 1 0 0",
                "v -1073741823 -1073741824 -1073741824",
            )
            .replace(
                "v 0 1 0",
                "v -1073741824 -1073741823 -1073741824",
            )
            .replace(
                "v 0 0 1",
                "v -1073741824 -1073741824 -1073741823",
            )
        )
        report = self.check(translated_tetra, 0, padding="0")
        self.assertEqual("outward", report["face_normal_orientation"]["status"])
        self.assertAlmostEqual(
            1 / 6,
            report["face_normal_orientation"]["shell_signed_volumes"][0],
        )

        reversed_face = TETRA.replace("f 1/1 3/2 2/3", "f 1/1 2/3 3/2")
        report = self.check(reversed_face, 1, padding="0")
        self.assertEqual(3, report["topology"]["inconsistent_winding_edges"])
        self.assertEqual(
            "inconsistent_winding",
            report["face_normal_orientation"]["status"],
        )

        report = self.check(INWARD_TETRA, 1, padding="0")
        self.assertEqual("inward", report["face_normal_orientation"]["status"])
        self.assertLess(report["face_normal_orientation"]["shell_signed_volumes"][0], 0)

    def test_orientation_is_independent_per_component_and_relative_to_scale(self):
        report = self.check(INWARD_TETRA + OPEN_TRIANGLE, 1, padding="0")
        self.assertEqual(1, report["topology"]["closed_manifold_components"])
        self.assertEqual(1, report["topology"]["open_components"])
        self.assertEqual("inward", report["face_normal_orientation"]["status"])
        self.assertEqual(1, report["findings"]["inward_or_zero_volume_shells"])

        tiny_tetra = (
            TETRA.replace("v 1 0 0", "v 1e-7 0 0")
            .replace("v 0 1 0", "v 0 1e-7 0")
            .replace("v 0 0 1", "v 0 0 1e-7")
        )
        report = self.check(tiny_tetra, 0, padding="0")
        self.assertEqual("outward", report["face_normal_orientation"]["status"])
        self.assertGreater(
            report["face_normal_orientation"]["shell_signed_volumes"][0], 0
        )

    def test_volume_tolerance_is_relative_to_the_calculation(self):
        spec = importlib.util.spec_from_file_location("model_quality_audit", SCRIPT)
        module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(module)
        import numpy as np

        points = np.asarray(
            [
                [[0.0, 0.0, 0.0], [1e9, 0.0, 0.0], [0.0, 1e9, 0.0]],
                [[1e9, 1e9, 0.0], [0.0, 1e9, 0.0], [1e9, 0.0, 0.0]],
            ]
        )
        volume, tolerance = module.component_volume(points)
        self.assertEqual(0.0, volume)
        self.assertLess(tolerance, 1e-6)

    def test_uv_mirrors_require_explicit_face_contract(self):
        mirrored = (
            SQUARE
            + "v 2 0 0\nv 3 0 0\nv 2 1 0\n"
            + "vt .85 .9\nvt .95 .9\nvt .85 .8\n"
            + "f 5/5 6/6 7/7\n"
        )
        report = self.check(mirrored, 1, padding="0")
        self.assertEqual(1, report["findings"]["uv_mirrored_faces"])
        self.assertEqual(1, report["findings"]["unexpected_uv_mirrored_faces"])
        self.assertEqual("rejected", report["uv_mirror_policy"])

        mirror_line = len(mirrored.splitlines())
        report = self.check(
            mirrored,
            0,
            padding="0",
            extra_args=("--allowed-mirrored-uv-lines", str(mirror_line)),
        )
        self.assertEqual("explicit_allowed_lines", report["uv_mirror_policy"])
        self.assertEqual(0, report["findings"]["unexpected_uv_mirrored_faces"])
        self.assertTrue(report["passed"])

        report = self.check(
            mirrored,
            1,
            padding="0",
            extra_args=("--allowed-mirrored-uv-lines", "1"),
        )
        self.assertEqual(1, report["findings"]["invalid_allowed_mirror_lines"])
        self.assertEqual(1, report["findings"]["unexpected_uv_mirrored_faces"])

    def test_exchange_normals_and_native_checks_are_explicit(self):
        report = self.check(SQUARE, 0)
        self.assertEqual(
            {
                "exchange_format": "OBJ",
                "host_conversion": "required before outward orientation acceptance",
                "native_host_point_order": (
                    "consistency-only without a host winding and handedness receipt"
                ),
            },
            report["face_winding_contract"],
        )
        self.assertEqual("unavailable", report["exchange_corner_normals"]["status"])
        self.assertEqual("unavailable", report["tangent_space_normal_map"]["status"])
        self.assertEqual("unavailable", report["material_shader"]["status"])
        self.assertEqual("unavailable", report["controlled_lighting"]["status"])
        self.assertEqual("unavailable", report["triangle_intersections"]["status"])

        split = """v 0 0 0
v 1 0 0
v 1 1 0
v 0 1 0
vt .2 .2
vt .8 .2
vt .8 .8
vt .2 .8
vn 0 0 1
vn 0 0 -1
f 1/1/1 2/2/1 3/3/1
f 1/1/2 3/3/2 4/4/2
vn 0 0 0
"""
        report = self.check(split, 0)
        self.assertEqual("complete", report["exchange_corner_normals"]["status"])
        self.assertEqual(1, report["exchange_corner_normals"]["split_edges"])
        self.assertEqual(
            "unavailable",
            report["exchange_corner_normals"]["native_hard_soft_edges"],
        )


if __name__ == "__main__":
    unittest.main()
