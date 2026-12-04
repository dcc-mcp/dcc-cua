from datetime import datetime, timedelta, timezone
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

from scripts.ci_job_budget import remaining_minutes


class CiJobBudgetTests(unittest.TestCase):
    def test_setup_and_previous_steps_consume_both_diagnostic_budgets(self):
        start = datetime(2026, 11, 13, tzinfo=timezone.utc)
        for cap in (25, 35):
            with self.subTest(cap=cap):
                self.assertEqual(
                    remaining_minutes(
                        start.isoformat(), start + timedelta(minutes=30),
                        job_minutes=45, reserve_minutes=3, maximum_minutes=cap,
                    ),
                    12,
                )

    def test_rounds_down_and_never_consumes_the_upload_reserve(self):
        start = datetime(2026, 11, 13, tzinfo=timezone.utc)
        self.assertEqual(
            remaining_minutes(
                start.isoformat(), start + timedelta(minutes=40, seconds=59),
                job_minutes=45, reserve_minutes=3, maximum_minutes=25,
            ),
            1,
        )
        self.assertEqual(
            remaining_minutes(
                start.isoformat(), start, job_minutes=45,
                reserve_minutes=3, maximum_minutes=35,
            ),
            35,
        )
        for elapsed in (timedelta(minutes=42), timedelta(minutes=55), timedelta(seconds=-1)):
            with self.subTest(elapsed=elapsed), self.assertRaises(ValueError):
                remaining_minutes(
                    start.isoformat(), start + elapsed, job_minutes=45,
                    reserve_minutes=3, maximum_minutes=25,
                )

    def test_missing_timezone_or_invalid_metadata_cannot_create_a_fresh_budget(self):
        now = datetime(2026, 11, 13, tzinfo=timezone.utc)
        for started in ("", "not-a-time", "2026-11-13T00:00:00"):
            with self.subTest(started=started), self.assertRaises(ValueError):
                remaining_minutes(
                    started, now, job_minutes=45, reserve_minutes=3, maximum_minutes=25,
                )

    def test_job_lookup_retries_only_reads_and_preserves_original_start(self):
        cases = (("immediate", 0, "1"), ("eventual", 0, "3"),
                 ("unavailable", 1, "5"), ("null", 1, "5"))
        for mode, expected_code, expected_count in cases:
            with self.subTest(mode=mode), tempfile.TemporaryDirectory() as directory:
                git_bin = Path(os.environ.get("ProgramFiles", "C:/Program Files"), "Git/bin")
                bash = shutil.which("bash", path=str(git_bin)) if os.name == "nt" else shutil.which("bash")
                if bash is None:
                    self.skipTest("bash is required to exercise the job lookup")
                env = os.environ.copy()
                env.update({
                    "GITHUB_REPOSITORY": "owner/repo", "GITHUB_RUN_ID": "42",
                    "GITHUB_RUN_ATTEMPT": "2", "RUNNER_NAME": "test-runner",
                    "TEST_COUNTER": str(Path(directory, "count")), "TEST_MODE": mode,
                })
                fake = r'''gh() {
  count=0; [[ ! -f "$TEST_COUNTER" ]] || read -r count < "$TEST_COUNTER"
  count=$((count + 1)); printf '%s\n' "$count" > "$TEST_COUNTER"
  if [[ "$TEST_MODE" == immediate || ( "$TEST_MODE" == eventual && "$count" -eq 3 ) ]]; then
    printf '2026-11-13T00:00:00Z\n'; return 0
  fi
  if [[ "$TEST_MODE" == null ]]; then printf 'null\n'; return 0; fi
  return 1
}
sleep() { :; }
export -f gh sleep
bash scripts/resolve_ci_job_start.sh
'''
                result = subprocess.run(
                    [bash, "--noprofile", "--norc", "-c", fake],
                    cwd=Path(__file__).resolve().parent.parent, env=env,
                    capture_output=True, text=True, timeout=15,
                )
                self.assertEqual(result.returncode, expected_code, result.stderr)
                self.assertEqual(Path(directory, "count").read_text().strip(), expected_count)
                expected_start = "2026-11-13T00:00:00Z" if mode in ("immediate", "eventual") else ""
                self.assertEqual(result.stdout.strip(), expected_start)


if __name__ == "__main__":
    unittest.main()
