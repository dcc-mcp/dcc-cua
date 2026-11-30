"""Synthetic regressions for the backpack Maya topology and UV verifier."""

import json
import math
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch


ROOT = Path(__file__).resolve().parents[1]
BUNDLED = ROOT / "plugins/dcc-cua-computer-use/skills/dcc-backpack-modeling/scripts"
sys.path.insert(0, str(BUNDLED))

import maya_uv_verify as verifier


class TriangleMetricTests(unittest.TestCase):
    def test_weighted_percentile_uses_each_sample_weight(self):
        samples = [(1.0, 1.0), (9.0, 3.0)]

        self.assertEqual(verifier._weighted_percentile(samples, 0.25), 1.0)
        self.assertEqual(verifier._weighted_percentile(samples, 0.50), 9.0)

    def test_jacobian_reports_isotropy_and_orientation(self):
        points = ((0.0, 0.0, 0.0), (2.0, 0.0, 0.0), (0.0, 2.0, 0.0))

        determinant, anisotropy, scale = verifier.jacobian_metrics(
            points,
            ((0.0, 0.0), (2.0, 0.0), (0.0, 2.0)),
        )
        mirrored = verifier.jacobian_metrics(
            points,
            ((0.0, 0.0), (0.0, 2.0), (2.0, 0.0)),
        )

        self.assertAlmostEqual(determinant, 1.0)
        self.assertAlmostEqual(anisotropy, 1.0)
        self.assertAlmostEqual(scale, 1.0)
        self.assertLess(mirrored[0], 0.0)

    def test_small_uv_scale_does_not_look_singular(self):
        points = ((0.0, 0.0, 0.0), (2.0, 0.0, 0.0), (0.0, 2.0, 0.0))
        tiny = 1e-12

        determinant, anisotropy, scale = verifier.jacobian_metrics(
            points,
            ((0.0, 0.0), (2.0 * tiny, 0.0), (0.0, 2.0 * tiny)),
        )

        self.assertTrue(math.isclose(determinant, tiny * tiny, rel_tol=1e-12, abs_tol=0.0))
        self.assertAlmostEqual(anisotropy, 1.0)
        self.assertTrue(math.isclose(scale, tiny, rel_tol=1e-12, abs_tol=0.0))

    def test_triangle_overlap_is_positive_area_only(self):
        first = ((0.0, 0.0), (1.0, 0.0), (0.0, 1.0))
        same = first
        touching = ((1.0, 0.0), (2.0, 0.0), (1.0, 1.0))

        self.assertAlmostEqual(verifier.triangle_overlap_area(first, same), 0.5)
        self.assertEqual(verifier.triangle_overlap_area(first, touching), 0.0)


