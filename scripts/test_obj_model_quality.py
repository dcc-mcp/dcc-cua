"""Regression cases for a unique-atlas audit on independent OBJ exports."""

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


class AtlasTests(unittest.TestCase):
    def check(self, text, status, padding="8"):
        with tempfile.TemporaryDirectory() as tmp:
            obj = Path(tmp) / "sample model.obj"
            obj.write_text(text, encoding="utf-8")
            result = subprocess.run(
                [
                    sys.executable,
                    str(SCRIPT),
                    str(obj),
                    "--resolution",
                    "512",
                    "--padding-pixels",
                    padding,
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

    def test_coincident_faces_and_negative_orientation(self):
        report = self.check(SQUARE + "f 3/3 2/2 1/1\n", 1)
        self.assertEqual(1, report["findings"]["uv_overlap_pairs"])
        self.assertEqual(1, report["findings"]["reversed_uv_faces"])
        self.assertAlmostEqual(
            report["largest_pair_overlap_px2"], 0.5 * (0.6 * 512) ** 2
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

    def test_incomplete_export_is_an_input_error(self):
        self.assertIn("triangles", self.check(SQUARE + "f 1/1 2/2 3/3 4/4\n", 2))
        self.assertIn("index", self.check(SQUARE + "f 0/1 2/2 3/3\n", 2))
        self.assertIn(
            "non-finite", self.check(SQUARE.replace("v 0 0 0", "v nan 0 0"), 2)
        )


if __name__ == "__main__":
    unittest.main()
