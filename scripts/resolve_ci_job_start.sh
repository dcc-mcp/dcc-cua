#!/usr/bin/env bash
# Resolve the current job's original start without weakening its identity checks.
set -euo pipefail

query=$(cat <<'JQ'
def intel: .name == "verify (macos-26-intel, macos-x86_64, x86_64)";
.jobs as $jobs
| [$jobs[] | select(intel and .runner_name == env.RUNNER_NAME and .status == "in_progress")]
| if length == 1 then
    .[0] | [.started_at, .steps[0].started_at] | map(select(type == "string")) | min
  else
    error("current Intel job identity: named=\([$jobs[] | select(intel)] | length) runner=\([$jobs[] | select(intel and .runner_name == env.RUNNER_NAME)] | length) active=\([$jobs[] | select(intel and .status == "in_progress")] | length) exact=\(length)")
  end
JQ
)

for attempt in 1 2 3 4 5; do
  if started_at="$(gh api "/repos/$GITHUB_REPOSITORY/actions/runs/$GITHUB_RUN_ID/attempts/$GITHUB_RUN_ATTEMPT/jobs?per_page=100" \
    --jq "$query")" && [[ -n "$started_at" && "$started_at" != null ]]; then
    printf '%s\n' "$started_at"
    exit 0
  fi
  if (( attempt < 5 )); then
    echo "Intel job identity unavailable (attempt $attempt of 5); retrying read-only lookup" >&2
    sleep 2
  fi
done
echo '::error::Intel job identity or original start time unavailable after five attempts' >&2
exit 1
