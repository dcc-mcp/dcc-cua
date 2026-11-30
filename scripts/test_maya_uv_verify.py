"""Synthetic regressions for the backpack Maya topology and UV verifier."""

import io
import json
import math
from itertools import combinations
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import unittest
from unittest.mock import patch


ROOT = Path(__file__).resolve().parents[1]
BUNDLED = ROOT / "plugins/dcc-cua-computer-use/skills/dcc-backpack-modeling/scripts"
TOPOLOGY_UV_REFERENCE = (
    ROOT
    / "plugins/dcc-cua-computer-use/skills/dcc-backpack-modeling/references/topology-uv.md"
)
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

    def test_texel_density_summary_ignores_missing_and_non_finite_samples(self):
        triangles = [
            {"texel_density": None, "weight": 100.0},
            {"texel_density": math.inf, "weight": 100.0},
            {"texel_density": 2.0, "weight": 1.0},
        ]

        summary = verifier._texel_density_summary(triangles)

        self.assertEqual(summary["p05"], 2.0)
        self.assertEqual(summary["p50"], 2.0)
        self.assertEqual(summary["p95"], 2.0)
        self.assertEqual(summary["relativeSpread"], 0.0)
        self.assertEqual(summary["status"], "ok")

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

    def test_uv_islands_join_only_matching_uv_continuous_edges(self):
        face_uv_data = {
            0: ([0, 1, 2, 3], [10, 11, 12, 13]),
            1: ([1, 4, 5, 2], [11, 14, 15, 12]),
            2: ([1, 2, 6], [21, 22, 23]),
        }

        roots = verifier._uv_island_roots(face_uv_data)

        self.assertEqual(roots[0], roots[1])
        self.assertNotEqual(roots[0], roots[2])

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

    def test_short_nonzero_edge_uses_its_projected_distance(self):
        first = self.triangle(
            "first",
            0,
            (0, 0),
            ((0.125, 0.25), (0.125, 0.25 + 2**-17), (0.0625, 0.25)),
        )
        second = self.triangle(
            "second",
            0,
            (0, 0),
            (
                (0.125 + 2**-13 - 2**-26, 0.25 + 2**-18),
                (0.1875, 0.234375),
                (0.1875, 0.265625),
            ),
        )

        report = verifier._uv_relations([first, second], 1, 8192)

        self.assertEqual(report["cross_mesh_padding_violations"], 1)

    def test_same_mesh_island_padding_is_checked_separately(self):
        first = {
            **self.triangle("mesh", 0, (0, 0), ((0.2, 0.2), (0.3, 0.2), (0.2, 0.3))),
            "uv_island": "mesh:0",
        }
        second = {
            **self.triangle("mesh", 1, (0, 0), ((0.305, 0.2), (0.405, 0.2), (0.305, 0.3))),
            "uv_island": "mesh:1",
        }
        same_island = [{**first, "uv_island": "mesh:0"}, {**second, "uv_island": "mesh:0"}]

        different_report = verifier._uv_relations([first, second], 2, 100)
        same_report = verifier._uv_relations(same_island, 2, 100)

        self.assertEqual(different_report["same_mesh_island_padding_violations"], 1)
        self.assertEqual(same_report["same_mesh_island_padding_violations"], 0)

    def test_tile_margin_is_checked_independently(self):
        triangles = [
            self.triangle("mesh", 0, (0, 0), ((0.001, 0.2), (0.101, 0.2), (0.001, 0.3))),
            self.triangle("mesh", 1, (0, 0), ((0.4, 0.4), (0.5, 0.4), (0.4, 0.5))),
        ]

        report = verifier._uv_relations(triangles, 8, 2048)

        self.assertEqual(report["udim_tile_margin_violations"], 1)
        self.assertEqual(report["tile_margin_samples"][0]["face"], 0)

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

    def test_candidate_pruning_checks_both_uv_axes(self):
        first = (0.0, 0.1, 0.0, 0.1)

        self.assertTrue(verifier._bounds_may_be_within_padding(first, (0.105, 0.2, 0.0, 0.1), 0.01))
        self.assertFalse(verifier._bounds_may_be_within_padding(first, (0.2, 0.3, 0.0, 0.1), 0.01))
        self.assertFalse(verifier._bounds_may_be_within_padding(first, (0.0, 0.1, 0.2, 0.3), 0.01))

    def test_y_distractor_does_not_expire_unseen_overlap_pair(self):
        first = self.triangle(
            "A", 0, (0, 0), ((0.01, 0.05), (0.8, 0.05), (0.7, 0.22))
        )
        distractor = self.triangle(
            "B", 0, (0, 0), ((0.05, 0.8), (0.06, 0.8), (0.05, 0.85))
        )
        later = self.triangle(
            "C", 0, (0, 0), ((0.3, 0.08), (0.42, 0.08), (0.4, 0.1))
        )

        direct = verifier._uv_relations([first, later], 0, 2048)
        with_distractor = verifier._uv_relations([first, distractor, later], 0, 2048)

        self.assertEqual(direct["cross_mesh_positive_area"], 1)
        self.assertEqual(with_distractor["cross_mesh_positive_area"], 1)

    def test_y_distractor_does_not_expire_unseen_padding_pair(self):
        first = self.triangle(
            "A", 0, (0, 0), ((0.1, 0.1), (0.2, 0.1), (0.1, 0.2))
        )
        distractor = self.triangle(
            "B", 0, (0, 0), ((0.203, 0.8), (0.253, 0.8), (0.203, 0.9))
        )
        later = self.triangle(
            "C", 0, (0, 0), ((0.205, 0.1), (0.305, 0.1), (0.205, 0.2))
        )

        direct = verifier._uv_relations([first, later], 20.48, 2048)
        with_distractor = verifier._uv_relations([first, distractor, later], 20.48, 2048)

        self.assertEqual(direct["cross_mesh_padding_violations"], 1)
        self.assertEqual(with_distractor["cross_mesh_padding_violations"], 1)

    def test_sweep_matches_all_pairs_oracle_with_x_and_y_distractors(self):
        anchors = (
            (0.01, 0.05),
            (0.05, 0.08),
            (0.22, 0.05),
            (0.50, 0.08),
            (0.51, 0.50),
            (0.02, 0.70),
            (0.30, 0.90),
            (0.49, 0.49),
            (0.06, 0.30),
        )
        triangles = [
            self.triangle(
                f"mesh-{index}",
                0,
                (0, 0),
                ((x, y), (x + 0.08, y), (x + 0.04, y + 0.08)),
            )
            for index, (x, y) in enumerate(anchors)
        ]

        for padding in (0.0, 0.02, 0.06):
            expected_overlaps = 0
            expected_padding = 0
            for first, second in combinations(triangles, 2):
                area = verifier.triangle_overlap_area(first["uv"], second["uv"])
                if area > verifier._EPSILON:
                    expected_overlaps += 1
                elif verifier._polygon_distance(first["uv"], second["uv"]) < padding:
                    expected_padding += 1

            actual = verifier._uv_relations(triangles, padding * 2048, 2048)

            self.assertEqual(actual["cross_mesh_positive_area"], expected_overlaps)
            self.assertEqual(actual["cross_mesh_padding_violations"], expected_padding)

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

    def test_tiny_tile_crossing_is_detected_independently_of_occupancy_cutoff(self):
        tiny_crossing = (
            (0.999999, 0.0),
            (1.000000000001, 0.000000000001),
            (0.999999, 1.0),
        )

        self.assertEqual(verifier._tile_uv_triangles(tiny_crossing), [(0, 0)])
        self.assertTrue(verifier._tile_uv_triangle_crosses_boundary(tiny_crossing))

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


