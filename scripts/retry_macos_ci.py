"""Inspect one main CI allocation failure and optionally retry that job once.

The default is read-only. A retry keeps the original workflow, commit, and
successful jobs. It never dispatches or reruns a release workflow.
"""
import argparse
import json
import subprocess

if __package__:
    from .verify_release_ci import REQUIRED_JOBS, REQUIRED_WORKFLOWS, _require_source_sha, read_jobs
else:
    from verify_release_ci import REQUIRED_JOBS, REQUIRED_WORKFLOWS, _require_source_sha, read_jobs


REPOSITORY = "dcc-mcp/dcc-cua"
API = "https://api.github.com"
ALLOCATION_FAILURE = "The job was not acquired by Runner of type hosted even after multiple attempts"


def get(url, _token=None):
    return json.loads(subprocess.check_output(["gh", "api", url], timeout=30))


def retry_candidate(run_id, source_sha, request=get):
    _require_source_sha(source_sha)
    if type(run_id) is not int or run_id <= 0:
        raise ValueError("invalid run ID")
    root = f"{API}/repos/{REPOSITORY}"
    run = request(f"{root}/actions/runs/{run_id}")
    label = dict(REQUIRED_WORKFLOWS).get(run.get("path"))
    if (label not in {"CI", "Blender workflows"} or run.get("id") != run_id
            or run.get("head_sha") != source_sha or run.get("head_branch") != "main"
            or run["head_repository"]["full_name"] != REPOSITORY
            or run.get("event") != "push" or run.get("run_attempt") != 1
            or run.get("status") != "completed" or run.get("conclusion") not in {"failure", "cancelled"}):
        raise ValueError("expected the first failed main push run for the exact source")
    jobs = read_jobs(REPOSITORY, dict(run_id=run_id, run_attempt=1), source_sha, None, API, request)
    candidates = []
    for name, job in jobs.items():
        if job["conclusion"] == "success":
            continue
        if label == "CI" and name == "browser-extension" and job["conclusion"] == "skipped":
            continue  # Native-only plan. Release coverage is always checked separately.
        if label == "CI" and name == "CI result" and job["conclusion"] == "failure":
            failed = [s["name"] for s in job["steps"] if s["conclusion"] != "success"]
            if failed == ["Require every planned check"]:
                continue
        if (REQUIRED_JOBS[label].get(name) != "macos-15"
                or job["conclusion"] != "cancelled" or job["labels"] != ["macos-15"]
                or job["runner_id"] != 0 or job["steps"] != []):
            raise ValueError(f"not an unassigned macOS ARM job: {name}")
        candidates.append(job["id"])
    if len(candidates) != 1 or type(candidates[0]) is not int or candidates[0] <= 0:
        raise ValueError("expected exactly one unassigned macOS job")
    job_id = candidates[0]
    annotations = request(f"{root}/check-runs/{job_id}/annotations?per_page=100")
    failures = [item["message"] for item in annotations if item["annotation_level"] == "failure"]
    if len(annotations) >= 100 or failures != [ALLOCATION_FAILURE]:
        raise ValueError("missing unambiguous hosted-runner allocation evidence")
    return job_id


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--run-id", required=True, type=int)
    parser.add_argument("--source-sha", required=True)
    parser.add_argument("--apply", action="store_true", help="retry the verified job and dependents once")
    args = parser.parse_args()
    try:
        job_id = retry_candidate(args.run_id, args.source_sha)
    except ValueError as error:
        raise SystemExit(f"Retry refused: {error}") from None
    print(f"Eligible job {job_id} in run {args.run_id} at {args.source_sha}")
    if args.apply:
        subprocess.run(["gh", "run", "rerun", "--repo", REPOSITORY, "--job", str(job_id)],
                       check=True, timeout=30)


if __name__ == "__main__":
    main()
