# DCC-CUA latency measurements

Measure before changing the runtime. PNG encode CPU time is one component;
it cannot establish an end-to-end speedup. Keep protocol, native Host and agent
workflow measurements separate. None of these measurements authorize UI access.

Embedding hosts can enable [content-free Host request timing](host-request-timing.md)
through a constructor-owned observer. This optional boundary distinguishes action
FIFO waiting, driver actions, explicit post-action waiting/observation and other
covered provider calls without changing control responses. It does not measure
the full task, client transport or automatic cleanup. Keep its setting in the
private measurement metadata and compare its overhead before pooling samples.

## Protocol baseline without desktop access

Use a private copy of a release artifact. Verify its archive checksum and install
manifest first. Do not replace an installed binary or terminate existing MCPs.
Record the release/source commit, artifact hash, OS and power/load conditions
alongside the report. Run baseline and candidate alternately under comparable load.

```powershell
vx uv run --no-project python scripts/cua_latency.py protocol `
  --binary C:/private/runtime/dcc-cua.exe `
  --expected-sha256 <manifest-binary-sha256> --expected-version 1.14.0 `
  --trials 30 --warm-samples 10 --output C:/private/evidence/protocol.json
vx uv run --no-project python scripts/cua_latency.py summarize C:/private/evidence/protocol.json
```

The only requests are `initialize`, `notifications/initialized` and `ping`.
The runner creates one process per trial, retains the exact process handle and
closes stdin after each trial. A bounded exit timeout triggers termination of that
owned child only, recorded as failed EOF cleanup. There are no task, discovery,
Host, screenshot, accessibility or input calls. A failed request ends that trial;
there is no replay. Evidence files are created exclusively, never overwritten.
Connection diagnostics use a fresh sibling directory beside the output, protecting
other owners' registry records from terminal-record retention.

| Phase/stage | Measured interval |
| --- | --- |
| cold/startup | Before process spawn through validated initialize response and initialized notification write |
| warm/end_to_end | Client serialization/write through parsed, correlated ping result on the same connection |
| cold/cleanup | Stdin EOF through process exit (includes fallback wait if EOF exit fails) |

The cold measurement includes process creation and MCP initialization, but not
native Host initialization. It does not flush the OS page cache. Warm samples
share a process; report trials and samples per process, and do not treat every
ping as an independent process-start experiment. This baseline excludes model and
Agent Host round trips and cannot prove desktop-task performance or orphan recovery.

## Native task baseline after desktop coordination

Before observing or entering input, register the exact disposable project-owned
target and desktop window with the coordinating chat. Publish `provider=dcc-cua`,
runtime version, PID, full process birth and HWND; use the project's authorization
and exact-target routing. Preserve other applications, browser sessions and daemons.

Use a fixed fixture, target dimensions, observation mode and operation. Capture
each of these intervals at its actual boundary, without inventing absent stages:

| Stage | Boundary |
| --- | --- |
| startup | Task start through successful target-bound session readiness |
| queue | Host dispatch admission through start of execution |
| capture | Native capture call through encoded exact-target image availability |
| uia | Accessibility request through bounded tree/token result |
| action | Admitted mutation through native action completion |
| verification | Post-action observation plus fixture assertion of the intended effect |
| end_to_end | Client request send through verified operation completion |
| cleanup | Task stop through session acknowledgement and owned Host completion |

For each operation record raw monotonic durations in milliseconds, outcome, trial
identity, scenario, source/binary hash and binding. Keep task-start and first-operation
cold samples separate from warm operations in that same task. A pixels-only run
has no UIA samples. Existing `host-jsonl.metrics.v3` totals/maxima cannot reconstruct
percentiles or queue time. `capture_diagnostics` is opt-in and adds work: measure
instrumented and normal runs separately. The existing ignored SDK fixture
`owned_window_snapshot_latency` provides capture measurements only, not MCP E2E.

The summarizer accepts an already-collected, private native report in this shape:

```json
{
  "schema": "dcc-cua.latency.v1",
  "boundary": "native_task",
  "samples": [{
    "trial_id": "example-only",
    "scenario": "fixture-click-capture-after",
    "phase": "warm",
    "stage": "end_to_end",
    "duration_ms": 123.0,
    "outcome": "success",
    "binding": {
      "provider": "dcc-cua", "runtime": "1.14.0",
      "source_revision": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
      "binary_sha256": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
      "pid": 42, "process_birth": "2026-10-24T00:00:00Z", "hwnd": 123,
      "observation_mode": "pixels_only", "width": 1280, "height": 720
    }
  }]
}
```

This example is synthetic. The summarizer validates structure, not authenticity
or authorization. Full source and binary hashes are required; all binding fields
and the scenario participate in grouping. Never mix different input operations,
diagnostics settings or cleanup contracts in one distribution. The report can
include additional private metadata; do not store screenshot content or tool args.

Percentiles use nearest rank and keep outliers. Errors and timeouts remain in
attempt counts, outside success-only percentiles. Missing stages remain unmeasured.
Below 100 successes the tail warning is set: p95 is descriptive, not a stable
performance guarantee. Stage percentiles overlap and must never be added or
subtracted to derive end-to-end percentiles. Compare correctness, rejection and
cleanup rates alongside latency before accepting an optimization.

## Compare an existing anonymous ABBA benchmark

The [runtime history](cross-session-history.md) command reports decisions
and task elapsed time. It cannot reconstruct per-action intervals.
`compare-history` reads an explicit, closed SQLite CUA1 snapshot
(application ID `0x43554131`, user version 1).

### Create a snapshot from one operations report

With Python 3.11+ and SQLite 3.37+, supply a previously authorized
two-target `operations.json` and a new local output path. No other collector,
installed runtime, GUI, network or Python packages are needed for import.

```powershell
vx python -B scripts/cua_latency.py import-history $report --output $snapshot
vx python -B scripts/cua_latency.py compare-history $snapshot --scenario native-two-target-204-v1
```

The first command preserves attempts and confirmations even when the task
failed before step one or stopped partway through. An operations file alone
cannot establish native readback counts or recording coverage. The comparison
reports missing evidence and leaves deltas null. Repeating the second command
does not modify the snapshot.

For an evidence-backed comparison, explicitly name the two **same-run**
companions after verifying recording coverage. Use another unused output path.

```powershell
vx python -B scripts/cua_latency.py import-history $report --output $verifiedSnapshot `
  --decisions $decisionFile --recording $recording
vx python -B scripts/cua_latency.py compare-history $verifiedSnapshot --scenario native-two-target-204-v1
```