class MeshReportTests(unittest.TestCase):
    @staticmethod
    def _open_maya(mesh):
        class _SelectionList:
            def add(self, shape):
                self.shape = shape

            def getDagPath(self, index):
                return self.shape

        return SimpleNamespace(
            MSelectionList=_SelectionList,
            MFnMesh=lambda dag_path: mesh,
            MSpace=SimpleNamespace(kWorld=0),
        )

    def test_missing_requested_uv_set_returns_a_failing_mesh_report(self):
        class _Mesh:
            numPolygons = 1

            @staticmethod
            def getUVSetNames():
                return ["map1"]

        with patch.object(verifier, "om", self._open_maya(_Mesh())):
            report, triangles = verifier._mesh_report("|Pack|geo", "lightmap", 100)

        self.assertEqual(triangles, [])
        self.assertFalse(report["uv_set_available"])
        self.assertFalse(report["native_overlap_checkable"])
        self.assertEqual(report["missing_uv_faces"], 1)
        self.assertIn("missing", report["uv_set_error"])

    def test_empty_existing_uv_set_returns_without_calling_native_overlap(self):
        class _Mesh:
            numPolygons = 1

            @staticmethod
            def getUVSetNames():
                return ["map1"]

            @staticmethod
            def getPoints(space):
                return [(0.0, 0.0, 0.0), (1.0, 0.0, 0.0), (1.0, 1.0, 0.0), (0.0, 1.0, 0.0)]

            @staticmethod
            def getVertices():
                return [4], [0, 1, 2, 3]

            @staticmethod
            def getTriangles():
                return [2], [0, 1, 2, 0, 2, 3]

            @staticmethod
            def getAssignedUVs(uv_set):
                return [0], []

            @staticmethod
            def getUVs(uv_set):
                return [], []

        with patch.object(verifier, "om", self._open_maya(_Mesh())):
            report, triangles = verifier._mesh_report("|Pack|geo", "map1", 100)

        self.assertEqual(triangles, [])
        self.assertTrue(report["uv_set_available"])
        self.assertFalse(report["native_overlap_checkable"])
        self.assertEqual(report["missing_uv_faces"], 1)
        with (
            patch.object(verifier, "cmds", object()),
            patch.object(verifier, "om", object()),
            patch.object(verifier, "_mesh_report", return_value=(report, [])),
            patch.object(verifier, "_native_overlap_faces", return_value=[]) as native,
        ):
            result = verifier.audit(
                ["|Pack|geo"], resolution=100, padding_pixels=0, uv_set="map1"
            )

        self.assertFalse(result["automated_audit_passed"])
        native.assert_not_called()