class UvRelationTests(unittest.TestCase):
    @staticmethod
    def triangle(mesh, face, tile, uv):
        return {"mesh": mesh, "face": face, "tile": tile, "uv": uv}

    def test_cross_mesh_overlap_and_padding_are_counted(self):
        coincident = [
            self.triangle("first", 0, (0, 0), ((0.0, 0.0), (1.0, 0.0), (0.0, 1.0))),
            self.triangle("second", 0, (0, 0), ((0.0, 0.0), (1.0, 0.0), (0.0, 1.0))),
        ]
        nearby = [
            self.triangle("first", 0, (0, 0), ((0.0, 0.0), (0.1, 0.0), (0.0, 0.1))),
            self.triangle("second", 0, (0, 0), ((0.105, 0.0), (0.205, 0.0), (0.105, 0.1))),
        ]

        coincident_report = verifier._uv_relations(coincident, 2, 100)
        nearby_report = verifier._uv_relations(nearby, 2, 100)

        self.assertEqual(coincident_report["cross_mesh_positive_area"], 1)
        self.assertEqual(nearby_report["cross_mesh_padding_violations"], 1)

    def test_distinct_udim_tiles_do_not_share_padding(self):
        triangles = [
            self.triangle("first", 0, (0, 0), ((0.991, 0.0), (0.999, 0.0), (0.991, 0.1))),
            self.triangle("second", 0, (1, 0), ((0.001, 0.0), (0.009, 0.0), (0.001, 0.1))),
        ]

        report = verifier._uv_relations(triangles, 16, 2048)

        self.assertEqual(report["cross_mesh_positive_area"], 0)
        self.assertEqual(report["cross_mesh_padding_violations"], 0)

    def test_padding_sample_limit_does_not_cap_violation_count(self):
        triangles = [
            self.triangle("first", 0, (0, 0), ((0.0, 0.0), (0.1, 0.0), (0.0, 0.1))),
            self.triangle("second", 0, (0, 0), ((0.101, 0.0), (0.201, 0.0), (0.101, 0.1))),
            self.triangle("second", 1, (0, 0), ((0.0, 0.101), (0.1, 0.101), (0.0, 0.201))),
        ]

        report = verifier._uv_relations(triangles, 2, 100, sample_limit=1)

        self.assertEqual(report["cross_mesh_padding_violations"], 2)
        self.assertEqual(len(report["padding_samples"]), 1)

    def test_triangle_tile_uses_integer_floor(self):
        self.assertEqual(verifier._tile_coordinates(1.02, 2.99), (1, 2))
        self.assertEqual(verifier._tile(1.02, 2.99), 1022)

    def test_tile_boundary_contact_is_not_positive_area_occupancy(self):
        ending_on_boundary = ((0.90, 0.10), (1.0, 0.10), (0.90, 0.20))
        crossing_boundary = ((0.99, 0.10), (1.01, 0.10), (0.99, 0.20))

        self.assertEqual(verifier._tile_uv_triangles(ending_on_boundary), [(0, 0)])
        self.assertEqual(
            verifier._tile_uv_triangles(crossing_boundary),
            [(0, 0), (1, 0)],
        )

    def test_out_of_range_udim_is_not_enumerated_or_aliased(self):
        far_u = ((100.0, 0.0), (101.0, 0.0), (100.0, 1.0))

        self.assertFalse(verifier._tile_uv_extent_is_valid(far_u))
        self.assertEqual(verifier._tile_uv_triangles(far_u), [])

    def test_extended_udim_row_includes_tile_1101(self):
        extended_row = ((0.1, 10.1), (0.2, 10.1), (0.1, 10.2))

        self.assertEqual(verifier._tile_uv_triangles(extended_row), [(0, 10)])
        self.assertEqual(verifier._tile(0.1, 10.1), 1101)

    def test_invalid_udim_bounds_handles_absent_and_negative_bounds(self):
        self.assertFalse(verifier._invalid_udim_bounds(None))
        self.assertFalse(verifier._invalid_udim_bounds([0.0, 1.0, 0.0, 1.0]))
        self.assertTrue(verifier._invalid_udim_bounds([-0.1, 1.0, 0.0, 1.0]))
        self.assertTrue(verifier._invalid_udim_bounds([0.0, 10.1, 0.0, 1.0]))
        self.assertTrue(verifier._invalid_udim_bounds([0.0, 1.0, 0.0, 100.1]))

    def test_crossing_triangles_remain_in_overlap_diagnostics(self):
        crossing = {
            "mesh": "first",
            "face": 0,
            "tile": None,
            "uv": None,
            "global_uv": ((0.99, 0.0), (1.01, 0.0), (0.99, 0.1)),
            "tiles": ((0, 0), (1, 0)),
        }
        other = self.triangle(
            "second", 0, (0, 0), ((0.95, 0.0), (0.995, 0.0), (0.95, 0.1))
        )

        report = verifier._uv_relations([crossing, other], 0, 100)

        self.assertGreater(report["cross_mesh_positive_area"], 0)


