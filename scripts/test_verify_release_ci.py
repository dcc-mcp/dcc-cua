import unittest

from scripts import retry_macos_ci as retry
from scripts.verify_release_ci import (
    REQUIRED_WORKFLOWS,
    REQUIRED_JOBS,
    verify_coverage,
    evaluate_workflow_runs,
    fetch_workflow_runs,
    wait_for_success,
)


SOURCE = "a" * 40


def run(path, *, status="completed", conclusion="success", event="push", attempt=1, run_id=1):
    return {
        "id": run_id,
        "path": path,
        "head_sha": SOURCE,
        "head_branch": "main",
        "event": event,
        "status": status,
        "conclusion": conclusion,
        "run_attempt": attempt,
        "created_at": f"2026-12-01T00:{run_id:02d}:00Z",
        "updated_at": f"2026-12-01T00:{run_id:02d}:00Z",
        "html_url": f"https://example.invalid/runs/{run_id}",
    }


def job_response(url, _token):
    run_id = int(url.split("/runs/")[1].split("/")[0])
    label = REQUIRED_WORKFLOWS[run_id - 1][1]
    jobs = [
        dict(name=name[:-1] + ", 45)" if name.startswith("e2e (") else name,
             head_sha=SOURCE, run_id=run_id, run_attempt=1, status="completed",
             labels=[runner], conclusion="success")
        for name, runner in REQUIRED_JOBS[label].items()
    ]
    return {"total_count": len(jobs), "jobs": jobs}


class EvaluateWorkflowRunsTests(unittest.TestCase):
    def successful_runs(self):
        return [run(path, run_id=index + 1) for index, (path, _) in enumerate(REQUIRED_WORKFLOWS)]

    def test_ready_requires_every_required_workflow_for_the_exact_source(self):
        result = evaluate_workflow_runs(SOURCE, self.successful_runs())
        self.assertEqual(result["state"], "ready")
        self.assertTrue(all(item["state"] == "ready" for item in result["workflows"]))

    def test_wrong_source_and_unsupported_events_do_not_satisfy_the_gate(self):
        runs = self.successful_runs()
        runs[0]["head_sha"] = "b" * 40
        runs[1]["event"] = "schedule"
        result = evaluate_workflow_runs(SOURCE, runs)
        self.assertEqual(result["state"], "pending")
        states = {item["path"]: item["state"] for item in result["workflows"]}
        self.assertEqual(states[REQUIRED_WORKFLOWS[0][0]], "pending")
        self.assertEqual(states[REQUIRED_WORKFLOWS[1][0]], "pending")

    def test_pr_ci_cannot_attest_full_release_ci(self):
        runs = self.successful_runs()
        runs[0]["event"] = "pull_request"
        self.assertEqual(evaluate_workflow_runs(SOURCE, runs)["state"], "pending")
        runs.append(run(REQUIRED_WORKFLOWS[0][0], event="workflow_dispatch", run_id=10))
        self.assertEqual(evaluate_workflow_runs(SOURCE, runs)["state"], "ready")

    def test_pr_or_non_main_push_cannot_supply_release_evidence(self):
        for index in range(len(REQUIRED_WORKFLOWS)):
            for change in (dict(event="pull_request"), dict(head_branch="other")):
                runs = self.successful_runs()
                runs[index].update(change)
                self.assertEqual(evaluate_workflow_runs(SOURCE, runs)["state"], "pending")

    def test_successful_but_reduced_or_unbound_jobs_cannot_release(self):
        result = evaluate_workflow_runs(SOURCE, self.successful_runs())
        for index in range(1, 4):
            for change in (dict(conclusion="skipped"), dict(labels=["other"]),
                           dict(head_sha="b"*40), dict(run_id=999), dict(run_attempt=2)):
                def response(url, token):
                    payload = job_response(url, token)
                    if f"/runs/{index}/" in url:
                        payload["jobs"][-1].update(change)
                    return payload
                with self.subTest(index=index, change=change), self.assertRaises(ValueError):
                    verify_coverage("owner/repo", result, "token", "https://api.github.com", response)

    def test_missing_arm_or_intel_job_blocks_even_with_green_summary(self):
        result = evaluate_workflow_runs(SOURCE, self.successful_runs())
        for runner in ("macos-15", "macos-26-intel"):
            def response(url, token):
                jobs = [job for job in job_response(url, token)["jobs"] if runner not in job["labels"]]
                return dict(jobs=jobs, total_count=len(jobs))
            with self.assertRaisesRegex(ValueError, "required job"):
                verify_coverage("owner/repo", result, "token", "https://api.github.com", response)

    def test_queued_and_cancelled_runs_are_not_success(self):
        runs = self.successful_runs()
        runs[0].update(status="queued", conclusion=None)
        runs[1].update(status="completed", conclusion="cancelled")
        result = evaluate_workflow_runs(SOURCE, runs)
        self.assertEqual(result["state"], "failed")
        states = {item["path"]: item["state"] for item in result["workflows"]}
        self.assertEqual(states[REQUIRED_WORKFLOWS[0][0]], "pending")
        self.assertEqual(states[REQUIRED_WORKFLOWS[1][0]], "failed")

    def test_latest_attempt_is_authoritative(self):
        path = REQUIRED_WORKFLOWS[0][0]
        runs = self.successful_runs()
        runs.append(
            run(path, status="queued", conclusion=None, attempt=2, run_id=10)
        )
        self.assertEqual(evaluate_workflow_runs(SOURCE, runs)["state"], "pending")

        runs[-1].update(status="completed", conclusion="success")
        self.assertEqual(evaluate_workflow_runs(SOURCE, runs)["state"], "ready")

        runs.append(
            run(path, status="completed", conclusion="failure", attempt=3, run_id=11)
        )
        self.assertEqual(evaluate_workflow_runs(SOURCE, runs)["state"], "failed")