* `--decisions` selects one file under the report's
  `history/decisions/mcp-connection-*.json`. Supply the exact name. The
  importer never searches for files. It accepts the one-row
  `dcc-cua.decisions.v1` benchmark subset for a dedicated `task_jsonl`
  connection without model usage. Native counters, clean closure, runtime
  version, route and discarded rows are checked. Session tags are dropped.
* `--recording` selects the adjacent `response.mp4`. Only regular-file
  metadata and the report's `recording_ok` flag are checked. The importer
  cannot establish authorship, playability or coverage.
* Input JSON is limited to 128 KiB per file. The operations object requires
  `provider=dcc-cua`, `recording=stagecut-window`, `scenario`, UTC `utc`,
  numeric three-part `version`, lowercase `runtime_sha256`, boolean
  `complete` and an `attempts` array. Optional fields are `closed`,
  `recording_ok`, `failure_stage`, `startup_ms`, `initial_read_ms`,
  `sequence_ms` and `capture_preparation_ms`. Each attempt requires a
  consecutive one-based `n`, ABBA `route`, boolean `confirmed` and the fields
  `prepare_ms`, `action_ms`, `verification_ms`, `verified_ms`. Only the last
  unconfirmed attempt can have just a prefix of these timings. Durations must be nonnegative whole microseconds expressed
  in milliseconds. Unknown fields and duplicate keys are rejected.
* Store snapshots privately. They retain normalized sampling UTC, scenario,
  runtime version and digest, a canonical report digest, flags, controlled
  outcome codes, counters and timings. Raw JSON, paths, input text, window
  identifiers, images and recordings are excluded.
* The writer closes its staging database before publishing by hard link.
  Use a local filesystem with hard-link support. Existing outputs are never
  replaced or appended to. Use a new name for a later report. Exit 0 means
  the snapshot was written, including a failed or pending run. Bad input or
  storage errors exit 2. After interruption check the destination before
  retrying.

Run `vx python -B -m unittest scripts.test_cua_latency.OperationImportTests`
for repository-only synthetic round trips, rejection and interruption tests.
The size sentinel used in those tests is not a recording.

### Interpret the comparison

The reader opens the file read-only and rejects journal sidecars. It never
collects traffic, imports reports, opens recordings or scans user history.
Output contains aggregate counts and timings. No paths, run identifiers,
timestamps, binary hashes or arbitrary failure text are included.

* Select one fixed two-target scenario. `native-two-target-v1` has 12 steps
  and 19 observations. `native-two-target-204-v1` has 204 and 307. Each
  zero-based block is refresh, reuse, reuse, refresh. Refresh reads again
  before acting. Reuse consumes the previous readback. Both routes must
  confirm every action with a fresh readback. Each side uses the same runs.
  Mixed versions or binaries are rejected. Use `--binary-sha256` with a
  full lowercase digest to select one build.
* `--metric` defaults to `verified_ms`, measured from preparation through
  confirmation. Alternatives are `prepare_ms`, `action_ms` and
  `verification_ms`. Stored integer microseconds are converted to ms.
  As in runtime history, P50 is the median and P95 is nearest rank. The
  separate `summarize` command uses nearest rank for both.
* Failed, pending, missing-recording or inconsistent runs block all deltas,
  including failures before the first step. Percentiles use complete runs
  with matching native counts, clean closure and recording evidence only.
  Fewer than 100 qualifying actions per side also leaves `change_ms` null.
  Inspect `verdict` even on exit 0. Invalid input exits 2.
* `descriptive_only` reports reuse minus refresh for each percentile. One
  long run contains 102 actions per route, all within the same session.
  These are not independent trials. The reader relies on the producer for
  ABBA ordering and the fixed fixture. It cannot establish video coverage,
  equivalent machine load, or a general speedup across builds or applications.