class AuditGateTests(unittest.TestCase):
    @staticmethod
    def _report(shape, *, uv_set_available=True, native_overlap_checkable=True,
                missing_uv_faces=0):
        report = verifier._unavailable_uv_mesh_report(
            shape,
            "map1",
            1,
            uv_set_available,
            None if uv_set_available else "missing UV set",
        )
        report["native_overlap_checkable"] = native_overlap_checkable
        report["missing_uv_faces"] = missing_uv_faces
        return report

    def test_missing_uv_set_fails_without_invoking_native_overlap(self):
        report = self._report(
            "missing",
            uv_set_available=False,
            native_overlap_checkable=False,
            missing_uv_faces=1,
        )
        with (
            patch.object(verifier, "cmds", object()),
            patch.object(verifier, "om", object()),
            patch.object(verifier, "_mesh_report", return_value=(report, [])),
            patch.object(verifier, "_native_overlap_faces", return_value=[]) as native,
        ):
            result = verifier.audit(["missing"], resolution=100, padding_pixels=0, uv_set="map1")

        self.assertFalse(result["automated_audit_passed"])
        self.assertEqual(result["summary"]["missingUvSets"], 1)
        native.assert_not_called()

    def test_empty_named_uv_set_fails_without_native_overlap(self):
        report = self._report("empty", native_overlap_checkable=False, missing_uv_faces=1)
        with (
            patch.object(verifier, "cmds", object()),
            patch.object(verifier, "om", object()),
            patch.object(verifier, "_mesh_report", return_value=(report, [])),
            patch.object(verifier, "_native_overlap_faces", return_value=[]) as native,
        ):
            result = verifier.audit(["empty"], resolution=100, padding_pixels=0, uv_set="map1")

        self.assertFalse(result["automated_audit_passed"])
        self.assertEqual(result["summary"]["missingUvSets"], 0)
        self.assertEqual(result["summary"]["missingUvFaces"], 1)
        native.assert_not_called()

    def test_mapped_mesh_still_dispatches_native_overlap(self):
        report = self._report("mapped")
        with (
            patch.object(verifier, "cmds", object()),
            patch.object(verifier, "om", object()),
            patch.object(verifier, "_mesh_report", return_value=(report, [])),
            patch.object(verifier, "_native_overlap_faces", return_value=[]) as native,
        ):
            verifier.audit(["mapped"], resolution=100, padding_pixels=0, uv_set="map1")

        native.assert_called_once_with(["mapped"], "map1")

    def test_native_overlap_failure_is_reported_without_losing_the_audit(self):
        report = self._report("mesh")
        with (
            patch.object(verifier, "cmds", object()),
            patch.object(verifier, "om", object()),
            patch.object(verifier, "_mesh_report", return_value=(report, [])),
            patch.object(
                verifier,
                "_native_overlap_faces",
                side_effect=RuntimeError("UV data unavailable"),
            ),
        ):
            result = verifier.audit(["mesh"], resolution=100, padding_pixels=0, uv_set="map1")

        self.assertFalse(result["automated_audit_passed"])
        self.assertEqual(
            result["summary"]["nativePolyUvOverlapError"],
            "UV data unavailable",
        )

    def test_tile_margin_failure_is_gated(self):
        report = self._report("mesh")
        triangle = {
            "mesh": "mesh",
            "face": 0,
            "tile": (0, 0),
            "uv": ((0.001, 0.2), (0.101, 0.2), (0.001, 0.3)),
            "uv_island": "mesh:0",
            "texel_density": 1.0,
            "weight": 1.0,
        }
        with (
            patch.object(verifier, "cmds", object()),
            patch.object(verifier, "om", object()),
            patch.object(verifier, "_mesh_report", return_value=(report, [triangle])),
            patch.object(verifier, "_native_overlap_faces", return_value=[]),
        ):
            result = verifier.audit(["mesh"], resolution=2048, padding_pixels=8, uv_set="map1")

        self.assertFalse(result["automated_audit_passed"])
        self.assertEqual(result["summary"]["udim_tile_margin_violations"], 1)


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

    def test_restore_failure_does_not_prevent_other_uv_sets_or_selection_restoring(self):
        class _Commands:
            def __init__(self):
                self.original = {"first": "map1", "second": "map2"}
                self.current = dict(self.original)
                self.selected = ["previous"]
                self.restored = []

            def ls(self, selection=False, flatten=False):
                return list(self.selected) if selection else []

            def polyUVSet(self, shape, query=False, currentUVSet=False, uvSet=None):
                if query:
                    return [self.current[shape]]
                if shape == "first" and uvSet == "map1":
                    raise RuntimeError("first restore denied")
                if uvSet == self.original[shape]:
                    self.restored.append(shape)
                self.current[shape] = uvSet
                return None

            def select(self, items=None, replace=False, clear=False):
                if clear:
                    self.selected = []
                elif replace:
                    self.selected = list(items)

            def polyUVOverlap(self, overlappingComponents=False):
                return []

        commands = _Commands()
        with patch.object(verifier, "cmds", commands):
            with self.assertRaisesRegex(RuntimeError, "first restore denied"):
                verifier._native_overlap_faces(["first", "second"], uv_set="lightmap")

        self.assertEqual(commands.restored, ["second"])
        self.assertEqual(commands.current, {"first": "lightmap", "second": "map2"})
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

    def test_missing_scene_is_reported_as_a_command_line_error(self):
        with TemporaryDirectory() as directory:
            missing = Path(directory) / "missing.ma"
            with (
                patch.object(verifier, "cmds", object()),
                patch.object(verifier, "om", object()),
                patch.object(sys, "argv", ["maya_uv_verify.py", "--scene", str(missing)]),
                patch("sys.stderr", new=io.StringIO()),
            ):
                with self.assertRaises(SystemExit) as raised:
                    verifier.main()

        self.assertEqual(raised.exception.code, 2)

    def test_open_scene_cannot_be_overwritten_when_scene_flag_is_omitted(self):
        class _Commands:
            @staticmethod
            def file(query=False, sceneName=False):
                assert query
                assert sceneName
                return "C:/assets/open.ma"

        open_scene = Path("C:/assets/open.ma")
        with (
            patch.object(verifier, "cmds", _Commands()),
            patch.object(verifier, "om", object()),
            patch.object(
                sys,
                "argv",
                ["maya_uv_verify.py", "--all-visible", "--output", str(open_scene)],
            ),
            patch.object(verifier, "_reference_status", return_value={}),
            patch.object(verifier, "_reference_file_paths", return_value=[]),
            patch("sys.stderr", new=io.StringIO()),
        ):
            with self.assertRaises(SystemExit) as raised:
                verifier.main()

        self.assertEqual(raised.exception.code, 2)

    def test_report_output_must_not_overwrite_a_referenced_file(self):
        with TemporaryDirectory() as directory:
            reference = Path(directory) / "shared.ma"
            reference.write_text("// Maya ASCII\n", encoding="utf-8")
            safe_output = Path(directory) / "uv-audit.json"

            with self.assertRaisesRegex(ValueError, "referenced file"):
                verifier._ensure_output_is_not_input(safe_output.with_name("shared.ma"), [reference])
            verifier._ensure_output_is_not_input(safe_output, [reference])

    def test_incomplete_all_visible_scope_report_fails_closed(self):
        report = verifier._incomplete_scope_report(
            "no loaded visible meshes",
            2048,
            8,
            "map1",
            None,
            None,
            None,
        )

        self.assertFalse(report["automated_audit_passed"])
        self.assertFalse(report["final_uv_verified"])
        self.assertEqual(report["scopeError"], "no loaded visible meshes")
        self.assertEqual(report["summary"]["meshes"], 0)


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

    def test_ambiguous_short_mesh_name_is_rejected(self):
        class _Commands:
            @staticmethod
            def ls(*args, **kwargs):
                return ["|First|geo", "|Second|geo"]

        with patch.object(verifier, "cmds", _Commands()):
            with self.assertRaisesRegex(ValueError, "ambiguous"):
                verifier._shape_names(["geo"], False)

    def test_instanced_descendants_outside_the_requested_root_are_excluded(self):
        class _Commands:
            @staticmethod
            def ls(node=None, long=False, allPaths=False, **kwargs):
                if node == "PackGroup":
                    return ["|Pack"]
                if node == "|Pack|geo":
                    return ["|Pack|geo", "|Other|geo"]
                return []

            @staticmethod
            def nodeType(node):
                return "transform" if node == "|Pack" else "mesh"

            @staticmethod
            def listRelatives(node, **kwargs):
                return ["|Pack|geo"]

            @staticmethod
            def getAttr(attribute):
                assert attribute.endswith(".intermediateObject")
                return False

        with patch.object(verifier, "cmds", _Commands()):
            self.assertEqual(verifier._shape_names(["PackGroup"], False), ["|Pack|geo"])

    def test_mixed_explicit_scope_with_an_intermediate_mesh_fails(self):
        class _Commands:
            @staticmethod
            def ls(node=None, long=False, allPaths=False, **kwargs):
                return {
                    "valid": ["|Pack|valid"],
                    "geoOrig": ["|Pack|geoOrig"],
                }.get(node, [])

            @staticmethod
            def nodeType(node):
                return "mesh"

            @staticmethod
            def getAttr(attribute):
                assert attribute.endswith(".intermediateObject")
                return attribute.startswith("|Pack|geoOrig")

        with patch.object(verifier, "cmds", _Commands()):
            with self.assertRaisesRegex(ValueError, "no auditable polygon mesh"):
                verifier._shape_names(["valid", "geoOrig"], False)

    def test_reference_status_uses_actual_loaded_state(self):
        class _Commands:
            @staticmethod
            def ls(references=False):
                assert references
                return ["loadedRefRN", "unloadedRefRN", "sharedReferenceNode"]

            @staticmethod
            def referenceQuery(reference, isLoaded=False):
                return reference == "loadedRefRN"

        with patch.object(verifier, "cmds", _Commands()):
            self.assertEqual(
                verifier._reference_status(),
                {"loadedRefRN": True, "unloadedRefRN": False},
            )

    def test_reference_file_paths_are_available_for_output_collision_checks(self):
        class _Commands:
            @staticmethod
            def referenceQuery(reference, filename=False, withoutCopyNumber=False):
                assert filename
                assert withoutCopyNumber
                return {
                    "firstRN": "C:/assets/first.ma",
                    "secondRN": "C:/assets/second.ma",
                }[reference]

        with patch.object(verifier, "cmds", _Commands()):
            paths = verifier._reference_file_paths(["firstRN", "secondRN"])

        self.assertEqual({path.name for path in paths}, {"first.ma", "second.ma"})


class ReferenceDocumentationTests(unittest.TestCase):
    def test_reopen_uses_a_distinct_report_name(self):
        reference = TOPOLOGY_UV_REFERENCE.read_text(encoding="utf-8")

        self.assertIn("uv-audit-baseline.json", reference)
        self.assertIn("uv-audit-reopen.json", reference)


if __name__ == "__main__":
    unittest.main()