class NativeOverlapTests(unittest.TestCase):
    def test_requested_uv_set_and_selection_are_restored(self):
        class _Commands:
            def __init__(self):
                self.current = {"first": "map1", "second": "lightmap"}
                self.selected = ["previous"]
                self.overlap_sets = None

            def ls(self, selection=False, flatten=False):
                return list(self.selected) if selection else []

            def polyUVSet(self, shape, query=False, currentUVSet=False, uvSet=None):
                if query:
                    return [self.current[shape]]
                self.current[shape] = uvSet
                return None

            def select(self, items=None, replace=False, clear=False):
                if clear:
                    self.selected = []
                elif replace:
                    self.selected = list(items)

            def polyUVOverlap(self, overlappingComponents=False):
                self.overlap_sets = dict(self.current)
                return ["first.f[0]"]

        commands = _Commands()
        with patch.object(verifier, "cmds", commands):
            overlaps = verifier._native_overlap_faces(
                ["first", "second"], uv_set="lightmap"
            )

        self.assertEqual(overlaps, ["first.f[0]"])
        self.assertEqual(commands.overlap_sets, {"first": "lightmap", "second": "lightmap"})
        self.assertEqual(commands.current, {"first": "map1", "second": "lightmap"})
        self.assertEqual(commands.selected, ["previous"])


class ReportSafetyTests(unittest.TestCase):
    def test_non_finite_metric_values_are_reported_explicitly(self):
        self.assertIsNone(verifier._safe_json_number(math.inf))
        self.assertEqual(verifier._metric_status(math.inf), "non_finite")

    def test_report_writer_rejects_non_finite_json(self):
        with self.assertRaises(ValueError):
            verifier._write_report(None, {"value": math.inf})

    def test_report_writer_replaces_the_destination_without_leaving_a_temp(self):
        with TemporaryDirectory() as directory:
            output = Path(directory) / "uv-audit.json"

            verifier._write_report(output, {"status": "first"})
            verifier._write_report(output, {"status": "second"})

            self.assertEqual(json.loads(output.read_text(encoding="utf-8")), {"status": "second"})
            self.assertEqual([path.name for path in output.parent.iterdir()], [output.name])

    def test_scene_and_output_paths_must_differ(self):
        with TemporaryDirectory() as directory:
            scene = Path(directory) / "pack.ma"
            scene.write_text("// Maya ASCII\n", encoding="utf-8")

            with self.assertRaises(ValueError):
                verifier._resolve_scene_and_output(scene, scene)
            resolved_scene, resolved_output = verifier._resolve_scene_and_output(
                scene, Path(directory) / "report.json"
            )

            self.assertEqual(resolved_scene, scene.resolve())
            self.assertEqual(resolved_output, (Path(directory) / "report.json").resolve())


class ShapeScopeTests(unittest.TestCase):
    def test_unresolved_explicit_mesh_name_fails(self):
        class _Commands:
            @staticmethod
            def ls(*args, **kwargs):
                return []

        with patch.object(verifier, "cmds", _Commands()):
            with self.assertRaisesRegex(ValueError, "did not resolve"):
                verifier._shape_names(["MissingPack"], False)

    def test_transform_without_a_polygon_mesh_fails(self):
        class _Commands:
            @staticmethod
            def ls(node, long=False, allPaths=False, **kwargs):
                return ["|EmptyGroup"] if node == "EmptyGroup" else []

            @staticmethod
            def nodeType(node):
                return "transform"

            @staticmethod
            def listRelatives(node, **kwargs):
                return []

        with patch.object(verifier, "cmds", _Commands()):
            with self.assertRaisesRegex(ValueError, "contains no polygon mesh"):
                verifier._shape_names(["EmptyGroup"], False)

    def test_reference_status_uses_actual_loaded_state(self):
        class _Commands:
            @staticmethod
            def ls(type=None):
                return ["loadedRefRN", "unloadedRefRN"]

            @staticmethod
            def referenceQuery(reference, isLoaded=False):
                return reference == "loadedRefRN"

        with patch.object(verifier, "cmds", _Commands()):
            self.assertEqual(
                verifier._reference_status(),
                {"loadedRefRN": True, "unloadedRefRN": False},
            )


if __name__ == "__main__":
    unittest.main()
