import contextlib
import io
import json
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

from scripts.plan_ci_lanes import FULL, check_documents, main, plan_checks


class PlanCiLanesTests(unittest.TestCase):
    def assert_plan(self, paths, tier, platforms, browser):
        for event in ("pull_request", "push"):
            with self.subTest(event=event, paths=paths):
                plan = plan_checks(paths, event)
                self.assertEqual(plan["tier"], tier)
                self.assertEqual(plan["browser"], browser)
                self.assertEqual(plan["matrix"]["include"], platforms)
                hosts = {row["os"] for row in platforms if row.get("arch") != "x86_64"}
                for key in ("blender", "benchmarks"):
                    self.assertEqual({row["os"] for row in plan[key]["include"]}, hosts)

    def test_documents_only(self):
        self.assert_plan(
            ["README.md", "README.zh-CN.md", "docs/adr/foo.md", "docs/中文 说明.md",
             "docs/showcase/example.mp4", "browser-extension/chrome/store/privacy.md"],
            "docs", [], False,
        )

    def test_extension_and_mixed_changes_take_the_union(self):
        extension = ["browser-extension/chrome/entrypoints/background.ts", "docs/a.md"]
        linux = ["crates/dcc-cua-core/src/runtime/linux_pixels/input/pointer.rs"]
        windows = ["crates/dcc-cua-uia/src/windows_server/worker.rs"]
        mac = ["crates/dcc-cua-core/src/runtime/macos_pixels.rs"]
        self.assert_plan(extension, "browser", [], True)
        self.assert_plan(linux, "native", FULL[1:2], False)
        self.assert_plan(mac, "native", FULL[2:], False)
        self.assert_plan(windows, "native", FULL[:2], False)
        self.assert_plan(windows + extension, "native", FULL[:2], True)
        self.assert_plan(linux + mac, "native", FULL[1:], False)
        self.assert_plan(windows + mac + extension, "native", FULL, True)

    def test_shared_code_and_browser_dependencies(self):
        for crate in ("core", "protocol", "host", "cli", "browser"):
            paths = [f"crates/dcc-cua-{crate}/src/lib.rs"]
            pr = plan_checks(paths, "pull_request")
            main = plan_checks(paths, "push")
            self.assertEqual(pr["matrix"]["include"], FULL[:3])
            self.assertEqual(main["matrix"]["include"], FULL)
            for plan in (pr, main):
                self.assertEqual(plan["tier"], "native")
                self.assertEqual(plan["browser"], crate != "core")
            for key in ("blender", "benchmarks"):
                self.assertEqual(len(pr[key]["include"]), 2)
                self.assertEqual(len(main[key]["include"]), 3)

    def test_unknown_build_and_release_paths_are_never_narrowed(self):
        self.assert_plan([], "full", FULL, True)
        for path in (
            "crates/dcc-cua-uia/src/generated.rs", "crates/dcc-cua-new/src/lib.rs",
            "Cargo.lock", "crates/dcc-cua-uia/Cargo.toml", "crates/dcc-cua-core/build.rs",
            "docs/unknown.js", "docs/schemas/schema.json", "skills/cua-cli/SKILL.md",
            "scripts/plan_ci_lanes.py", ".github/workflows/ci-checks.yml",
            "browser-extension/chrome/protocol-v1.fixtures.json",
            "browser-extension/chrome/package.json", "browser-extension/chrome/wxt.config.ts",
            ".release-please-manifest.json", "release-please-config.json", "version.txt",
        ):
            self.assert_plan(["README.md", path], "full", FULL, True)

    def test_document_check_rejects_conflicts_binary_and_empty_files(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "README.zh-CN.md"
            for text in ("", "text\n<<<<<<< HEAD\n", "\0", ">>>>>>> main"):
                path.write_text(text, encoding="utf-8")
                with self.assertRaises(ValueError):
                    check_documents([path.as_posix()])
            path.write_text("中文说明", encoding="utf-8")
            check_documents([path.as_posix()])


class PlanCiLanesGitTests(unittest.TestCase):
    def plan(self, event, result, base="a" * 40):
        output = io.StringIO()
        with patch("scripts.plan_ci_lanes.subprocess.run", return_value=result) as git:
            with contextlib.redirect_stdout(output), contextlib.redirect_stderr(io.StringIO()):
                main(event, base, "b" * 40)
            if event in ("pull_request", "push") and base == "a" * 40:
                span = "..." if event == "pull_request" else ".."
                git.assert_called_once_with(
                    ["git", "diff", "--name-only", "-z", "--no-renames", base + span + "b"*40, "--"],
                    capture_output=True, check=False,
                )
            else:
                git.assert_not_called()
        fields = dict(line.split("=", 1) for line in output.getvalue().splitlines())
        return fields["tier"], json.loads(fields["matrix"])["include"]

    def test_exact_rename_aware_diff_preserves_source_coverage(self):
        docs = subprocess.CompletedProcess(["git"], 0, b"docs/design/a space.md\0")
        renamed = subprocess.CompletedProcess(
            ["git"], 0, b"docs/design/a.md\0crates/dcc-cua-core/src/lib.rs\0"
        )
        for event in ("push", "pull_request"):
            self.assertEqual(self.plan(event, docs), ("docs", []))
            lanes = FULL[:3] if event == "pull_request" else FULL
            self.assertEqual(self.plan(event, renamed), ("native", lanes))

    def test_failure_invalid_base_and_manual_dispatch_keep_full_matrix(self):
        docs = subprocess.CompletedProcess(["git"], 0, b"docs/example.md\0")
        self.assertEqual(self.plan("workflow_dispatch", docs), ("full", FULL))
        for event in ("push", "pull_request"):
            for result in (subprocess.CompletedProcess(["git"], 128, b""),
                           subprocess.CompletedProcess(["git"], 0, b"docs/a.md")):
                self.assertEqual(self.plan(event, result), ("full", FULL))
            for base in ("", "0" * 40, "main"):
                self.assertEqual(self.plan(event, docs, base), ("full", FULL))

    def test_pr_macos_gating_respects_label_flag_and_keeps_push_and_macos_diffs(self):
        release = ["Cargo.toml"]
        mac = ["crates/dcc-cua-core/src/runtime/macos_pixels.rs"]
        pr_no_label = plan_checks(release, "pull_request", run_macos=False)
        self.assertEqual(pr_no_label["tier"], "full")
        self.assertEqual(pr_no_label["matrix"]["include"], FULL[:2])
        self.assertEqual(len(pr_no_label["blender"]["include"]), 2)
        pr_labeled = plan_checks(release, "pull_request", run_macos=True)
        self.assertEqual(pr_labeled["matrix"]["include"], FULL)
        push_main = plan_checks(release, "push", run_macos=False)
        self.assertEqual(push_main["matrix"]["include"], FULL)
        pr_mac = plan_checks(mac, "pull_request", run_macos=False)
        self.assertEqual(pr_mac["matrix"]["include"], FULL[2:])
