import contextlib
from datetime import datetime, timedelta, timezone
import hashlib
import json
import os
import re
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

from scripts.ci_job_budget import remaining_minutes
from scripts.plan_ci_lanes import FULL, plan_checks

WORKFLOW = Path(__file__).parent.parent / ".github" / "workflows" / "release-please.yml"
RESUME_WORKFLOW = (
    Path(__file__).parent.parent
    / ".github"
    / "workflows"
    / "resume-native-publication.yml"
)
CI_WORKFLOW = Path(__file__).parent.parent / ".github" / "workflows" / "ci-checks.yml"
BLENDER_WORKFLOW = (
    Path(__file__).parent.parent / ".github" / "workflows" / "blender-workflows.yml"
)
MACOS_TOOLCHAIN_ACTION = (
    Path(__file__).parent.parent
    / ".github"
    / "actions"
    / "select-macos-toolchain"
    / "action.yml"
)
PREFLIGHT_WORKFLOW = (
    Path(__file__).parent.parent
    / ".github"
    / "workflows"
    / "browser-store-preflight.yml"
)
SYNC_SCRIPT = Path(__file__).with_name("sync-cargo-workspace-version.ps1")
REFRESH_SCRIPT = Path(__file__).with_name("refresh-release-please-prs.ps1")
GUI_E2E_SCRIPT = Path(__file__).with_name("run-gui-e2e.ps1")
CLI_E2E_SCRIPT = Path(__file__).with_name("test-cli-e2e.ps1")
ROOT = Path(__file__).parent.parent
GIT_ATTRIBUTES = ROOT / ".gitattributes"
MARKETPLACE = ROOT / ".claude-plugin" / "marketplace.json"
ROOT_PLUGIN = ROOT / ".codex-plugin" / "plugin.json"
MARKETPLACE_PLUGIN = ROOT / "plugins" / "dcc-cua-computer-use"
README = ROOT / "README.md"
README_ZH = ROOT / "README.zh-CN.md"
CLI_SKILL = ROOT / "skills" / "cua-cli" / "SKILL.md"
MARKETPLACE_CUA_SKILL = (
    ROOT
    / "plugins"
    / "dcc-cua-computer-use"
    / "skills"
    / "cua-cli"
    / "SKILL.md"
)
ROOT_MODEL_QUALITY = ROOT / "skills" / "dcc-model-quality"
MARKETPLACE_MODEL_QUALITY = (
    MARKETPLACE_PLUGIN / "skills" / "dcc-model-quality"
)
CHECKOUT_ACTION = "actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1"
DOWNLOAD_ACTION = "actions/download-artifact@d3f86a106a0bac45b974a628896c90dbdf5c8093"
UPLOAD_ACTION = "actions/upload-artifact@ea165f8d65b6e75b540449e92b4886f43607fa02"
RELEASE_PLEASE_ACTION = (
    "googleapis/release-please-action@45996ed1f6d02564a971a2fa1b5860e934307cf7"
)
CI_EXECUTABLE_SURFACE_SHA256 = (
    "3fc52a0d9fa745043178898c04758e1415aad99b97ec912fff17e22c3df09489"
)
VERIFY_TIMEOUT = "${{ matrix.verify_job_minutes }}"
PYTHON_BYTECODE_SUFFIXES = {".pyc", ".pyo"}


_YAML_META_TOKEN = re.compile(r"(?:^|[\s\[{:,-])[&*][A-Za-z_][\w.-]*")
_YAML_TAG_TOKEN = re.compile(r"(?:^|[\s\[{:,-])![A-Za-z_][\w!.-]*")


def _strip_yaml_comment(value: str) -> str:
    quote = None
    escaped = False
    for index, character in enumerate(value):
        if quote == '"' and character == "\\" and not escaped:
            escaped = True
            continue
        if character in ("'", '"') and not escaped:
            if quote is None:
                quote = character
            elif quote == character:
                quote = None
        if (
            character == "#"
            and quote is None
            and (index == 0 or value[index - 1].isspace())
        ):
            return value[:index].rstrip()
        escaped = False
    if quote is not None:
        raise AssertionError("unterminated quoted YAML scalar")
    return value.rstrip()


def _bundle_source_files(root: Path) -> dict[str, bytes]:
    return {
        path.relative_to(root).as_posix(): path.read_bytes()
        for path in root.rglob("*")
        if path.is_file()
        and "__pycache__" not in path.parts
        and path.suffix not in PYTHON_BYTECODE_SUFFIXES
    }


def _split_yaml_mapping_entry(value: str) -> tuple[str, str]:
    quote = None
    escaped = False
    for index, character in enumerate(value):
        if quote == '"' and character == "\\" and not escaped:
            escaped = True
            continue
        if character in ("'", '"') and not escaped:
            if quote is None:
                quote = character
            elif quote == character:
                quote = None
        elif character == ":" and quote is None:
            key = value[:index].strip()
            if not key:
                raise AssertionError("empty YAML mapping key")
            if key == "<<":
                raise AssertionError("YAML merge keys are forbidden")
            return key, value[index + 1 :].strip()
        escaped = False
    raise AssertionError(f"expected YAML mapping entry: {value!r}")


def _assert_plain_yaml_scalar(value: str) -> str:
    scalar = _strip_yaml_comment(value)
    if not scalar:
        raise AssertionError("empty inline YAML scalar")
    if _YAML_META_TOKEN.search(scalar) or _YAML_TAG_TOKEN.search(scalar):
        raise AssertionError("YAML anchors, aliases, and tags are forbidden")
    return scalar


class _RestrictedWorkflowYamlParser:
    """Parse the reviewed GitHub Actions YAML subset without implicit YAML types."""

    def __init__(self, workflow: str):
        normalized = workflow.replace("\r\n", "\n").replace("\r", "\n")
        if normalized.startswith("\ufeff"):
            raise AssertionError("YAML byte-order marks are forbidden")
        self.lines = normalized.split("\n")
        for line in self.lines:
            if "\t" in line[: len(line) - len(line.lstrip())]:
                raise AssertionError("tabs are forbidden in YAML indentation")
            if line.startswith(("%", "---", "...")):
                raise AssertionError(
                    "YAML directives and document markers are forbidden"
                )

    @staticmethod
    def _indent(line: str) -> int:
        return len(line) - len(line.lstrip(" "))

    def _next_content(self, index: int) -> tuple[int, str] | None:
        while index < len(self.lines):
            stripped = self.lines[index].strip()
            if stripped and not stripped.startswith("#"):
                return index, self.lines[index]
            index += 1
        return None

    def parse(self):
        first = self._next_content(0)
        if first is None:
            raise AssertionError("workflow YAML is empty")
        index, line = first
        if self._indent(line) != 0:
            raise AssertionError("workflow root must start at indentation zero")
        value, index = self._parse_node(index, 0)
        if self._next_content(index) is not None:
            raise AssertionError("unexpected trailing YAML content")
        return value

    def _parse_node(self, index: int, indent: int):
        line = self.lines[index]
        if self._indent(line) != indent:
            raise AssertionError("unexpected YAML indentation")
        if line[indent:].startswith("- "):
            return self._parse_sequence(index, indent)
        return self._parse_mapping(index, indent)

    def _parse_mapping(self, index: int, indent: int, initial=None):
        mapping = {} if initial is None else initial
        while True:
            content = self._next_content(index)
            if content is None:
                return mapping, len(self.lines)
            index, line = content
            current_indent = self._indent(line)
            if current_indent < indent:
                return mapping, index
            if current_indent > indent:
                raise AssertionError("unexpected nested YAML mapping content")
            text = line[indent:]
            if text.startswith("- "):
                return mapping, index
            key, raw_value = _split_yaml_mapping_entry(text)
            if key in mapping:
                raise AssertionError(f"duplicate YAML mapping key: {key}")
            mapping[key], index = self._parse_mapping_value(
                raw_value, index + 1, indent
            )

    def _parse_mapping_value(self, raw_value: str, index: int, key_indent: int):
        raw_value = _strip_yaml_comment(raw_value)
        if raw_value in ("|", "|-", "|+", ">", ">-", ">+"):
            return self._parse_block_scalar(index, key_indent, raw_value)
        if raw_value:
            return _assert_plain_yaml_scalar(raw_value), index
        child = self._next_content(index)
        if child is None:
            return None, len(self.lines)
        child_index, child_line = child
        child_indent = self._indent(child_line)
        if child_indent <= key_indent:
            return None, child_index
        if child_indent != key_indent + 2:
            raise AssertionError("YAML nesting must use two-space indentation")
        return self._parse_node(child_index, child_indent)

    def _parse_block_scalar(self, index: int, key_indent: int, style: str):
        block_indent = key_indent + 2
        block_lines = []
        while index < len(self.lines):
            line = self.lines[index]
            if line.strip() and self._indent(line) <= key_indent:
                break
            if line.strip() and self._indent(line) < block_indent:
                raise AssertionError("invalid block scalar indentation")
            block_lines.append(line[block_indent:] if line.strip() else "")
            index += 1
        while block_lines and not block_lines[-1]:
            block_lines.pop()
        text = "\n".join(block_lines)
        if style in ("|", ">"):
            text += "\n"
        return {"style": style, "text": text}, index

    def _parse_sequence(self, index: int, indent: int):
        sequence = []
        while True:
            content = self._next_content(index)
            if content is None:
                return sequence, len(self.lines)
            index, line = content
            current_indent = self._indent(line)
            if current_indent < indent:
                return sequence, index
            if current_indent != indent or not line[indent:].startswith("- "):
                return sequence, index
            item = line[indent + 2 :]
            try:
                key, raw_value = _split_yaml_mapping_entry(item)
            except AssertionError:
                sequence.append(_assert_plain_yaml_scalar(item))
                index += 1
                continue
            mapping = {}
            mapping[key], index = self._parse_mapping_value(
                raw_value, index + 1, indent + 2
            )
            mapping, index = self._parse_mapping(index, indent + 2, mapping)
            sequence.append(mapping)


def _ci_executable_surface(workflow: str) -> str:
    parsed = _RestrictedWorkflowYamlParser(workflow).parse()
    expected_root_keys = {"name", "on", "permissions", "concurrency", "jobs"}
    if set(parsed) != expected_root_keys:
        raise AssertionError("unexpected top-level CI workflow keys")
    jobs = parsed["jobs"]
    if not isinstance(jobs, dict) or set(jobs) != {
        "browser-extension",
        "plan",
        "policy",
        "verify",
        "e2e",
        "ci-result",
    }:
        raise AssertionError("CI workflow job graph differs from the reviewed graph")
    return json.dumps(parsed, ensure_ascii=True, sort_keys=True, separators=(",", ":"))