class RetryMacosTests(unittest.TestCase):
    def setUp(self):
        self.run_info = dict(run(REQUIRED_WORKFLOWS[0][0], conclusion="failure"),
                             head_repository={"full_name": retry.REPOSITORY})
        self.job = dict(id=123, run_id=1, head_sha=SOURCE, run_attempt=1, status="completed",
                        name="verify (macos-15, macos-aarch64, arm64)", labels=["macos-15"],
                        runner_id=0, steps=[], conclusion="cancelled")
        self.jobs = [self.job, dict(self.job, name="CI result", conclusion="failure",
                                   steps=[dict(name="Require every planned check", conclusion="failure")])]
        self.message = retry.ALLOCATION_FAILURE

    def request(self, url, _token=None):
        if "/annotations?" in url:
            self.assertIn("/check-runs/123/", url)
            return [dict(annotation_level="failure", message=self.message)]
        if "/jobs?" in url:
            return dict(total_count=len(self.jobs), jobs=self.jobs)
        self.assertTrue(url.endswith("/actions/runs/1"))
        return self.run_info

    def test_only_a_proven_unassigned_job_is_eligible(self):
        self.assertEqual(retry.retry_candidate(1, SOURCE, self.request), 123)
        self.message = "The operation was canceled."
        with self.assertRaises(ValueError):
            retry.retry_candidate(1, SOURCE, self.request)

    def test_real_failure_alongside_cancellation_blocks_retry(self):
        self.jobs.append(dict(self.job, name="e2e (macos-26-intel, macos-x86_64, x86_64, 60)",
                              conclusion="failure", runner_id=1234))
        with self.assertRaises(ValueError):
            retry.retry_candidate(1, SOURCE, self.request)

    def test_no_repeat_foreign_source_unrelated_workflow_or_started_job(self):
        for change in (dict(run_attempt=2), dict(head_sha="b"*40), dict(event="pull_request"),
                       dict(path=".github/workflows/release-please.yml"), dict(status="queued")):
            original = self.run_info
            self.run_info = dict(original, **change)
            with self.subTest(change=change), self.assertRaises(ValueError):
                retry.retry_candidate(1, SOURCE, self.request)
            self.run_info = original
        self.job["runner_id"] = 42
        with self.assertRaises(ValueError):
            retry.retry_candidate(1, SOURCE, self.request)


class GitHubApiTests(unittest.TestCase):
    def test_paginated_runs_are_bound_to_the_exact_source(self):
        calls = []

        def request(url, token):
            calls.append((url, token))
            page = len(calls)
            count = 100 if page == 1 else 1
            return {
                "workflow_runs": [
                    {"id": index, "head_sha": SOURCE} for index in range(count)
                ]
            }

        runs = fetch_workflow_runs(
            "dcc-mcp/dcc-cua", SOURCE, "token", request_json=request
        )
        self.assertEqual(len(runs), 101)
        self.assertEqual(len(calls), 2)
        self.assertIn(f"head_sha={SOURCE}", calls[0][0])
        self.assertEqual(calls[0][1], "token")

    def test_wrong_commit_in_api_response_fails_closed(self):
        def request(_url, _token):
            return {"workflow_runs": [{"id": 1, "head_sha": "b" * 40}]}

        with self.assertRaisesRegex(ValueError, "wrong commit"):
            fetch_workflow_runs(
                "dcc-mcp/dcc-cua", SOURCE, "token", request_json=request
            )

    def test_wait_polls_until_success(self):
        queued = [
            run(path, status="queued", conclusion=None, run_id=index + 1)
            for index, (path, _) in enumerate(REQUIRED_WORKFLOWS)
        ]
        ready = [run(path, run_id=index + 1) for index, (path, _) in enumerate(REQUIRED_WORKFLOWS)]
        payloads = iter((queued, ready))
        times = iter((0.0, 0.0, 1.0))

        result = wait_for_success(
            repository="dcc-mcp/dcc-cua",
            source_sha=SOURCE,
            token="token",
            timeout_seconds=10,
            poll_seconds=1,
            fetch_runs=lambda **_kwargs: next(payloads),
            request_json=job_response,
            sleep=self.assert_sleep,
            monotonic=lambda: next(times),
        )
        self.assertEqual(result["state"], "ready")

    def test_wait_fails_closed_on_a_failed_workflow(self):
        failed = [
            run(path, conclusion="failure", run_id=index + 1)
            for index, (path, _) in enumerate(REQUIRED_WORKFLOWS)
        ]
        result = wait_for_success(
            repository="dcc-mcp/dcc-cua",
            source_sha=SOURCE,
            token="token",
            timeout_seconds=10,
            poll_seconds=1,
            fetch_runs=lambda **_kwargs: failed,
            sleep=lambda _seconds: None,
            monotonic=lambda: 0.0,
        )
        self.assertEqual(result["state"], "failed")

    def assert_sleep(self, seconds):
        self.assertEqual(seconds, 1.0)


if __name__ == "__main__":
    unittest.main()
