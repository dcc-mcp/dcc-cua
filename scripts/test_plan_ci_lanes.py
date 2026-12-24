import contextlib
import io
import json
import subprocess
import unittest
from unittest.mock import patch

from scripts.plan_ci_lanes import FULL, main, select_lanes


class PlanCiLanesTests(unittest.TestCase):
    def test_only_docs_markdown_skips_native(self):
        self.assertEqual(select_lanes(["docs/adr/foo.md", "docs/design/bar.md"])[0], "docs")

    def test_only_windows_worker_retains_windows_and_linux(self):
        tier, lanes = select_lanes(["crates/dcc-cua-uia/src/windows_server/worker.rs"])
        self.assertEqual(tier, "windows")
        self.assertEqual(lanes, FULL[:2])

    def test_unclassified_mixed_and_empty_diffs_keep_full_matrix(self):
        for paths in (
            [],
            ["README.md"],
            ["scripts/plan_ci_lanes.py"],
            ["docs/site.js"],
            ["docs/a.md", "Cargo.lock"],
            ["crates/dcc-cua-uia/Cargo.toml"],
            ["crates/dcc-cua-uia/src/main.rs", "crates/dcc-cua-core/src/lib.rs"],
            ["crates/dcc-cua-core/src/platform_macos/mod.rs"],
        ):
            with self.subTest(paths=paths):
                self.assertEqual(select_lanes(paths), ("full", FULL))


class PlanCiLanesGitTests(unittest.TestCase):
    def plan(self, event, result):
        output = io.StringIO()
        with patch("scripts.plan_ci_lanes.subprocess.run", return_value=result) as git:
            with contextlib.redirect_stdout(output), contextlib.redirect_stderr(io.StringIO()):
                main(event, "a" * 40, "b" * 40)
            if event == "pull_request":
                git.assert_called_once_with(
                    ["git", "diff", "--name-only", "-z", "--no-renames", "a"*40 + "..." + "b"*40, "--"],
                    capture_output=True, check=False,
                )
            else:
                git.assert_not_called()
        fields = dict(line.split("=", 1) for line in output.getvalue().splitlines())
        return fields["tier"], json.loads(fields["matrix"])["include"]

    def test_exact_rename_aware_diff_preserves_full_coverage(self):
        docs = subprocess.CompletedProcess(["git"], 0, b"docs/design/a space.md\0")
        renamed = subprocess.CompletedProcess(
            ["git"], 0, b"docs/design/a.md\0crates/dcc-cua-core/src/lib.rs\0"
        )
        macos_change = subprocess.CompletedProcess(
            ["git"], 0, b"crates/dcc-cua-platform-macos/src/lib.rs\0"
        )
        self.assertEqual(self.plan("pull_request", docs)[0], "docs")
        self.assertEqual(self.plan("pull_request", renamed), ("full", FULL[:2]))
        self.assertEqual(self.plan("pull_request", macos_change), ("full", FULL[:3]))

    def test_diff_failure_dispatch_and_main_keep_full_matrix(self):
        failure = subprocess.CompletedProcess(["git"], 128, b"")
        docs = subprocess.CompletedProcess(["git"], 0, b"docs/example.md\0")
        self.assertEqual(self.plan("pull_request", failure), ("full", FULL[:3]))
        for event in ("push", "workflow_dispatch"):
            with self.subTest(event=event):
                self.assertEqual(self.plan(event, docs), ("full", FULL))