class ReleaseWorkflowTests(unittest.TestCase):
    def test_extension_publication_preserves_updater_checksum_sidecars(self):
        workflow = _RestrictedWorkflowYamlParser(
            WORKFLOW.read_text(encoding="utf-8")
        ).parse()
        steps = workflow["jobs"]["package-browser-extension"]["steps"]
        package = next(
            step for step in steps if step.get("name") == "Package browser extensions"
        )
        run = package["run"]["text"]
        self.assertNotRegex(run, r"(?m)^\s*rm\s.*\.sha256")
        self.assertIn(
            "python -B scripts/release_integrity.py write-extension-checksums", run
        )
        self.assertLess(
            run.index("firefox-sources.zip"), run.index("write-extension-checksums")
        )
        verify = next(
            step for step in steps
            if step.get("name") == "Verify browser extension asset set"
        )
        self.assertLess(steps.index(package), steps.index(verify))

    def test_native_release_budget_covers_cold_intel_build_and_artifact_checks(self):
        workflow = _RestrictedWorkflowYamlParser(
            WORKFLOW.read_text(encoding="utf-8")
        ).parse()
        self.assertEqual(
            workflow["jobs"]["build"]["timeout-minutes"],
            "${{ matrix.platform == 'macos-x86_64' && 90 || 45 }}",
        )

    def test_intel_e2e_reserves_time_for_cold_build_and_cache_cleanup(self):
        workflow = _RestrictedWorkflowYamlParser(
            CI_WORKFLOW.read_text(encoding="utf-8")
        ).parse()
        self.assertEqual(
            workflow["jobs"]["e2e"]["timeout-minutes"],
            "${{ startsWith(matrix.os, 'macos-') && 120 || 90 }}",
        )

    def test_check_selection_is_shared_and_results_fail_closed(self):
        for name, job in (("ci-checks", "policy"), ("blender-workflows", "verify"),
                          ("perf-benchmarks", "headless-benchmarks"),
                          ("vx-just-toolchain", "toolchain"), ("release-please", "validate")):
            path = ROOT / ".github/workflows" / (name + ".yml")
            jobs = _RestrictedWorkflowYamlParser(path.read_text(encoding="utf-8")).parse()["jobs"]
            self.assertEqual(jobs["plan"]["uses"], "./.github/workflows/plan-checks.yml")
            self.assertEqual(jobs[job]["needs"], "plan")
            self.assertIn("needs.plan.outputs.tier", jobs[job]["if"])

        ci = _RestrictedWorkflowYamlParser(CI_WORKFLOW.read_text(encoding="utf-8")).parse()
        summary = ci["jobs"]["ci-result"]
        self.assertEqual(
            summary["if"],
            "always() && (github.event_name != 'pull_request' || github.event.action != 'labeled' || github.event.label.name == 'ci:macos')",
        )
        script = summary["steps"][0]["run"]["text"]
        bash = (shutil.which("bash", path=str(Path(os.environ.get("ProgramFiles", "C:/Program Files"),
                                                   "Git/bin"))) if os.name == "nt" else shutil.which("bash"))
        if bash is None:
            self.skipTest("bash is required to exercise the CI result")
        for tier, browser, native in (("docs", False, False), ("browser", True, False),
                                      ("native", False, True), ("native", True, True),
                                      ("full", True, True)):
            expected = "success" if native else "skipped"
            env = dict(os.environ, PLAN_RESULT="success", CI_TIER=tier, BROWSER_PLANNED=str(browser).lower(),
                       POLICY_RESULT=expected, VERIFY_RESULT=expected, E2E_RESULT=expected,
                       BROWSER_RESULT="success" if browser else "skipped")
            for change in ({}, {"PLAN_RESULT": "failure"}, {"E2E_RESULT": "cancelled"},
                           {"BROWSER_RESULT": "failure"}, {"CI_TIER": "unknown"}):
                with self.subTest(tier=tier, change=change):
                    status = subprocess.run([bash, "--noprofile", "--norc", "-c", script],
                                            env={**env, **change}, timeout=10)
                    self.assertEqual(status.returncode == 0, not change)

    def test_main_push_cannot_silently_skip_release_planning(self):
        workflow = _RestrictedWorkflowYamlParser(WORKFLOW.read_text(encoding="utf-8")).parse()
        self.assertIn("main", workflow["on"]["push"]["branches"])
        self.assertEqual(workflow["jobs"]["release-please"]["needs"], "validate")
        self.assertNotIn("if", workflow["jobs"]["release-please"])
        self.assertNotIn("DCC_CUA_RELEASE_READY", WORKFLOW.read_text(encoding="utf-8"))
        self.assertNotIn("DCC_CUA_RELEASE_READY", RESUME_WORKFLOW.read_text(encoding="utf-8"))

    def test_intel_nextest_retains_output_without_weakening_the_suite(self):
        workflow = _RestrictedWorkflowYamlParser(
            CI_WORKFLOW.read_text(encoding="utf-8")
        ).parse()
        verify = workflow["jobs"]["verify"]
        steps = verify["steps"]
        diagnostic = next(step for step in steps if step.get("id") == "intel-nextest")
        self.assertEqual(diagnostic["if"], "matrix.platform == 'macos-x86_64'")
        self.assertEqual(
            diagnostic["timeout-minutes"],
            "${{ fromJSON(steps.intel-nextest-budget.outputs.minutes) }}",
        )
        self.assertNotIn("continue-on-error", diagnostic)
        self.assertIn(
            "cargo nextest run --workspace --all-targets --locked",
            diagnostic["run"]["text"],
        )
        upload = steps[steps.index(diagnostic) + 1]
        self.assertEqual(upload["uses"], UPLOAD_ACTION)
        self.assertEqual(upload["if"], "always() && matrix.platform == 'macos-x86_64'")
        self.assertEqual(upload["with"]["retention-days"], "1")
        self.assertEqual(upload["with"]["if-no-files-found"], "error")
        self.assertIn("artifacts/ci-diagnostics/intel-nextest/", upload["with"]["path"])
        normal = next(
            step for step in steps
            if step.get("run") == "cargo nextest run --workspace --all-targets --locked"
        )
        self.assertEqual(normal["if"], "matrix.platform != 'macos-x86_64'")
        bash = (
            shutil.which("bash", path=str(Path(
                os.environ.get("ProgramFiles", "C:/Program Files"), "Git/bin"
            )))
            if os.name == "nt" else shutil.which("bash")
        )
        if bash is None:
            self.skipTest("bash is required to exercise the CI shell pipeline")
        for code in (0, 17):
            with self.subTest(exit_code=code), tempfile.TemporaryDirectory() as directory:
                fake = (
                    'cargo() { printf "args=%s\\n" "$*"; '
                    f'echo test-progress; echo test-error >&2; return {code}; }}\n'
                )
                result = subprocess.run(
                    [bash, "--noprofile", "--norc", "-c", fake + diagnostic["run"]["text"]],
                    cwd=directory, capture_output=True, text=True, timeout=10,
                )
                self.assertEqual(result.returncode, code, result.stderr)
                saved = Path(directory, "artifacts/ci-diagnostics/intel-nextest/nextest.log").read_text()
                self.assertIn("args=nextest run --workspace --all-targets --locked", saved)
                self.assertIn("test-progress", saved)
                self.assertIn("test-error", saved)
                status = Path(directory, "artifacts/ci-diagnostics/intel-nextest/exit.txt").read_text()
                self.assertIn(f"exit_code={code} ", status)

    def intel_check_diagnostics(self):
        workflow = _RestrictedWorkflowYamlParser(
            CI_WORKFLOW.read_text(encoding="utf-8")
        ).parse()
        verify = workflow["jobs"]["verify"]
        steps = verify["steps"]
        diagnostic = next(step for step in steps if step.get("id") == "intel-check")
        return verify, steps, diagnostic

    def test_intel_check_leaves_time_to_upload_failure_diagnostics(self):
        verify, steps, diagnostic = self.intel_check_diagnostics()
        self.assertEqual(diagnostic["if"], "matrix.platform == 'macos-x86_64'")
        self.assertEqual(
            diagnostic["timeout-minutes"],
            "${{ fromJSON(steps.intel-check-budget.outputs.minutes) }}",
        )
        self.assertNotIn("continue-on-error", diagnostic)
        upload = steps[steps.index(diagnostic) + 1]
        self.assertEqual(upload["uses"], UPLOAD_ACTION)
        self.assertEqual(upload["if"], "always() && matrix.platform == 'macos-x86_64'")
        self.assertEqual(upload["with"]["retention-days"], "1")
        self.assertIn("artifacts/ci-diagnostics/intel-check/", upload["with"]["path"]["text"])
        self.assertIn("/artifacts/", (ROOT / ".gitignore").read_text().splitlines())
        runs = [step.get("run", "") for step in steps]
        for command in (
            "cargo clippy --workspace --all-targets --locked -- -D warnings",
            "cargo nextest run --workspace --all-targets --locked",
            "cargo test --workspace --doc --locked",
        ):
            self.assertIn(command, runs)

    def test_intel_check_pipeline_retains_output_and_actual_cargo_failure(self):
        _, _, diagnostic = self.intel_check_diagnostics()
        # Windows' system32 bash is WSL, not the CI shell. Never invoke it.
        bash = (
            shutil.which("bash", path=str(Path(
                os.environ.get("ProgramFiles", "C:/Program Files"), "Git/bin"
            )))
            if os.name == "nt" else shutil.which("bash")
        )
        if bash is None:
            self.skipTest("bash is required to exercise the CI shell pipeline")
        for code in (0, 17):
            with self.subTest(exit_code=code), tempfile.TemporaryDirectory() as directory:
                # A shell function stands in for Cargo; no compiler, Host or UI starts.
                fake = f'cargo() {{ echo compiler-progress; echo compiler-error >&2; return {code}; }}\n'
                result = subprocess.run(
                    [bash, "--noprofile", "--norc", "-c", fake + diagnostic["run"]["text"]],
                    cwd=directory, capture_output=True, text=True, timeout=10,
                )
                self.assertEqual(result.returncode, code, result.stderr)
                saved = Path(directory, "artifacts/ci-diagnostics/intel-check/cargo-check.log").read_text()
                self.assertIn("compiler-progress", saved)
                self.assertIn("compiler-error", saved)
                status = Path(directory, "artifacts/ci-diagnostics/intel-check/exit.txt").read_text()
                self.assertIn(f"exit_code={code} ", status)

    def test_intel_diagnostic_signals_cannot_record_success(self):
        workflow = _RestrictedWorkflowYamlParser(
            CI_WORKFLOW.read_text(encoding="utf-8")
        ).parse()
        steps = workflow["jobs"]["verify"]["steps"]
        bash = (
            shutil.which("bash", path=str(Path(
                os.environ.get("ProgramFiles", "C:/Program Files"), "Git/bin"
            )))
            if os.name == "nt" else shutil.which("bash")
        )
        if bash is None:
            self.skipTest("bash is required to exercise the CI shell pipeline")
        for phase in ("check", "nextest"):
            diagnostic = next(s for s in steps if s.get("id") == f"intel-{phase}")
            for signal, code in (("INT", 130), ("TERM", 143)):
                with self.subTest(phase=phase, signal=signal), tempfile.TemporaryDirectory() as directory:
                    fake = f'cargo() {{ echo interrupted-cargo; kill -s {signal} "$$"; }}\n'
                    result = subprocess.run(
                        [bash, "--noprofile", "--norc", "-c", fake + diagnostic["run"]["text"]],
                        cwd=directory, capture_output=True, text=True, timeout=10,
                    )
                    receipt = Path(directory, f"artifacts/ci-diagnostics/intel-{phase}/exit.txt").read_text()
                    self.assertIn(f"exit_code={code} ", receipt)
                    self.assertEqual(result.returncode, code, result.stderr)

    def test_intel_budgets_use_the_current_job_cumulative_deadline(self):
        workflow = _RestrictedWorkflowYamlParser(
            CI_WORKFLOW.read_text(encoding="utf-8")
        ).parse()
        self.assertEqual(workflow["permissions"]["actions"], "read")
        verify = workflow["jobs"]["verify"]
        self.assertEqual(verify["timeout-minutes"], VERIFY_TIMEOUT)
        self.assertEqual(
            verify["name"],
            "verify (${{ matrix.os }}, ${{ matrix.platform }}"
            "${{ matrix.arch && format(', {0}', matrix.arch) || '' }})",
        )
        self.assertEqual(
            {row["platform"]: row["verify_job_minutes"] for row in FULL},
            {"windows-x86_64": 45, "linux-x86_64": 45,
             "macos-aarch64": 45, "macos-x86_64": 60},
        )
        steps = verify["steps"]
        for phase, maximum in (("check", 35), ("nextest", 25)):
            with self.subTest(phase=phase):
                diagnostic = next(s for s in steps if s.get("id") == f"intel-{phase}")
                budget = steps[steps.index(diagnostic) - 1]
                self.assertEqual(budget["id"], f"intel-{phase}-budget")
                self.assertEqual(budget["if"], "matrix.platform == 'macos-x86_64'")
                self.assertEqual(budget["timeout-minutes"], "2")
                self.assertEqual(budget["env"]["GH_TOKEN"], "${{ github.token }}")
                self.assertEqual(budget["env"]["CI_JOB_MINUTES"], VERIFY_TIMEOUT)
                script = budget["run"]["text"]
                self.assertIn('bash scripts/resolve_ci_job_start.sh', script)
                self.assertIn('--job-minutes "$CI_JOB_MINUTES" --reserve-minutes 3', script)
                self.assertIn(f'--maximum-minutes {maximum}', script)
                self.assertIn('"$GITHUB_OUTPUT"', script)
                self.assertNotIn("continue-on-error", budget)
        resolver = (CI_WORKFLOW.parent.parent.parent / "scripts/resolve_ci_job_start.sh").read_text(encoding="utf-8")
        for expected in ("$GITHUB_RUN_ID/attempts/$GITHUB_RUN_ATTEMPT/jobs",
                         '.runner_name == env.RUNNER_NAME', '.status == "in_progress"',
                         'verify (macos-26-intel, macos-x86_64, x86_64)', 'length == 1',
                         '[.started_at, .steps[0].started_at] | map(select(type == "string")) | min'):
            self.assertIn(expected, resolver)
        policy = workflow["jobs"]["policy"]["steps"]
        self.assertIn(
            "python -B -m unittest scripts.test_ci_job_budget",
            [s.get("run") for s in policy],
        )

    def test_intel_cold_build_keeps_the_full_nextest_phase_budget(self):
        workflow = _RestrictedWorkflowYamlParser(
            CI_WORKFLOW.read_text(encoding="utf-8")
        ).parse()
        verify = workflow["jobs"]["verify"]
        intel = next(
            row for row in FULL
            if row["platform"] == "macos-x86_64"
        )
        # Run 43982375067: cold check + Clippy consumed 20m54s; nextest
        # then spent 16m38s compiling before its 2,070 tests could start.
        start = datetime(2026, 11, 16, 23, 48, 27, tzinfo=timezone.utc)
        job_minutes = int(intel["verify_job_minutes"])
        self.assertEqual(
            remaining_minutes(
                start.isoformat(), start + timedelta(minutes=20, seconds=54),
                job_minutes=job_minutes, reserve_minutes=3, maximum_minutes=25,
            ),
            25,
        )

    def test_only_ci_artifact_readback_opts_in_to_build_metadata(self):
        ci = CI_WORKFLOW.read_text(encoding="utf-8")
        release = WORKFLOW.read_text(encoding="utf-8")
        self.assertEqual(ci.count("--allow-ci-build-metadata"), 1)
        readback = ci[ci.index("      - name: Verify downloaded immutable native artifact") :]
        self.assertIn("--allow-ci-build-metadata", readback)
        self.assertNotIn("--allow-ci-build-metadata", release)

    def test_release_cli_failure_stdout_contract_cannot_be_orphaned_from_ci(self):
        workflow = CI_WORKFLOW.read_text(encoding="utf-8")
        script = CLI_E2E_SCRIPT.read_text(encoding="utf-8")
        e2e = workflow[workflow.index("  e2e:") :]

        self.assertIn("cargo build --release --locked -p dcc-cua-cli", e2e)
        self.assertIn("./scripts/test-cli-e2e.ps1 -Binary $binary", e2e)
        self.assertIn("Assert-CommandFailureStdoutContract", script)
        self.assertIn("RedirectStandardOutput", script)
        self.assertIn("RedirectStandardError", script)
        self.assertIn("definitely-not-a-command", script)
        self.assertIn("RELEASE_PRIVATE_ARGUMENT_8e1ab4", script)
        self.assertIn("RELEASE_PRIVATE_OPTION_351cc7", script)
        self.assertIn("dcc-cua could not complete the command", script)
        self.assertIn("fixtures\\hostile_host.rs", script)
        self.assertIn("CHILD_PRIVATE_DIAGNOSTIC_7e87d1", script)
        self.assertIn('"host-call", "--spawn", $hostileHost', script)
        self.assertIn("os.pipe()", script)
        self.assertIn("os.close(read_fd)", script)
        self.assertIn("process.communicate(timeout=10)", script)
        self.assertIn("process.kill()", script)
        self.assertIn(
            "closed stdout did not emit exactly one fixed safe diagnostic", script
        )

    def test_final_native_archives_execute_documentation_parity_gate(self):
        workflow = WORKFLOW.read_text(encoding="utf-8")

        for document in ("README.md", "README.zh-CN.md"):
            self.assertIn(f"cp {document} target/release/{document}", workflow)
            self.assertIn(document, workflow)
        self.assertGreaterEqual(
            workflow.count("release_integrity.py verify-native-docs"), 2
        )
        self.assertIn('--archive "$archive" --source .', workflow)
        self.assertIn('--archive "$native_archive" --source .', workflow)

    def test_release_documentation_has_platform_stable_line_endings(self):
        attributes = {
            line.strip()
            for line in GIT_ATTRIBUTES.read_text(encoding="utf-8").splitlines()
            if line.strip() and not line.lstrip().startswith("#")
        }

        self.assertTrue(
            {
                "/README.md text eol=lf",
                "/README.zh-CN.md text eol=lf",
                "/skills/cua-cli/SKILL.md text eol=lf",
                "/skills/dcc-model-quality/** text eol=lf",
                "/plugins/dcc-cua-computer-use/skills/cua-cli/SKILL.md text eol=lf",
                "/plugins/dcc-cua-computer-use/skills/dcc-model-quality/** text eol=lf",
            }.issubset(attributes)
        )
        self.assertNotIn(b"\r", README.read_bytes())
        self.assertNotIn(b"\r", README_ZH.read_bytes())
        self.assertNotIn(b"\r", CLI_SKILL.read_bytes())
        self.assertNotIn(b"\r", MARKETPLACE_CUA_SKILL.read_bytes())
        model_quality_files = (
            "SKILL.md",
            "references/host-tools.md",
            "scripts/check_obj.py",
        )
        for bundle in (ROOT_MODEL_QUALITY, MARKETPLACE_MODEL_QUALITY):
            for relative in model_quality_files:
                self.assertNotIn(b"\r", (bundle / relative).read_bytes())

    def test_release_matrix_builds_every_supported_native_target(self):
        workflow = WORKFLOW.read_text(encoding="utf-8")

        expected_jobs = (
            ("windows-latest", "windows-x86_64", "x86_64-pc-windows-msvc"),
            ("ubuntu-latest", "linux-x86_64", "x86_64-unknown-linux-gnu"),
            ("macos-15", "macos-aarch64", "aarch64-apple-darwin"),
            ("macos-26-intel", "macos-x86_64", "x86_64-apple-darwin"),
        )
        build_matrix = workflow[
            workflow.index("  build:") : workflow.index("  attach-assets:")
        ]
        for runner, artifact, target in expected_jobs:
            self.assertIn(
                f"- os: {runner}\n            platform: {artifact}\n"
                f"            target: {target}\n",
                build_matrix,
            )
        self.assertIn('if [ "$host" != "$EXPECTED_TARGET" ]; then', build_matrix)
        self.assertIn("EXPECTED_TARGET: ${{ matrix.target }}", build_matrix)

    def test_release_upload_fails_closed_until_all_target_assets_exist(self):
        workflow = WORKFLOW.read_text(encoding="utf-8")
        attach_assets = workflow[
            workflow.index("  attach-assets:") : workflow.index(
                "  package-browser-extension:"
            )
        ]

        checkout = attach_assets.index(CHECKOUT_ACTION)
        download = attach_assets.index(DOWNLOAD_ACTION)
        verify = attach_assets.index("scripts/release_integrity.py verify-provenance")
        upload = attach_assets.index("scripts/publish_verified_release.py")
        self.assertLess(checkout, download)
        self.assertLess(download, verify)
        self.assertLess(verify, upload)
        self.assertIn(
            "ref: ${{ needs.release-please.outputs.source_sha }}", attach_assets
        )

    def test_native_release_download_uses_the_exact_verified_matrix_plan(self):
        workflow = WORKFLOW.read_text(encoding="utf-8")
        build_matrix = workflow[
            workflow.index("  build:") : workflow.index("  attach-assets:")
        ]
        consolidate_native = workflow[
            workflow.index("  consolidate-native:") : workflow.index("  attach-assets:")
        ]

        self.assertIn("name: dcc-cua-native-${{ matrix.platform }}", build_matrix)
        self.assertIn(
            "scripts/release_integrity.py write-native-plan", consolidate_native
        )
        self.assertIn("actions/artifacts/$artifact_id/zip", consolidate_native)
        self.assertIn("scripts/release_integrity.py verify-extract", consolidate_native)
        self.assertNotIn("pattern: dcc-cua-native-*", consolidate_native)

    def test_intel_macos_release_target_runs_the_native_ci_contract(self):
        workflow = CI_WORKFLOW.read_text(encoding="utf-8")

        parsed = _RestrictedWorkflowYamlParser(workflow).parse()
        for job in ("verify", "e2e"):
            self.assertEqual(parsed["jobs"][job]["strategy"]["matrix"],
                             "${{ fromJSON(needs.plan.outputs.matrix) }}")
            lanes = [{key: str(value) for key, value in row.items()
                      if job == "verify" or key != "verify_job_minutes"} for row in FULL]
            expected = {"os": "macos-26-intel", "platform": "macos-x86_64", "arch": "x86_64"}
            if job == "verify":
                expected["verify_job_minutes"] = "60"
            self.assertEqual(
                [lane for lane in lanes if lane["os"] == "macos-26-intel"],
                [expected],
            )
        self.assertGreaterEqual(
            workflow.count("if: startsWith(matrix.os, 'macos-')"), 3
        )
        self.assertNotIn("if: matrix.os == 'macos-latest'", workflow)

    def test_hosted_macos_runner_labels_and_architectures_are_explicit(self):
        ci = _RestrictedWorkflowYamlParser(
            CI_WORKFLOW.read_text(encoding="utf-8")
        ).parse()
        blender = _RestrictedWorkflowYamlParser(
            BLENDER_WORKFLOW.read_text(encoding="utf-8")
        ).parse()
        release = _RestrictedWorkflowYamlParser(
            WORKFLOW.read_text(encoding="utf-8")
        ).parse()

        expected_ci = {
            "verify": {
                "os": "macos-15",
                "platform": "macos-aarch64",
                "arch": "arm64",
                "verify_job_minutes": "45",
            },
            "e2e": {
                "os": "macos-15",
                "platform": "macos-aarch64",
                "arch": "arm64",
            },
        }
        for job, expected_arm in expected_ci.items():
            self.assertEqual(ci["jobs"][job]["strategy"]["matrix"],
                             "${{ fromJSON(needs.plan.outputs.matrix) }}")
            lanes = [{key: str(value) for key, value in row.items()
                      if job == "verify" or key != "verify_job_minutes"} for row in FULL]
            self.assertEqual(
                [lane for lane in lanes if lane.get("platform") == "macos-aarch64"],
                [expected_arm],
            )

        self.assertEqual(blender["jobs"]["verify"]["strategy"]["matrix"],
                         "${{ fromJSON(needs.plan.outputs.blender) }}")
        self.assertEqual(
            plan_checks(["version.txt"], "push")["blender"]["include"],
            [{"os": "windows-latest"}, {"os": "ubuntu-latest"},
             {"os": "macos-15", "arch": "arm64"}],
        )

        release_lanes = release["jobs"]["build"]["strategy"]["matrix"]["include"]
        self.assertEqual(
            [lane for lane in release_lanes if lane.get("os", "").startswith("macos-")],
            [
                {
                    "os": "macos-15",
                    "platform": "macos-aarch64",
                    "target": "aarch64-apple-darwin",
                    "archive": "tar.gz",
                    "arch": "arm64",
                },
                {
                    "os": "macos-26-intel",
                    "platform": "macos-x86_64",
                    "target": "x86_64-apple-darwin",
                    "archive": "tar.gz",
                    "arch": "x86_64",
                },
            ],
        )

    def test_macos_gui_fixture_is_rebuilt_for_the_exact_runner_architecture(self):
        script = GUI_E2E_SCRIPT.read_text(encoding="utf-8")

        self.assertIn("$macArchitecture = (& uname -m).Trim()", script)
        self.assertIn('$macTarget = "$macArchitecture-apple-macos13.0"', script)
        self.assertIn("& xcrun swiftc", script)
        self.assertIn("-target $macTarget", script)
        self.assertIn("& file $appKitExecutable", script)
        self.assertIn("does not match runner architecture", script)

    def test_macos_builds_share_a_pinned_supported_xcode_and_sdk_contract(self):
        release = WORKFLOW.read_text(encoding="utf-8")
        ci = CI_WORKFLOW.read_text(encoding="utf-8")
        blender = BLENDER_WORKFLOW.read_text(encoding="utf-8")
        action = MACOS_TOOLCHAIN_ACTION.read_text(encoding="utf-8")

        self.assertIn("macos-15", release)
        self.assertNotIn("macos-15-intel", release)
        ci_runners = {lane["os"] for lane in FULL}
        self.assertIn("macos-15", ci_runners)
        self.assertNotIn("macos-15-intel", ci_runners)
        for workflow in (release, ci, blender):
            self.assertIn("expected-runner: ${{ matrix.os }}", workflow)
        for workflow in (ci, blender):
            self.assertIn("./.github/actions/select-macos-toolchain", workflow)
        self.assertIn("macos-26-intel", release)
        self.assertIn("macos-26-intel", ci_runners)
        self.assertEqual(ci.count("./.github/actions/select-macos-toolchain"), 2)
        self.assertEqual(blender.count("./.github/actions/select-macos-toolchain"), 1)
        reviewed_toolchain = (
            "dcc-mcp/dcc-cua/.github/actions/select-macos-toolchain@"
            "1f876ffcf7495604c2f79972eccd1263a007aa2e"
        )
        # Keep CI's local composite in sync with the reviewed release pin (Git LF bytes).
        self.assertEqual(
            hashlib.sha256(action.encode("utf-8")).hexdigest(),
            "3ed3b1d351a5c412dbf126c292d381d2c8d50b5dd5877dfa52dc2d471dfb7c5a",
        )
        self.assertEqual(release.count("select-macos-toolchain"), 1)
        jobs = _RestrictedWorkflowYamlParser(release).parse()["jobs"]
        build_steps = jobs["build"]["steps"]
        self.assertEqual(build_steps[0]["uses"], CHECKOUT_ACTION)
        self.assertEqual(
            build_steps[0]["with"]["ref"], "${{ needs.release-please.outputs.source_sha }}"
        )
        self.assertEqual(build_steps[1]["name"], "Verify native release source binding")
        self.assertEqual(
            build_steps[2],
            {
                "if": "contains(matrix.target, 'apple-darwin')",
                "uses": reviewed_toolchain,
                "with": {
                    "expected-runner": "${{ matrix.os }}",
                    "expected-arch": "${{ matrix.arch }}",
                },
            },
        )
        self.assertIn(
            {"run": "cargo build --release --locked -p dcc-cua-cli"}, build_steps[3:]
        )
        self.assertIn("macos-15:arm64|macos-26-intel:x86_64", action)
        self.assertIn(
            "/Applications/Xcode_${expected_xcode}.app/Contents/Developer", action
        )
        self.assertIn('expected_xcode="26.3"', action)
        self.assertIn('expected_xcode="26.6"', action)
        self.assertIn('actual_arch="$(uname -m)"', action)
        self.assertIn('if [ "$actual_arch" != "$EXPECTED_ARCH" ]; then', action)
        self.assertIn('xcode_version="$(xcodebuild -version', action)
        self.assertIn('if [ "$xcode_version" != "$expected_xcode" ]; then', action)
        self.assertIn('sdk_version="$(xcrun --sdk macosx --show-sdk-version)"', action)
        self.assertIn('if [[ "$sdk_version" != 26.* ]]; then', action)

    def test_policy_ci_runs_the_release_asset_verifier_regressions(self):
        workflow = CI_WORKFLOW.read_text(encoding="utf-8")

        self.assertIn(
            "python -B -m unittest scripts.test_verify_release_assets", workflow
        )
        self.assertIn("python -B -m unittest scripts.test_release_integrity", workflow)

    def test_release_refresh_regressions_run_in_policy_and_release_validation(self):
        ci = CI_WORKFLOW.read_text(encoding="utf-8")
        release = WORKFLOW.read_text(encoding="utf-8")

        self.assertIn(
            "python -B -m unittest scripts.test_refresh_release_please_prs", ci
        )
        self.assertIn("scripts.test_refresh_release_please_prs", release)

    def test_ci_source_sha_event_regressions_run_in_policy_and_release_validation(self):
        ci = CI_WORKFLOW.read_text(encoding="utf-8")
        release = WORKFLOW.read_text(encoding="utf-8")

        self.assertIn("python -B -m unittest scripts.test_select_ci_source_sha", ci)
        self.assertIn("scripts.test_select_ci_source_sha", release)

    def assert_ci_source_checkout_contract(self, workflow, *, subtests=True):
        surface_digest = hashlib.sha256(
            _ci_executable_surface(workflow).encode("utf-8")
        ).hexdigest()
        self.assertEqual(surface_digest, CI_EXECUTABLE_SURFACE_SHA256)
        jobs = (
            ("  browser-extension:", "  policy:"),
            ("  policy:", "  verify:"),
            ("  verify:", "  e2e:"),
            ("  e2e:", "  ci-result:"),
        )
        checkout_marker = f"      - uses: {CHECKOUT_ACTION}"
        select_marker = "      - name: Select immutable CI source SHA"
        verify_marker = "      - name: Verify exact CI source checkout"
        for start_marker, end_marker in jobs:
            start = workflow.index(start_marker)
            end = workflow.index(end_marker, start) if end_marker else len(workflow)
            job = "\n".join(
                line
                for line in workflow[start:end].splitlines()
                if not line.lstrip().startswith("#")
            )
            context = (
                self.subTest(job=start_marker.strip())
                if subtests
                else contextlib.nullcontext()
            )
            with context:
                self.assertEqual(job.count(select_marker), 1)
                self.assertEqual(job.count(checkout_marker), 1)
                self.assertEqual(job.count("actions/checkout@"), 1)
                self.assertEqual(job.count(verify_marker), 1)
                select = job.index(select_marker)
                checkout = job.index(checkout_marker)
                verify = job.index(verify_marker)
                self.assertLess(select, checkout)
                self.assertLess(checkout, verify)
                next_step = job.index("\n      - ", checkout + 1) + 1
                self.assertEqual(next_step, verify)

                select_step = job[select:checkout]
                for variable, expression in (
                    ("CI_EVENT_NAME", "${{ github.event_name }}"),
                    ("CI_EVENT_SHA", "${{ github.sha }}"),
                    (
                        "CI_PULL_REQUEST_HEAD_SHA",
                        "${{ github.event.pull_request.head.sha }}",
                    ),
                ):
                    self.assertIn(f"{variable}: {expression}", select_step)
                self.assertIn(
                    'pull_request) source_sha="$CI_PULL_REQUEST_HEAD_SHA"', select_step
                )
                self.assertIn(
                    'push|workflow_dispatch) source_sha="$CI_EVENT_SHA"', select_step
                )
                self.assertIn("*[!0-9a-f]*|'')", select_step)
                self.assertIn('[ "${#source_sha}" -ne 40 ]', select_step)
                self.assertIn(
                    'printf \'sha=%s\\n\' "$source_sha" >> "$GITHUB_OUTPUT"',
                    select_step,
                )

                checkout_end = job.index("\n      - ", checkout + 1)
                checkout_step = job[checkout:checkout_end]
                self.assertIn("ref: ${{ steps.ci-source.outputs.sha }}", checkout_step)
                self.assertIn("persist-credentials: false", checkout_step)
                self.assertNotIn("repository:", checkout_step)
                self.assertNotIn("path:", checkout_step)
                self.assertNotIn("ref: ${{ github.sha }}", checkout_step)

                verify_end = job.find("\n      - ", verify + 1)
                verify_step = job[verify:] if verify_end < 0 else job[verify:verify_end]
                self.assertIn(
                    "EXPECTED_SOURCE_SHA: ${{ steps.ci-source.outputs.sha }}",
                    verify_step,
                )
                self.assertIn(
                    "actual_source_sha=\"$(git rev-parse --verify 'HEAD^{commit}')\"",
                    verify_step,
                )
                self.assertIn(
                    'if [ "$actual_source_sha" != "$EXPECTED_SOURCE_SHA" ]; then',
                    verify_step,
                )
                trusted_integrity = (
                    'git show "$EXPECTED_SOURCE_SHA:'
                    'scripts/verify_ci_source_integrity.py" |\n'
                    "            python -B - --repository . "
                    '--expected "$EXPECTED_SOURCE_SHA"'
                )
                self.assertIn(trusted_integrity, verify_step)
                self.assertGreaterEqual(job.count(trusted_integrity), 2)

    def test_standalone_host_does_not_inherit_cli_companion_features(self):
        ci = CI_WORKFLOW.read_text(encoding="utf-8")
        step = ci.split("      - name: Verify standalone Host without companion dependencies", 1)[1]
        step = step.split("\n      - ", 1)[0]
        self.assertIn("runner.os == 'Windows' || runner.os == 'Linux'", step)
        self.assertIn("cargo tree --locked -p dcc-cua-host --no-default-features", step)
        self.assertIn("agent-buddy-(client|protocol)|sidecarkit", step)
        self.assertIn("cargo test --locked -p dcc-cua-host --no-default-features", step)
        self.assertNotIn("continue-on-error", step)

    def test_ci_builds_only_the_event_selected_immutable_source_checkout(self):
        self.assertIn("python -B -m unittest scripts.test_cua_private_display",
                      CI_WORKFLOW.read_text(encoding="utf-8"))
        self.assert_ci_source_checkout_contract(CI_WORKFLOW.read_text(encoding="utf-8"))

    def test_ci_source_checkout_rejects_an_additional_executable_job(self):
        ci = CI_WORKFLOW.read_text(encoding="utf-8")
        mutated = ci.replace(
            "jobs:\n  browser-extension:",
            "jobs:\n"
            "  unreviewed-execution:\n"
            "    runs-on: ubuntu-latest\n"
            "    steps:\n"
            "      - run: printf 'unreviewed execution\\n'\n\n"
            "  browser-extension:",
            1,
        )
        with self.assertRaises(AssertionError):
            self.assert_ci_source_checkout_contract(mutated, subtests=False)

    def test_ci_source_checkout_rejects_job_defaults_that_mutate_before_build(self):
        ci = CI_WORKFLOW.read_text(encoding="utf-8")
        mutated = ci.replace(
            f"  verify:\n    timeout-minutes: {VERIFY_TIMEOUT}",
            "  verify:\n"
            "    defaults:\n"
            "      run:\n"
            '        shell: bash -c \'grep -q "cargo check" {0} && '
            "git restore --source attacker-ref --worktree -- .; bash {0}'\n"
            f"    timeout-minutes: {VERIFY_TIMEOUT}",
            1,
        )
        with self.assertRaises(AssertionError):
            self.assert_ci_source_checkout_contract(mutated, subtests=False)

    def test_ci_source_checkout_rejects_execution_affecting_job_mappings(self):
        ci = CI_WORKFLOW.read_text(encoding="utf-8")
        insertions = (
            "    env:\n      UNREVIEWED_EXECUTION: enabled\n",
            "    permissions:\n      contents: write\n",
            "    container: ubuntu:24.04\n",
            "    services:\n      helper:\n        image: redis:7\n",
        )
        for insertion in insertions:
            mutated = ci.replace(
                f"  verify:\n    timeout-minutes: {VERIFY_TIMEOUT}",
                f"  verify:\n{insertion}    timeout-minutes: {VERIFY_TIMEOUT}",
                1,
            )
            with self.subTest(insertion=insertion), self.assertRaises(AssertionError):
                self.assert_ci_source_checkout_contract(mutated, subtests=False)

    def test_ci_source_checkout_rejects_execution_affecting_step_mappings(self):
        ci = CI_WORKFLOW.read_text(encoding="utf-8")
        original = "      - run: cargo check --workspace --all-targets --locked"
        mutations = (
            original + "\n        name: Unreviewed name",
            original + "\n        id: unreviewed-id",
            original + "\n        env:\n          UNREVIEWED_EXECUTION: enabled",
            original + "\n        if: always()",
            original + "\n        shell: bash",
            original + "\n        working-directory: crates",
            original + "\n        timeout-minutes: 44",
            original + "\n        continue-on-error: true",
        )
        for replacement in mutations:
            mutated = ci.replace(original, replacement, 1)
            with (
                self.subTest(replacement=replacement),
                self.assertRaises(AssertionError),
            ):
                self.assert_ci_source_checkout_contract(mutated, subtests=False)

    def test_ci_source_checkout_rejects_pre_and_post_reverify_mutations(self):
        ci = CI_WORKFLOW.read_text(encoding="utf-8")
        reverify = "      - name: Reverify immutable source before build"
        cargo_check = "      - run: cargo check --workspace --all-targets --locked"
        verify_start = ci.index("  verify:")
        reverify_start = ci.index(reverify, verify_start)
        before_reverify = (
            ci[:reverify_start]
            + "      - run: git restore --source attacker-ref --worktree -- .\n"
            + ci[reverify_start:]
        )
        mutations = (
            before_reverify,
            ci.replace(
                cargo_check,
                "      - run: git restore --source attacker-ref --worktree -- .\n"
                + cargo_check,
                1,
            ),
        )
        for mutated in mutations:
            with self.subTest(), self.assertRaises(AssertionError):
                self.assert_ci_source_checkout_contract(mutated, subtests=False)

    def test_ci_source_checkout_rejects_commented_and_multiline_decoys(self):
        ci = CI_WORKFLOW.read_text(encoding="utf-8")
        original = "      - run: cargo check --workspace --all-targets --locked"
        mutations = (
            ci.replace(
                original,
                "      # - run: cargo check --workspace --all-targets --locked\n"
                "      - run: printf 'decoy bypass\\n'",
                1,
            ),
            ci.replace(
                original,
                "      - run: |\n"
                "          GIT=git\n"
                '          source_swap() { "$@"; }\n'
                '          source_swap "$GIT" restore --source attacker-ref '
                "--worktree -- .\n"
                "          cargo check --workspace --all-targets --locked",
                1,
            ),
        )
        for mutated in mutations:
            with self.subTest(), self.assertRaises(AssertionError):
                self.assert_ci_source_checkout_contract(mutated, subtests=False)

    def test_ci_workflow_parser_rejects_anchors_aliases_and_duplicate_keys(self):
        ci = CI_WORKFLOW.read_text(encoding="utf-8")
        mutations = (
            ci.replace(
                f"    timeout-minutes: {VERIFY_TIMEOUT}",
                "    env: &unreviewed-env\n"
                "      UNREVIEWED_EXECUTION: enabled\n"
                f"    timeout-minutes: {VERIFY_TIMEOUT}",
                1,
            ),
            ci.replace(
                "      - run: cargo check --workspace --all-targets --locked",
                "      - run: cargo check --workspace --all-targets --locked\n"
                "        env: *unreviewed-env",
                1,
            ),
            ci.replace(
                "      - run: cargo check --workspace --all-targets --locked",
                "      - run: cargo check --workspace --all-targets --locked\n"
                "        run: printf 'duplicate run\\n'",
                1,
            ),
        )
        for mutated in mutations:
            with self.subTest(), self.assertRaises(AssertionError):
                self.assert_ci_source_checkout_contract(mutated, subtests=False)

    def test_ci_source_checkout_rejects_reviewer_merge_ref_counterexample(self):
        ci = CI_WORKFLOW.read_text(encoding="utf-8")
        mutated = ci.replace(
            "ref: ${{ steps.ci-source.outputs.sha }}",
            "ref: ${{ github.sha }}",
            1,
        )
        with self.assertRaises(AssertionError):
            self.assert_ci_source_checkout_contract(mutated, subtests=False)

    def test_ci_source_checkout_rejects_missing_ref_and_commented_decoys(self):
        ci = CI_WORKFLOW.read_text(encoding="utf-8")
        for replacement in (
            "# ref: ${{ steps.ci-source.outputs.sha }}",
            "fetch-depth: 1",
        ):
            mutated = ci.replace(
                "ref: ${{ steps.ci-source.outputs.sha }}", replacement, 1
            )
            with (
                self.subTest(replacement=replacement),
                self.assertRaises(AssertionError),
            ):
                self.assert_ci_source_checkout_contract(mutated, subtests=False)

    def test_ci_source_checkout_rejects_later_checkout_and_secondary_repository(self):
        ci = CI_WORKFLOW.read_text(encoding="utf-8")
        mutations = (
            ci.replace(
                "      - run: npm --prefix browser-extension/chrome ci",
                "      - uses: actions/checkout@v7\n"
                "      - run: npm --prefix browser-extension/chrome ci",
                1,
            ),
            ci.replace(
                "ref: ${{ steps.ci-source.outputs.sha }}",
                "repository: attacker/decoy\n          ref: ${{ steps.ci-source.outputs.sha }}",
                1,
            ),
        )
        for mutated in mutations:
            with self.subTest(), self.assertRaises(AssertionError):
                self.assert_ci_source_checkout_contract(mutated, subtests=False)

    def test_ci_source_checkout_rejects_raw_post_verification_git_replacements(self):
        ci = CI_WORKFLOW.read_text(encoding="utf-8")
        insertion = "      - uses: dtolnay/rust-toolchain@stable"
        for command in (
            "git read-tree attacker-ref",
            "git restore --source attacker-ref --worktree -- .",
            "git archive attacker-ref | tar -x -f -",
        ):
            mutated = ci.replace(
                insertion,
                f"      - run: {command}\n{insertion}",
                1,
            )
            with (
                self.subTest(command=command),
                self.assertRaises(AssertionError),
            ):
                self.assert_ci_source_checkout_contract(mutated, subtests=False)

    def test_ci_source_checkout_rejects_indirect_git_and_extra_step_surface(self):
        ci = CI_WORKFLOW.read_text(encoding="utf-8")
        insertion = "      - uses: dtolnay/rust-toolchain@stable"
        commands = (
            'GIT=git; "$GIT" restore --source attacker-ref --worktree -- .',
            "alias source_swap=git; source_swap checkout attacker-ref -- .",
            'source_swap() { "$@"; }; source_swap git read-tree attacker-ref',
            "GIT='g'\\\n          'it'; \"$GIT\" restore --source attacker-ref --worktree -- .",
            "printf 'executable decoy\\n'",
        )
        for command in commands:
            mutated = ci.replace(
                insertion,
                f"      - run: {command}\n{insertion}",
                1,
            )
            with (
                self.subTest(command=command),
                self.assertRaises(AssertionError),
            ):
                self.assert_ci_source_checkout_contract(mutated, subtests=False)

    def test_ci_source_integrity_rejects_mutable_or_commented_verifier_decoys(self):
        ci = CI_WORKFLOW.read_text(encoding="utf-8")
        trusted = (
            'git show "$EXPECTED_SOURCE_SHA:scripts/verify_ci_source_integrity.py" |\n'
            '            python -B - --repository . --expected "$EXPECTED_SOURCE_SHA"'
        )
        for replacement in (
            (
                "python -B scripts/verify_ci_source_integrity.py "
                '--repository . --expected "$EXPECTED_SOURCE_SHA"'
            ),
            "# " + trusted,
        ):
            mutated = ci.replace(trusted, replacement, 1)
            with (
                self.subTest(replacement=replacement),
                self.assertRaises(AssertionError),
            ):
                self.assert_ci_source_checkout_contract(mutated, subtests=False)

    def test_public_docs_list_every_native_release_target(self):
        english = README.read_text(encoding="utf-8")
        chinese = README_ZH.read_text(encoding="utf-8")
        for target in (
            "x86_64-pc-windows-msvc",
            "x86_64-unknown-linux-gnu",
            "aarch64-apple-darwin",
            "x86_64-apple-darwin",
        ):
            self.assertIn(target, english)
            self.assertIn(target, chinese)
        for runner in ("macos-15", "macos-26-intel"):
            self.assertIn(runner, english)
            self.assertIn(runner, chinese)
        self.assertIn("Xcode 26.3", english)
        self.assertIn("Xcode 26.6", english)
        self.assertIn("Xcode 26.3", chinese)
        self.assertIn("Xcode 26.6", chinese)
        self.assertNotIn("current signed `dcc-cua` binary", english)
        self.assertIn("not currently platform-signed", english)
        self.assertIn("当前原生可执行文件没有平台代码签名", chinese)
        self.assertIn("raw workflow artifact ZIP", english)
        self.assertIn("发布后回读", chinese)
        self.assertIn("real-user raw-input", english)
        self.assertIn("raw-input", chinese)

    def test_release_archive_includes_the_plugin_and_mcp_bridge(self):
        workflow = WORKFLOW.read_text(encoding="utf-8")

        self.assertIn("cp -R .claude-plugin target/release/.claude-plugin", workflow)
        self.assertIn("cp -R .codex-plugin target/release/.codex-plugin", workflow)
        self.assertIn("cp .mcp.json target/release/.mcp.json", workflow)
        self.assertIn("cp -R plugins target/release/plugins", workflow)
        self.assertIn(
            "assets skills plugins .claude-plugin .codex-plugin .mcp.json", workflow
        )

    def test_native_archives_are_smoked_only_after_uploaded_byte_readback(self):
        self.test_release_native_archives_are_verified_from_exact_uploaded_bytes()

    def assert_pr_ci_final_archive_contract(self, ci):
        self.assert_ci_source_checkout_contract(ci)
        self.assert_native_uploaded_readback_contract(
            ci,
            "  e2e:",
            None,
            "Package final native archive",
            "upload-pr-native",
            None,
        )

    def test_pr_ci_packages_and_smokes_every_final_native_archive(self):
        self.assert_pr_ci_final_archive_contract(
            CI_WORKFLOW.read_text(encoding="utf-8")
        )

    def test_pr_ci_final_archive_contract_rejects_a_commented_verifier(self):
        ci = CI_WORKFLOW.read_text(encoding="utf-8")
        mutated = ci.replace(
            "          python -B scripts/verify_uploaded_artifact.py \\",
            "          # python -B scripts/verify_uploaded_artifact.py \\",
            1,
        )
        with self.assertRaises(AssertionError):
            self.assert_pr_ci_final_archive_contract(mutated)

    def test_pr_ci_final_archive_contract_rejects_local_rehash_decoy(self):
        ci = CI_WORKFLOW.read_text(encoding="utf-8")
        mutated = ci.replace(
            "          python -B scripts/verify_uploaded_artifact.py \\",
            "          sha256sum dist/*",
            1,
        )
        with self.assertRaises(AssertionError):
            self.assert_pr_ci_final_archive_contract(mutated)

    def test_pr_ci_final_archive_contract_rejects_mutable_copy_decoy(self):
        ci = CI_WORKFLOW.read_text(encoding="utf-8")
        mutated = ci.replace(
            '            --bundle "$ARTIFACT_BUNDLE" \\',
            '            --bundle "dist/local-copy.zip" \\',
            1,
        )
        with self.assertRaises(AssertionError):
            self.assert_pr_ci_final_archive_contract(mutated)

    def test_pr_ci_final_archive_contract_rejects_unrelated_artifact_id(self):
        ci = CI_WORKFLOW.read_text(encoding="utf-8")
        mutated = ci.replace(
            "ARTIFACT_ID: ${{ steps.upload-pr-native.outputs.artifact-id }}",
            "ARTIFACT_ID: 123",
            1,
        )
        with self.assertRaises(AssertionError):
            self.assert_pr_ci_final_archive_contract(mutated)

    def test_pr_ci_final_archive_contract_rejects_merge_ref_head(self):
        ci = CI_WORKFLOW.read_text(encoding="utf-8")
        mutated = ci.replace(
            "ref: ${{ steps.ci-source.outputs.sha }}",
            "ref: ${{ github.sha }}",
            1,
        )
        with self.assertRaises(AssertionError):
            self.assert_ci_source_checkout_contract(mutated, subtests=False)

    def test_pr_ci_final_archive_contract_rejects_name_lookup(self):
        ci = CI_WORKFLOW.read_text(encoding="utf-8")
        mutated = ci.replace(
            '--artifact-id "$ARTIFACT_ID"',
            '--artifact-name-search "dcc-cua-pr-native"',
            1,
        )
        with self.assertRaises(AssertionError):
            self.assert_pr_ci_final_archive_contract(mutated)

    def test_pr_ci_final_archive_contract_rejects_post_verifier_pre_upload_mutation(
        self,
    ):
        ci = CI_WORKFLOW.read_text(encoding="utf-8")
        upload_marker = f"      - uses: {UPLOAD_ACTION}"
        upload_start = ci.index(upload_marker, ci.index("  e2e:"))
        upload_end = ci.index("\n      - ", upload_start + 1) + 1
        upload_block = ci[upload_start:upload_end]
        without_upload = ci[:upload_start] + ci[upload_end:]
        mutation = (
            "\n      - name: Mutate after verifier before upload\n"
            "        shell: bash\n"
            "        run: printf mutation >> dist/unchecked-archive\n"
        )
        mutated = without_upload + mutation + upload_block
        with self.assertRaises(AssertionError):
            self.assert_pr_ci_final_archive_contract(mutated)

    def assert_native_uploaded_readback_contract(
        self,
        workflow,
        job_start,
        job_end,
        package_name,
        upload_id,
        expected_head_sha,
    ):
        start = workflow.index(job_start)
        end = workflow.index(job_end, start) if job_end else len(workflow)
        job = workflow[start:end]
        executable = "\n".join(
            line for line in job.splitlines() if not line.lstrip().startswith("#")
        )

        package_marker = f"      - name: {package_name}"
        upload_marker = f"      - uses: {UPLOAD_ACTION}"
        download_marker = "      - name: Download exact native artifact by ID"
        verify_marker = "      - name: Verify downloaded immutable native artifact"
        for marker in (package_marker, upload_marker, download_marker, verify_marker):
            self.assertEqual(executable.count(marker), 1)
        package = executable.index(package_marker)
        upload = executable.index(upload_marker)
        download = executable.index(download_marker)
        verify = executable.index(verify_marker)
        self.assertLess(package, upload)
        self.assertLess(upload, download)
        self.assertLess(download, verify)
        self.assertNotIn("verify_final_archive.py", executable[package:upload])
        self.assertIn(
            "python scripts/write-install-manifest.py", executable[package:upload]
        )
        self.assertIn("--source-root target/release", executable[package:upload])

        upload_step = executable[upload:download]
        self.assertIn(f"id: {upload_id}", upload_step)
        self.assertIn("path: dist/*", upload_step)
        self.assertIn("if-no-files-found: error", upload_step)
        self.assertIn("overwrite: false", upload_step)

        artifact_id = f"${{{{ steps.{upload_id}.outputs.artifact-id }}}}"
        artifact_digest = f"${{{{ steps.{upload_id}.outputs.artifact-digest }}}}"
        download_step = executable[download:verify]
        self.assertIn(f"ARTIFACT_ID: {artifact_id}", download_step)
        self.assertIn(f"ARTIFACT_DIGEST: {artifact_digest}", download_step)
        self.assertIn('case "$ARTIFACT_ID" in', download_step)
        self.assertIn('mkdir "$artifact_download_root"', download_step)
        self.assertNotIn('mkdir -p "$artifact_download_root"', download_step)
        self.assertIn(
            'artifact_bundle="$artifact_download_root/artifact.zip"', download_step
        )
        self.assertIn("python -B scripts/download_uploaded_artifact.py \\", download_step)
        for argument in (
            '--repository "$GITHUB_REPOSITORY"',
            '--root "$artifact_download_root"',
            '--artifact-id "$ARTIFACT_ID"',
            '--artifact-digest "$ARTIFACT_DIGEST"',
            '--run-id "$GITHUB_RUN_ID"',
            '--repository-id "$EXPECTED_REPOSITORY_ID"',
            '--head-repository-id "$EXPECTED_HEAD_REPOSITORY_ID"',
        ):
            self.assertIn(argument, download_step)
        name_prefix = "dcc-cua-native" if expected_head_sha else "dcc-cua-pr-native"
        self.assertIn(f'--artifact-name "{name_prefix}-${{{{ matrix.platform }}}}"', download_step)
        head_var = "EXPECTED_HEAD_SHA" if expected_head_sha else "EXPECTED_SOURCE_SHA"
        self.assertIn(f'--head-sha "${head_var}"', download_step)
        expected_head = expected_head_sha or "${{ steps.ci-source.outputs.sha }}"
        self.assertIn(f"{head_var}: {expected_head}", download_step)
        self.assertNotIn("gh api", download_step)
        self.assertNotIn("actions/download-artifact", download_step)
        self.assertNotIn("?name=", download_step)

        verify_step = executable[verify:]
        self.assertIn(f"ARTIFACT_ID: {artifact_id}", verify_step)
        self.assertIn(f"ARTIFACT_DIGEST: {artifact_digest}", verify_step)
        if expected_head_sha:
            self.assertIn(f"EXPECTED_HEAD_SHA: {expected_head_sha}", verify_step)
            expected_head_repository = "${{ github.repository_id }}"
        else:
            self.assertIn(
                "EXPECTED_SOURCE_SHA: ${{ steps.ci-source.outputs.sha }}",
                verify_step,
            )
            expected_head_repository = (
                "${{ github.event.pull_request.head.repo.id || github.repository_id }}"
            )
        self.assertIn(
            "EXPECTED_REPOSITORY_ID: ${{ github.repository_id }}", verify_step
        )
        self.assertIn(
            f"EXPECTED_HEAD_REPOSITORY_ID: {expected_head_repository}", verify_step
        )
        self.assertIn("python -B scripts/verify_uploaded_artifact.py \\", verify_step)
        for argument in (
            '--metadata "$ARTIFACT_METADATA"',
            '--repository-metadata "$ARTIFACT_REPOSITORY_METADATA"',
            '--bundle "$ARTIFACT_BUNDLE"',
            '--artifact-id "$ARTIFACT_ID"',
            '--artifact-digest "$ARTIFACT_DIGEST"',
            '--run-id "$GITHUB_RUN_ID"',
            '--repository-id "$EXPECTED_REPOSITORY_ID"',
            '--head-repository-id "$EXPECTED_HEAD_REPOSITORY_ID"',
            '--head-sha "$EXPECTED_SOURCE_SHA"'
            if expected_head_sha is None
            else '--head-sha "$EXPECTED_HEAD_SHA"',
            "--source-root target/release",
            "--archive-name ",
            "--manifest-name ",
            '--target "$host"',
            '--version "$version"',
            "--extract-root ",
            "--install-root ",
        ):
            self.assertIn(argument, verify_step)

    def test_release_native_archives_are_verified_from_exact_uploaded_bytes(self):
        self.assert_native_uploaded_readback_contract(
            WORKFLOW.read_text(encoding="utf-8"),
            "  build:",
            "  consolidate-native:",
            "Package dcc-cua",
            "upload-native",
            "${{ github.sha }}",
        )

    def test_pr_ci_native_archives_are_verified_from_exact_uploaded_bytes(self):
        ci = CI_WORKFLOW.read_text(encoding="utf-8")
        self.assert_native_uploaded_readback_contract(
            ci,
            "  e2e:",
            None,
            "Package final native archive",
            "upload-pr-native",
            None,
        )

    def test_shared_artifact_readback_regressions_run_in_both_pipelines(self):
        for workflow in (CI_WORKFLOW, WORKFLOW):
            self.assertIn("scripts.test_download_uploaded_artifact", workflow.read_text(encoding="utf-8"))

    def test_marketplace_uses_a_bounded_installable_plugin_directory(self):
        marketplace = json.loads(MARKETPLACE.read_text(encoding="utf-8"))
        self.assertEqual(marketplace["name"], "dcc-cua")
        self.assertEqual(marketplace["interface"]["displayName"], "DCC-CUA")
        self.assertEqual(len(marketplace["plugins"]), 1)
        entry = marketplace["plugins"][0]
        self.assertEqual(entry["name"], "dcc-cua-computer-use")
        self.assertEqual(
            entry["source"],
            {
                "source": "local",
                "path": "./plugins/dcc-cua-computer-use",
            },
        )
        self.assertEqual(entry["policy"]["installation"], "AVAILABLE")
        self.assertEqual(entry["policy"]["authentication"], "ON_INSTALL")
        self.assertEqual(entry["category"], "Productivity")
        self.assertNotEqual(entry["source"], ".")

    def test_marketplace_plugin_is_slim_and_matches_the_root_bridge(self):
        manifest_path = MARKETPLACE_PLUGIN / ".codex-plugin" / "plugin.json"
        manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
        root_manifest = json.loads(ROOT_PLUGIN.read_text(encoding="utf-8"))
        self.assertEqual(MARKETPLACE_PLUGIN.name, manifest["name"])
        self.assertEqual(manifest["version"], root_manifest["version"])
        self.assertGreater(
            tuple(int(component) for component in manifest["version"].split(".")),
            (0, 9, 0),
        )
        self.assertEqual(manifest["mcpServers"], "./.mcp.json")
        skills = MARKETPLACE_PLUGIN / manifest["skills"]
        self.assertEqual(skills.resolve(), (MARKETPLACE_PLUGIN / "skills").resolve())
        self.assertTrue((skills / "dcc-backpack-modeling" / "SKILL.md").is_file())
        self.assertTrue((skills / "dcc-model-quality" / "SKILL.md").is_file())
        self.assertTrue((skills / "cua-cli" / "SKILL.md").is_file())
        self.assertEqual(
            json.loads((MARKETPLACE_PLUGIN / ".mcp.json").read_text(encoding="utf-8")),
            json.loads((ROOT / ".mcp.json").read_text(encoding="utf-8")),
        )
        self.assertEqual(
            {path.name for path in MARKETPLACE_PLUGIN.iterdir()},
            {".codex-plugin", ".mcp.json", "skills"},
        )

    def test_model_quality_standalone_and_marketplace_entries_are_identical(self):
        expected = {
            "SKILL.md",
            "references/host-tools.md",
            "scripts/check_obj.py",
        }
        standalone = _bundle_source_files(ROOT_MODEL_QUALITY)
        marketplace = _bundle_source_files(MARKETPLACE_MODEL_QUALITY)
        self.assertEqual(set(standalone), expected)
        self.assertEqual(standalone, marketplace)

    def test_bundle_source_comparison_ignores_python_bytecode(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "SKILL.md").write_text("source\n", encoding="utf-8")
            cache = root / "scripts" / "__pycache__"
            cache.mkdir(parents=True)
            (cache / "check_obj.cpython-313.pyc").write_bytes(b"bytecode")
            (root / "scripts" / "check_obj.pyo").write_bytes(b"optimized")

            self.assertEqual({"SKILL.md"}, set(_bundle_source_files(root)))

    def test_installed_marketplace_bundle_discovers_general_cua_router(self):
        marketplace = json.loads(MARKETPLACE.read_text(encoding="utf-8"))
        source = (ROOT / marketplace["plugins"][0]["source"]["path"]).resolve()
        source_manifest = json.loads(
            (source / ".codex-plugin" / "plugin.json").read_text(encoding="utf-8")
        )

        with tempfile.TemporaryDirectory() as directory:
            installed = (
                Path(directory)
                / "plugins"
                / "cache"
                / marketplace["name"]
                / source_manifest["name"]
                / source_manifest["version"]
            )
            shutil.copytree(source, installed)
            manifest = json.loads(
                (installed / ".codex-plugin" / "plugin.json").read_text(
                    encoding="utf-8"
                )
            )
            skills_root = (installed / manifest["skills"]).resolve()
            self.assertEqual(skills_root, (installed / "skills").resolve())
            self.assertFalse(any(path.is_symlink() for path in installed.rglob("*")))

            discovered = {
                path.parent.name
                for path in skills_root.glob("*/SKILL.md")
                if path.is_file()
            }
            self.assertIn("cua-cli", discovered)

            router = (skills_root / "cua-cli" / "SKILL.md").read_text(
                encoding="utf-8"
            )
            normalized = " ".join(router.split()).lower()
            metadata = re.match(r"\A---\s(.*?)\s---\s", router, re.DOTALL)
            self.assertIsNotNone(metadata)
            selection_text = " ".join(metadata.group(1).lower().split())

            links = re.findall(r"\[[^]]+\]\(([^)]+)\)", router)
            self.assertEqual(
                links,
                [
                    "https://github.com/dcc-mcp/dcc-cua#install-and-enable-the-official-cli",
                    "https://github.com/dcc-mcp/dcc-mcp-agent-plugins#install",
                    "scripts/checkpoint_plan.py",
                    "references/BROWSER_SETUP.md",
                ],
            )
            for target in links:
                relative = target.split("#", 1)[0]
                if not relative or "://" in relative:
                    continue
                with self.subTest(link=target):
                    self.assertTrue(
                        (skills_root / "cua-cli" / relative).resolve().is_file(),
                        target,
                    )

            self.assertEqual(
                (skills_root / "cua-cli/references/BROWSER_SETUP.md").read_bytes(),
                (ROOT / "skills/cua-cli/references/BROWSER_SETUP.md").read_bytes(),
            )
            checkpoint = (
                skills_root
                / "cua-cli"
                / "scripts"
                / "checkpoint_plan.py"
            ).read_text(encoding="utf-8")
            self.assertIn("class Binding", checkpoint)
            self.assertIn("def run_program", checkpoint)
            self.assertEqual(
                (skills_root / "cua-cli" / "scripts" / "checkpoint_plan.py").read_bytes(),
                (ROOT / "skills" / "cua-cli" / "scripts" / "checkpoint_plan.py").read_bytes(),
            )
            self.assertEqual(
                (
                    skills_root
                    / "dcc-backpack-modeling"
                    / "scripts"
                    / "checkpoint_plan.py"
                ).read_bytes(),
                (ROOT / "skills" / "cua-cli" / "scripts" / "checkpoint_plan.py").read_bytes(),
            )

            standalone = Path(directory) / "standalone" / "cua-cli"
            shutil.copytree(skills_root / "cua-cli", standalone)
            self.assertTrue((standalone / "scripts" / "checkpoint_plan.py").is_file())
            self.assertIn(
                "`dcc-backpack-modeling` skill's `references/native-ui.md`", router
            )
            blender = _RestrictedWorkflowYamlParser(
                BLENDER_WORKFLOW.read_text(encoding="utf-8")
            ).parse()
            self.assertFalse(blender["on"]["pull_request"])
            self.assertEqual(
                plan_checks(["plugins/dcc-cua-computer-use/skills/cua-cli/SKILL.md"],
                            "pull_request")["tier"], "full",
            )

        for trigger in (
            "default general dcc-cua",
            "browser, form",
            "independent background",
            "complex or dependent workflows",
            "existing live process",
            "same document",
            "arbitrary dcc-cua tasks",
            "continuing an existing application window",
        ):
            with self.subTest(trigger=trigger):
                self.assertIn(trigger, selection_text)
        self.assertNotIn("backpack", selection_text)

        for requirement in (
            "start_task",
            "get_window_state",
            "dcc-cua mcp-server",
            "dcc-cua task-jsonl",
            "dcc-cua manifest",
            "result.iserror",
            "at most 64 named actions",
            "at most 64 batches",
            "local task journal",
            "session registry count of zero",
            "cannot cross a disconnect",
            "serialize every ui step that targets the same live document",
            "parallelize only isolated domains",
            "preserve evidence for resume",
            "same-document production continuation",
            "native ui is the required path",
            "explicit fresh-fixture demo",
        ):
            with self.subTest(requirement=requirement):
                self.assertIn(requirement, normalized)

    def test_browser_store_preflight_is_short_lived_and_non_mutating(self):
        workflow = PREFLIGHT_WORKFLOW.read_text(encoding="utf-8")

        self.assertIn("workflow_dispatch:", workflow)
        self.assertNotIn("push:", workflow)
        self.assertIn("environment: browser-stores", workflow)
        self.assertIn("id-token: write", workflow)
        self.assertIn("token_format: access_token", workflow)
        self.assertIn("access_token_lifetime: 300s", workflow)
        self.assertIn("create_credentials_file: false", workflow)
        self.assertNotIn("publish_browser_extension.py", workflow)
        self.assertNotIn(":upload", workflow)
        self.assertNotIn(":publish", workflow)

    def test_browser_store_jobs_require_the_protected_user_authorization_environment(
        self,
    ):
        workflow = WORKFLOW.read_text(encoding="utf-8")

        for job in (
            "publish-chrome-web-store:",
            "publish-edge-addons:",
            "publish-firefox-addons:",
        ):
            start = workflow.index(job)
            section = workflow[start : start + 2200]
            self.assertIn("environment: browser-stores", section)
            self.assertIn("DCC_CUA_BROWSER_STORE_PUBLISH_READY == 'true'", section)
        self.assertIn("id-token: write", workflow)
        self.assertIn(
            "google-github-actions/auth@7c6bc770dae815cd3e89ee6cdf493a5fab2cc093",
            workflow,
        )
        self.assertIn(
            "FIREFOX_JWT_ISSUER: ${{ secrets.FIREFOX_AMO_API_KEY }}", workflow
        )
        self.assertIn(
            "FIREFOX_JWT_SECRET: ${{ secrets.FIREFOX_AMO_API_SECRET }}", workflow
        )
        self.assertIn("FIREFOX_SOURCES_ZIP:", workflow)
        self.assertNotIn("--api-key ${{ secrets.", workflow)
        self.assertNotIn("--api-secret ${{ secrets.", workflow)

    def test_release_pr_refresh_handles_both_independent_components(self):
        workflow = WORKFLOW.read_text(encoding="utf-8")
        script = REFRESH_SCRIPT.read_text(encoding="utf-8")

        self.assertIn("scripts/refresh-release-please-prs.ps1", workflow)
        self.assertIn("release-please--branches--main--components--dcc-cua'", script)
        self.assertIn(
            "release-please--branches--main--components--dcc-cua-browser-extension'",
            script,
        )
        self.assertIn(
            "$expectedBaseCommit = (git rev-parse --verify 'HEAD^{commit}')", script
        )
        self.assertIn(
            'git fetch --no-tags --depth=1 origin "+refs/heads/${baseBranch}:${baseRef}"',
            script,
        )
        self.assertIn("$baseCommit -ne $expectedBaseCommit", script)
        self.assertIn("git checkout -B $branch $baseCommit", script)
        self.assertIn("ManifestKey = '.'", script)
        self.assertIn("ManifestKey = 'browser-extension/chrome'", script)
        self.assertIn("$baseProperty.Value = $componentVersion", script)
        self.assertIn("--force-with-lease", script)
        # Refresh must only compare ancestry; it must never merge, rebase or
        # reset a release branch. Differently named read-only git commands such
        # as `git merge-base --is-ancestor` remain allowed.
        self.assertIn("git merge-base --is-ancestor", script)
        for forbidden in (
            "git merge ",
            "git rebase ",
            "git reset ",
        ):
            self.assertNotIn(forbidden, script)

    def test_refresh_guard_rejects_a_real_mutating_merge_command(self) -> None:
        script = REFRESH_SCRIPT.read_text(encoding="utf-8")
        guarded = script.replace(
            "git checkout -B $branch $baseCommit",
            "git merge $baseCommit\ngit checkout -B $branch $baseCommit",
        )
        self.assertNotEqual(script, guarded)
        self.assertIn("git merge ", guarded)
        self.assertIn("git rebase ", f"{guarded}\ngit rebase $baseCommit")

    def test_recovery_keeps_workflow_identity_separate_from_tagged_sources(self):
        workflow = WORKFLOW.read_text(encoding="utf-8")
        self.assertIn("recover_component:", workflow)
        self.assertIn("run: python -B scripts/resolve_release_recovery.py", workflow)
        self.assertIn("fetch-depth: 0", workflow)
        self.assertIn(
            "steps.existing_release.outputs.extension_tag_name || steps.recovery.outputs.extension_tag_name",
            workflow,
        )
        for line in workflow.splitlines():
            if "EXPECTED_HEAD_SHA:" in line:
                self.assertEqual(line.strip(), "EXPECTED_HEAD_SHA: ${{ github.sha }}")
        self.assertIn("WORKFLOW_HEAD_SHA: ${{ github.sha }}", workflow)
        self.assertIn("ref: ${{ needs.release-please.outputs.source_sha }}", workflow)
        self.assertIn(
            "ref: ${{ needs.release-please.outputs.extension_source_sha }}", workflow
        )
        self.assertEqual(workflow.count('--workflow-head-sha "$GITHUB_SHA"'), 4)
        self.assertEqual(workflow.count("path: .release-tools"), 3)

    def test_release_requires_exact_source_ci_before_build_or_attachment(self):
        workflow = WORKFLOW.read_text(encoding="utf-8")
        parsed = _RestrictedWorkflowYamlParser(workflow).parse()
        jobs = parsed["jobs"]
        gate = jobs["verify-source-ci"]

        self.assertEqual(gate["needs"], "release-please")
        self.assertIn("release_created == 'true'", gate["if"])
        self.assertIn("extension_release_created == 'true'", gate["if"])
        self.assertEqual(gate["permissions"]["actions"], "read")
        verify_step = next(
            step
            for step in gate["steps"]
            if step.get("name")
            == "Require successful CI and three-platform Blender workflows"
        )
        script = verify_step["run"]["text"]
        self.assertIn("scripts/verify_release_ci.py", script)
        self.assertIn('--source-sha "$1"', script)
        self.assertIn('verify_source "$NATIVE_SOURCE"', script)
        self.assertIn('verify_source "$EXTENSION_SOURCE"', script)
        self.assertIn(
            'if [ "$NATIVE_CREATED" != true ] || [ "$EXTENSION_SOURCE" != "$NATIVE_SOURCE" ]',
            script,
        )
        self.assertIn("--timeout-seconds 14400", script)

        for job in ("build", "package-browser-extension"):
            self.assertIn("verify-source-ci", jobs[job]["needs"])
        self.assertIn("scripts.test_verify_release_ci", workflow)

    def test_every_main_release_source_gets_a_non_path_filtered_blender_run(self):
        workflow = BLENDER_WORKFLOW.read_text(encoding="utf-8")
        parsed = _RestrictedWorkflowYamlParser(workflow).parse()

        self.assertEqual(parsed["on"]["push"], {"branches": ["main"]})

    def test_required_release_checks_preserve_every_main_source(self):
        # Success is required for each immutable release source. A shared main
        # group would let the next component merge cancel that source's checks.
        # PR runs still share their number so superseded heads can be cancelled.
        identity = "${{ github.event.pull_request.number || github.sha }}"
        for path, prefix in (
            (CI_WORKFLOW, "ci-${{ github.workflow }}-"),
            (ROOT / ".github/workflows/vx-just-toolchain.yml",
             "vx-just-${{ github.workflow }}-"),
            (BLENDER_WORKFLOW, "blender-workflows-"),
        ):
            with self.subTest(workflow=path.name):
                parsed = _RestrictedWorkflowYamlParser(
                    path.read_text(encoding="utf-8")
                ).parse()
                expected_group = prefix + identity
                if path == CI_WORKFLOW:
                    expected_group += (
                        "${{ (github.event_name == 'pull_request'"
                        " && github.event.action == 'labeled'"
                        " && github.event.label.name != 'ci:macos')"
                        " && format('-noop-{0}', github.run_id) || '' }}"
                    )
                self.assertEqual(parsed["concurrency"]["group"], expected_group)
                self.assertEqual(parsed["concurrency"]["cancel-in-progress"], "true")
                push = parsed["on"]["push"]
                self.assertEqual(set(push), {"branches"})
                # The restricted parser preserves inline arrays as strings.
                self.assertIn(push["branches"], (["main"], "[main]"))

    def test_native_publication_recovery_requires_the_source_ci_gate(self):
        workflow = RESUME_WORKFLOW.read_text(encoding="utf-8")
        verify = workflow.index("Verify source CI before publication recovery")
        publish = workflow.index("Resume original native artifact publication")

        self.assertLess(verify, publish)
        section = workflow[verify:publish]
        self.assertIn('SOURCE_SHA: ${{ inputs.source_sha }}', section)
        self.assertIn("scripts/verify_release_ci.py", section)
        self.assertIn("--timeout-seconds 14400", section)
        self.assertIn("timeout-minutes: 250", workflow)
        self.assertIn("scripts.test_verify_release_ci", workflow)
        self.assertIn(
            "scripts.test_verify_release_ci", CI_WORKFLOW.read_text(encoding="utf-8")
        )

    def test_only_verified_public_assets_can_become_stable_latest(self):
        workflow = WORKFLOW.read_text(encoding="utf-8")
        config = json.loads((ROOT / "release-please-config.json").read_text(encoding="utf-8"))
        self.assertIs(config["draft"], True)
        self.assertIn("releases must start as drafts with immutable tags", workflow)
        self.assertIs(config["force-tag-creation"], True)
        for package in config["packages"].values():
            self.assertNotIn("draft", package)
            self.assertNotIn("force-tag-creation", package)
        self.assertIn("group: release-${{ github.repository }}", workflow)
        self.assertNotIn("gh release edit", workflow)
        self.assertNotIn("gh release upload", workflow)
        self.assertNotIn("--clobber", workflow)
        for component, job, endjob in (
            ("native", "attach-assets", "package-browser-extension"),
            ("extension", "attach-browser-extension-assets", "publish-chrome-web-store"),
        ):
            section = workflow[workflow.index(f"  {job}:"):workflow.index(f"  {endjob}:")]
            self.assertIn("--component " + component, section)
            self.assertIn("--workflow-head-sha \"$GITHUB_SHA\"", section)
            self.assertIn("ref: ${{ github.sha }}", section)
            self.assertIn("path: .release-tools", section)
            self.assertIn(".release-tools/scripts/publish_verified_release.py", section)
            self.assertIn("--evidence", section)
            self.assertIn("if: always()", section)
            self.assertIn("if-no-files-found: ignore", section)
            self.assertLess(section.index("verify-extract"), section.index("publish_verified_release.py"))
        self.assertIn("scripts.test_publish_verified_release", workflow)
        self.assertIn("scripts.test_publish_verified_release", CI_WORKFLOW.read_text(encoding="utf-8"))

    def test_release_reuses_identity_when_tag_and_release_match_current_sha(self):
        workflow = WORKFLOW.read_text(encoding="utf-8")

        preflight = workflow.index("id: release_preflight")
        existing = workflow.index("id: existing_release", preflight)
        release_action = workflow.index(RELEASE_PLEASE_ACTION, existing)
        release_outputs = workflow.index(
            "outputs:", workflow.index("  release-please:")
        )

        self.assertIn(
            'remote_tag_sha="$(git ls-remote --exit-code --tags origin "refs/tags/$tag"',
            workflow[preflight:existing],
        )
        self.assertIn(
            'if [ "$remote_tag_sha" != "$GITHUB_SHA" ]; then',
            workflow[preflight:existing],
        )
        self.assertIn(
            'existing_release="$(python -B scripts/release_identity_preflight.py',
            workflow[preflight:existing],
        )
        self.assertIn('echo "already_released=true" >> "$GITHUB_OUTPUT"', workflow)
        self.assertIn(
            "if: steps.release_preflight.outputs.already_released == 'true'",
            workflow[existing:release_action],
        )
        self.assertIn(
            "if: steps.release_preflight.outputs.already_released != 'true'",
            workflow[release_action:],
        )
        self.assertIn(
            "steps.existing_release.outputs.release_created == 'true'",
            workflow[release_outputs:],
        )
        self.assertIn("steps.existing_release.outputs.sha", workflow[release_outputs:])
        self.assertLess(preflight, existing)
        self.assertLess(existing, release_action)

    def test_release_pr_is_rebuilt_from_main_without_manifest_merge_conflicts(self):
        script = REFRESH_SCRIPT.read_text(encoding="utf-8")

        self.assertNotIn("git merge --no-edit origin/main", script)
        base_fetch = script.index(
            'git fetch --no-tags --depth=1 origin "+refs/heads/${baseBranch}:${baseRef}"'
        )
        base_validation = script.index("$baseCommit -ne $expectedBaseCommit")
        reset = script.index("git checkout -B $branch $baseCommit")
        merge_manifest = script.index("$baseProperty.Value = $componentVersion")
        restore = script.index("& git @restoreArguments")
        synchronize = script.index(
            "& pwsh -NoProfile -File scripts/sync-cargo-workspace-version.ps1 -Version $version"
        )
        guarded_push = script.index('git push "--force-with-lease=$lease"')

        self.assertLess(base_fetch, base_validation)
        self.assertLess(base_validation, reset)
        self.assertLess(reset, restore)
        self.assertLess(reset, merge_manifest)
        self.assertLess(merge_manifest, restore)
        self.assertLess(restore, synchronize)
        self.assertLess(synchronize, guarded_push)

    def test_release_sync_stages_only_release_anchors_and_generated_workspace_files(
        self,
    ):
        script = REFRESH_SCRIPT.read_text(encoding="utf-8")

        self.assertIn("$stageFiles += @('Cargo.toml', 'Cargo.lock')", script)
        self.assertIn("& git add -- @stageFiles", script)
        self.assertNotIn("crates/*/Cargo.toml", script)

    def test_workspace_sync_refreshes_the_lockfile_before_locked_validation(self):
        script = SYNC_SCRIPT.read_text(encoding="utf-8")

        refresh = script.index("cargo metadata --format-version 1 | ConvertFrom-Json")
        locked_validation = script.index(
            "cargo metadata --locked --format-version 1 --no-deps"
        )
        self.assertNotIn("cargo metadata --format-version 1 --no-deps", script)
        self.assertLess(refresh, locked_validation)

