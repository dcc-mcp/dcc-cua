import unittest

from scripts.verify_release_ci import (
    REQUIRED_WORKFLOWS,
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
        "event": event,
        "status": status,
        "conclusion": conclusion,
        "run_attempt": attempt,
        "created_at": f"2026-12-01T00:{run_id:02d}:00Z",
        "updated_at": f"2026-12-01T00:{run_id:02d}:00Z",
        "html_url": f"https://example.invalid/runs/{run_id}",
    }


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
