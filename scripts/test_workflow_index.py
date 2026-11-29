"""Contract tests for the portable native UI knowledge compiler."""
import importlib.util
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

SCRIPT = (Path(__file__).resolve().parents[1] / "plugins/dcc-cua-computer-use/skills"
          / "dcc-backpack-modeling/scripts/index_workflows.py")
spec = importlib.util.spec_from_file_location("index_workflows", SCRIPT)
module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(module)


class WorkflowIndexTests(unittest.TestCase):
    def setUp(self):
        staging = tempfile.TemporaryDirectory()
        self.addCleanup(staging.cleanup)
        self.root = Path(staging.name)
        self.out = self.root / "out"

    def note(self, filename, profile="blender", status="verified"):
        value = dict(schemaVersion=2, profileId=profile, id="extrude", fences={"app.version": "5.1"},
                     selectors={"mode": "Edit"}, verification={"status": status, "readback": "New cap at expected depth."})
        (self.root / filename).write_text(json.dumps(value), encoding="utf-8")
        return value

    def test_multiple_hosts_and_unconfirmed_samples(self):
        original = self.note("b.json")
        self.note("m.json", profile="maya")
        self.note("failed.json", profile="3dsmax", status="unconfirmed")
        self.assertEqual(module.compile_notes(self.root, self.out), 2)
        self.assertFalse((self.out / "3dsmax").exists())
        for profile in ["blender", "maya"]:
            root = self.out / profile
            entry, = json.loads((root / "index.json").read_text())["documents"]
            doc = json.loads((root / entry["path"]).read_text())
            self.assertEqual(entry["identities"], doc["fences"])
            self.assertEqual(entry["selectors"], doc["selectors"])
            self.assertEqual(doc["profileId"], profile)
        self.assertEqual(original, json.loads((self.out / "blender/workflows/0001.json").read_text()))
        with self.assertRaises(ValueError):
            module.compile_notes(self.root, self.out)

    def test_duplicate_notes_do_not_publish_a_partial_snapshot(self):
        self.note("a.json")
        self.note("b.json")
        with self.assertRaisesRegex(ValueError, "duplicate"):
            module.compile_notes(self.root, self.out)
        self.assertFalse(self.out.exists())

    def test_dotted_profile_id_is_preserved(self):
        profile = "studio.blender"
        self.note("a.json", profile=profile)
        self.assertEqual(module.compile_notes(self.root, self.out), 1)
        index = json.loads((self.out / profile / "index.json").read_text())
        self.assertEqual(index["profileId"], profile)
        document = json.loads((self.out / profile / index["documents"][0]["path"]).read_text())
        self.assertEqual(document["profileId"], profile)

    def test_nonportable_profile_ids_do_not_publish(self):
        for profile in ("con", "con.blender", "com1.notes", "nul.json", "studio.",
                        "../blender", "studio/blender", "studio\\blender", "a" * 81):
            with self.subTest(profile=profile):
                self.note("a.json", profile=profile)
                with self.assertRaisesRegex(ValueError, "portable profile ID"):
                    module.compile_notes(self.root, self.out)
                self.assertFalse(self.out.exists())

    def test_builtin_alias_notes_do_not_publish(self):
        for profile in ("unreal", "unreal-engine"):
            with self.subTest(profile=profile):
                self.note("a.json", profile=profile)
                with self.assertRaisesRegex(ValueError, "is an alias; use 'ue'"):
                    module.compile_notes(self.root, self.out)
                self.assertFalse(self.out.exists())

        self.note("a.json", profile="ue")
        self.assertEqual(module.compile_notes(self.root, self.out), 1)
        self.assertEqual(
            json.loads((self.out / "ue/index.json").read_text())["profileId"], "ue"
        )

    def test_unscoped_verified_note_is_rejected(self):
        note = self.note("a.json")
        note["selectors"] = {}
        (self.root / "a.json").write_text(json.dumps(note))
        with self.assertRaisesRegex(ValueError, "selectors"):
            module.compile_notes(self.root, self.out)
        self.assertFalse(self.out.exists())

    def test_context_reader_requires_an_integer_schema_version(self):
        note = self.note("a.json")
        note["schemaVersion"] = 2.0
        (self.root / "a.json").write_text(json.dumps(note))
        with self.assertRaisesRegex(ValueError, "schemaVersion"):
            module.compile_notes(self.root, self.out)
        self.assertFalse(self.out.exists())

    def test_generated_file_size_limit_precedes_publication(self):
        note = self.note("a.json")
        raw = json.dumps(note).encode("utf-8")
        with patch.object(module, "MAX_CONTEXT_BYTES", len(raw)):
            with self.assertRaisesRegex(ValueError, "generated 0001.json"):
                module.compile_notes(self.root, self.out)
        for i in range(8):
            note["id"] = f"operation-{i}"
            (self.root / f"{i}.json").write_text(json.dumps(note))
        with patch.object(module, "MAX_CONTEXT_BYTES", 512):
            with self.assertRaisesRegex(ValueError, "generated index.json"):
                module.compile_notes(self.root, self.out)
        self.assertFalse(self.out.exists())


if __name__ == "__main__":
    unittest.main()