class DraftSourceBindingTests(unittest.TestCase):
    def environment(self):
        return dict(GITHUB_REPOSITORY="dcc-mcp/dcc-cua", NATIVE_CREATED="true",
                    NATIVE_TAG="v1.11.1", NATIVE_SOURCE="a" * 40,
                    EXTENSION_CREATED="false")

    def metadata(self, repository, tag):
        return dict(tagName=tag, targetCommitish="a" * 40,
                    isDraft=True, isPrerelease=False)

    def test_draft_binding_is_resolved_once_by_privileged_job(self):
        from scripts.read_release_source_bindings import resolve
        calls = []
        def gateway(repository, tag):
            calls.append((repository, tag))
            return self.metadata(repository, tag)
        self.assertEqual(resolve(self.environment(), gateway),
                         {"native_release_target": "a" * 40})
        self.assertEqual(calls, [("dcc-mcp/dcc-cua", "v1.11.1")])

    def test_no_active_release_performs_no_lookup(self):
        from scripts.read_release_source_bindings import resolve
        environment = self.environment()
        environment["NATIVE_CREATED"] = "false"
        self.assertEqual(resolve(environment, lambda *_: self.fail("unexpected lookup")), {})

    def test_both_component_bindings_preserve_independent_sources(self):
        from scripts.read_release_source_bindings import resolve
        environment = self.environment()
        environment.update(EXTENSION_CREATED="true", EXTENSION_TAG="dcc-cua-browser-extension-v0.3.0",
                           EXTENSION_SOURCE="b" * 40)
        def gateway(repository, tag):
            data = self.metadata(repository, tag)
            if tag.startswith("dcc-cua-browser-extension"):
                data["targetCommitish"] = "b" * 40
            return data
        self.assertEqual(resolve(environment, gateway),
                         {"native_release_target": "a" * 40, "extension_release_target": "b" * 40})

    def test_wrong_identity_and_visibility_fail_closed(self):
        from scripts.read_release_source_bindings import resolve
        for key, value in (("tagName", "v9.9.9"), ("targetCommitish", "b" * 40),
                           ("targetCommitish", "main"), ("isDraft", 1), ("isPrerelease", True)):
            with self.subTest(key=key, value=value):
                metadata = self.metadata(None, "v1.11.1")
                metadata[key] = value
                with self.assertRaises(ValueError):
                    resolve(self.environment(), lambda *_: metadata)

    def test_metadata_transport_failure_is_not_retried_or_replaced(self):
        from scripts.read_release_source_bindings import resolve
        calls = []
        def denied(*args):
            calls.append(args)
            raise PermissionError("release not found")
        with self.assertRaises(PermissionError):
            resolve(self.environment(), denied)
        self.assertEqual(len(calls), 1)

    def test_read_only_builders_receive_scalars_without_draft_api_calls(self):
        parsed = _RestrictedWorkflowYamlParser(WORKFLOW.read_text(encoding="utf-8")).parse()
        jobs = parsed["jobs"]
        self.assertEqual(jobs["release-please"]["permissions"]["contents"], "write")
        for job, label, target in (("build", "Verify native release source binding", "native"),
                                   ("package-browser-extension", "Verify browser extension release source binding", "extension")):
            self.assertEqual(jobs[job]["permissions"]["contents"], "read")
            step = next(s for s in jobs[job]["steps"] if s.get("name") == label)
            self.assertNotIn("GH_TOKEN", step["env"])
            self.assertEqual(step["env"]["RELEASE_TARGET"],
                             "${{ needs.release-please.outputs." + target + "_release_target }}")
            script = step["run"]["text"]
            self.assertNotIn("gh release view", script)
            for proof in ('git rev-parse HEAD', '${TAG_NAME}^{commit}', '--release-target "$release_target"', '--expected-sha "$EXPECTED_SHA"'):
                self.assertIn(proof, script)

if __name__ == "__main__":
    unittest.main()
