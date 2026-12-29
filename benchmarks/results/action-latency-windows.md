# Windows `pixels_only` click latency

[Issue #638](https://github.com/dcc-mcp/dcc-cua/issues/638) tracks individual
clicks that need a fresh post-action image. Batch only when the later targets
are already known and independent of intermediate results.

## Installed 1.36.1 baseline

On Windows at 150% DPI, a 1332×951 isolated Chrome window received all 36
clicks in order. Each produced one trusted pointerdown and one trusted click.
Profiling and exact-window StageCut recording were enabled throughout.
Each mode ran two complete cycles in the order shown, with full PNG responses.

| Mode | Requests | Median request (ms) | P95 request (ms) | Median six-click wall time (ms) |
| --- | ---: | ---: | ---: | ---: |
| Serial, 0 ms | 12 | 577.5 | 734.7 | 3579.3 |
| Serial, 75 ms | 12 | 547.4 | 648.1 | 3322.9 |
| Batch, 0 ms | 2 | 635.5 | 669.5 | 635.5 |

The zero-delay serial run averaged 255.9 ms in post-observation, including
77.1 ms in capture exclusion, 87.6 ms in validation capture and 86.7 ms in
publication capture. These intervals are nested. Native action averaged
89.1 ms. The batch produced one full readback for six clicks. The small
sample cannot establish a tail distribution, a benefit from adding a delay
or a speedup for an unreleased build.

## Local test page

Run `python benchmarks/results/click_fixture.py --events <new-log-path>`.
The fixture prints a temporary loopback URL. Open it in an isolated test
profile. The first event creates the log. Use a fresh fixture for every run.
The fixture records misses and untrusted events so the verifier can reject
them. No outside service, user profile or browser debugging port is needed.
For an approved exact target, `--activate` on the measurement command requests
one activation and checks foreground ownership and overlap before measuring.

## Repeatable six-pad comparison

Use an authorized isolated foreground test window with six numbered,
non-navigating pads. Keep the window size, DPI, capture route, companion state,
warm-up, recording rate and machine load fixed across builds. Confirm
`provider=dcc-cua`, runtime version, PID and HWND before observation or input.
Use the project UI-control route for the exact window and record that window
continuously with StageCut from before the trigger through the visible result.
Do not automate a personal browser or use another input provider.

Collect six distinct observation-pixel centers in pad order with the same
binding. The fixture must log every trusted and untrusted `pointerdown` and
`click` in delivery order, including misses. Have it create a new JSONL file
on the first event and flush before the benchmark exits. Log the pad number
(1–6, or 0 on a miss), DOM `isTrusted`, and a monotonic timestamp in ms
relative to a single page time origin. Each line has this form.

```json
{"type":"pointerdown","pad":1,"trusted":true,"t_ms":123.5}
```

Run from the repository root. Supply the bound PID/HWND, the six centers
(`x1,y1;x2,y2;...;x6,y6`), and new paths for each run. Use the same harness
against both release builds. The script checks the returned binding before
the first snapshot and only issues input through the authorized local MCP task.

```powershell
$env:DCC_CUA_BENCH_BINARY = $binary
$env:DCC_CUA_ACTION_PROFILE = "1"
vx python benchmarks/results/measure_action_latency.py --pid $targetPid --hwnd $targetHwnd --pads $centers --cycles 6 --events $eventLog --output $report
```

One connection runs all selected modes. Each starts with its own snapshot.
`--cycles 6` gives **36 clicks per mode**. The legacy `--rounds` option
(default 6) counts RPCs, which gives unequal click counts across modes.
Batch order now always starts at pad 1. A complete cycle visits 1 through 6
exactly once in both cases.

| Mode | Calls per cycle | Requested wait | Required full readbacks per cycle |
|---|---:|---|---:|
| `serial0` | 6 × `execute_action` | 0 ms after each | 6 |
| `serial75` | 6 × `execute_action` | 75 ms after each | 6 |
| `batch0` | 1 × `execute_batch` | 0 ms settle | 1 |

Each action uses foreground raw input. The harness checks for an image block,
a successful post-snapshot and a new observation ID, then uses that ID on the
next request. It checks each batch receipt for six successful steps in order.
`execute_batch` uses `post_snapshot.mode: full` and the default full response.
Single calls request `capture_after: true` and full projection explicitly.

* Compare `rpc_summary` p50/p95 per request and `six_pad_wall_ms` p50/p95
  per complete cycle. The latter includes client processing between requests.
  Initial snapshots, metrics queries and event verification are outside
  cycle timing. The v2 report uses the median and nearest-rank p95.
  Report sample counts and repeat with more cycles for tails.
* With `--events`, missing, extra, untrusted, out-of-order or time-reversed
  events fail verification. `target_events` reports the ordered click count
  and the span from first pointerdown to sixth click per cycle. Without a
  fixture log it is null. A Host receipt alone cannot establish delivery.
* The v2 benchmark report omits PID, HWND, coordinates, task payloads and
  images. Keep the binding and raw logs local. Record build revisions and
  whether profiling was enabled alongside any published aggregate.
* Repeat with `DCC_CUA_ACTION_PROFILE` unset to check the unprofiled path.
  Keep profiled and unprofiled runs separate. Reject any run with a failed
  readback or a target change. Never retry an uncertain click blindly.

## Reading the optional Host profile

The local MCP server exposes cumulative counts and nanoseconds through
`dcc_cua_metrics.action_profile` when `DCC_CUA_ACTION_PROFILE=1`. The harness
subtracts counters around each mode and reports counts, means and totals.
It requires one return and post-observation per request and one native step
per click when profiling is enabled.
No per-click profiling request is added. `returned` includes returned action
handlers, including structured refusals. It excludes transport and MCP output
encoding. Profile counts alone cannot prove application success.

| Phase | Boundary |
|---|---|
| `session_authorization` | Handler session, capability, active task and interruption checks before queueing. Other policy checks and the initial remote lease check are outside this phase. |
| `input_queue` | Waiting for the physical input turn. |
| `batch_lease` | One post-queue remote lease preflight per batch. |
| `pre_dispatch` | Queued action revalidation and deadline, once per attempted step. A single request also includes its post-queue lease check here. |
| `overlay_yield`, `overlay_restore` | Actual companion yield and restore calls. A disconnected or already excluded layer can skip them. Yield duration includes waiting for acknowledgement and does not attest success. |
| `native_action` | Each native step, including its internal safeguards. |
| `verification` | Window list snapshots before and after execution. |
| `post_wait`, `post_observation` | Requested wait and the entire post-action observation, respectively. |
| `pixel_projection` | Optional MCP pixel probes only. Full image encoding and transport are outside this counter. |

These Windows one-shot subphases are **inside `post_observation`**.
Do not add them to their parent. No byte summaries, image hashes or window
identifiers are collected by these timers.

| Subphase | Boundary |
|---|---|
| `initial_target` | Initial exact-target availability check before one-shot acquisition. |
| `capture_exclusion` | Execution fence exclusion acquisition when a fence exists. Excludes the time holding or releasing the guard. |
| `validation_capture` | Gated validation frame, including desktop and native visibility checks. |
| `target_refresh` | Re-read target availability after validation. |
| `publication_target` | Desktop, availability and identity checks before publication or a strict retry. |
| `publication_capture` | Gated final frame, including native proof, PNG encoding and digest work. |

For one ordinary successful pair, expect one validation and one publication
capture. A permitted mixed-mode retry contributes two of each and three
publication-target checks, with a single exclusion lease. Failed phases that
return an error can still count. Live snapshots skip the one-shot breakdown.
An absent counter does not establish zero cost. Native occlusion proof remains
inside each capture. The activity preamble, feedback, remaining checks and
response packaging can still contribute to the unassigned time.

## Historical reference only

[`action-latency-windows-sample.json`](action-latency-windows-sample.json)
predates [#645](https://github.com/dcc-mcp/dcc-cua/pull/645) and has no
`pre_dispatch` values. This is the original single-pass Chrome reference.
The residual subtracts only phases available in that sample. It cannot be
assigned to any newly instrumented phase.

| Mode | RPC p50 | Returned (Host) | Native action | Post wait | Post observation | Verification (total) | Pre-instrumentation residual |
|---|---:|---:|---:|---:|---:|---:|---:|
| serial0  | ~500 ms | 513.0 ms | 32.5 ms | 0.0 ms  | 178.4 ms | 4.8 ms (2.4 ms x 2) | 297.3 ms |
| serial75 | ~650 ms | 651.1 ms | 40.1 ms | 84.7 ms | 208.1 ms | 7.6 ms (3.8 ms x 2) | 310.6 ms |
| batch0 (6 clicks) | ~680 ms total | 720.1 ms | 31.1 ms x 6 = 186.6 ms | 0.0 ms | 208.1 ms | - | 325.4 ms |

The original batch sample had six batches and 36 native actions. Its Host
values above are per batch. #645 separately reported about 104–107 ms for
single-action pre-dispatch on that setup. No new measurement of these phases
is included here.

## Choosing the action boundary

* For independent fixed targets, use a zero-settle batch with one final full
  readback when no intermediate decision needs pixels.
* For a single click, start with `capture_after: true` and
  `post_snapshot_delay_ms: 0`. The 75 ms variant measures a client-selected wait.
* When the next target depends on the image, **inspect every fresh readback**
  before choosing the next action. Wait for evidence of readiness if needed.
  The fixed-pad serial modes measure readback cost only. A separate dependent
  fixture must reveal the next target from the previous result and validate
  each decision before input. Report that workflow separately.

All routes require authorization, fresh target evidence, foreground and
occlusion checks, interruption handling and the applicable readbacks.
