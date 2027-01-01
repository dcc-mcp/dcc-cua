# Opt-in Host request timing

## Decision and scope

The first diagnostic boundary is a Host request, not a complete desktop task.
An embedding Agent Host can supply a `HostTimingObserver` through
`HostSecurityServices::with_timing_observer`. The default is disabled. IPC
requests cannot enable or replace this observer, and it grants no authority.
Normal control responses, image attachments and existing metrics are unchanged.
The Host adapter boxes its large dispatch future to bound stack use in both
modes. Disabled timing is not a claim of zero allocations or zero overhead.

The observer receives a bounded, content-free `HostTimingSample` after handling
finishes or the handling future is dropped. It must return promptly; use a
bounded non-blocking sink and account for discarded samples in the embedding
application. Do not perform disk or network I/O in `record`. Observers must not
panic; unwind panics are contained without replacing the operation result.
A slow observer can still delay its caller, and an abort build cannot contain
a panic.

## Recorded boundaries

| Field or phase | Start and end | Coverage limit |
| --- | --- | --- |
| request `elapsed_ns` | Entry to Host handling through evidence finalization, or destruction of that handling future | Excludes frame reading, response rewriting/writing and observer delivery |
| `session_preparation` | Existing granted window-session construction/start call | Excludes preauthorization and final authorization; desktop-session startup is not instrumented |
| `session_authorization` | Session and capability lookup, task validation and interruption gate | Window action and batch handlers only. Excludes subsequent policy and lease checks |
| `raw_input_queue` | Waiting for the action helper's OS-input FIFO guard | Includes window batches. Excludes lock ownership time and other direct lock sites |
| `batch_lease` | Post-queue batch lease preflight | Once before the step loop |
| `pre_dispatch` | Queued revalidation and deadline check | Per attempted step. A single action includes its post-queue lease check here |
| `overlay_yield`, `overlay_restore` | Companion yield and restore calls | Excludes guard lifetime. Skipped calls contribute no samples |
| `snapshot` | Explicit window/popup capture orchestration, or accessibility-only provider observation | Includes provider checks/encoding performed by that route; not a separate GPU or PNG measurement |
| `native_action` | Session action or individual batch step | Includes internal checks |
| `post_action_wait` | Existing explicit post-action-delay helper | Includes its interruption checks; does not add or change a delay |
| `post_observation` | Existing post-action accessibility or screenshot call | Does not add an observation or change its mode |
| `initial_target`, `target_refresh`, `publication_target` | Initial availability, post-validation refresh and pre-publication identity checks | Nested inside one-shot Windows pixel readback |
| `capture_exclusion` | Execution fence exclusion acquisition | Only with an execution fence. Excludes the time holding and releasing it |
| `validation_capture`, `publication_capture` | Gated initial and final frames, including their native visibility checks | Nested inside one-shot Windows pixel readback. Strict retries count separately |
| `condition_wait` | Existing `wait_for` handler or `wait_for_window` provider call | Includes polling and predicate work; retains the original deadline and cancellation rules |
| `verification` | Provider `verify_state` or before/after window list snapshots | Excludes image response preparation and Host evidence finalization |
| `post_observation_outer` | Entering the `execute_action` post-action observation branch through `verification` and effect attachment, before Host response packaging | Opt-in diagnostic outer bound that includes `post_observation`, capture and `verification`; overlaps both `post_observation` and `verification` and must not be summed with either, and excludes `response_projection`, observation recording, lease renewal and response packaging |
| `response_projection` | Host response assembly in `execute_action`, or successful MCP tool-result projection (recorded under the same diagnostic key) | Includes snapshot observation recording, remote lease renewal and response packaging, not just packaging. On a successful full-screenshot `execute_action`, Host and MCP each contribute one sample, so their mean is not a per-action cost |
| `session_cleanup` | Existing explicit window `stop_session` call | Excludes automatic idle/disconnect cleanup and desktop-session cleanup |

Stages are aggregated per request in a fixed-size collector. Missing stages are
absent, not zero. `count` and `total_ns` cover futures that returned, including
those returning an error. `dropped_count` counts entered futures that did not
return and contributes no completed duration. It does not establish whether
native work stopped or an effect occurred. Request outcomes `returned`, `error`
and `dropped` describe handling, not business success, rollback or input release.
An `Ok` response may contain a refusal, timeout, unknown effect or failed
post-observation. Preserve and inspect the original response contract.

The six Windows readback subphases report completed calls only, including
returned errors. Cancellation is tracked by the enclosing `post_observation`
guard. The Host observer still receives one sample after request cleanup.
For the local MCP profile and per-mode counter deltas, see the
[Windows click benchmark](../../benchmarks/results/action-latency-windows.md).

All durations use a monotonic clock. The request total contains stage time and
other work; stages and request totals must not be added into an end-to-end total.
Nanosecond units do not imply nanosecond measurement accuracy.
Unpolled requests and frames rejected before entering the handler have no
sample. Connection capacity admission and same-connection head-of-line waiting
are outside the handler clock; `raw_input_queue` measures only the documented
action FIFO acquisition.

## Privacy and ownership

Records contain a schema, process-local request sequence, closed request/phase
and handling-outcome enums, durations and counts. They contain no caller request
ID, session/task ID, method string, parameters, results, error text, paths, URLs,
window identity, coordinates, accessibility content, pixels or pixel summaries.
The local sequence identifies a sample, not a trusted task binding. Concurrent
requests may publish out of sequence; timing alone cannot associate them with
one business task. Keep any authorized task correlation in the embedding host.

No authorization, freshness/generation, native-instance, geometry/DPI,
Validation/Publication, input ownership or cleanup condition is weakened.
Timing does not add retries. Partial actions and failed post-observations retain
their existing unknown-effect and fresh-observation requirements. Callback
delivery occurs after the handling future and its input guards are destroyed.

## Validation and remaining measurements

Ordinary tests use synthetic futures and in-memory observers. They check
unchanged return values, errors, dropped/timeout futures, bounded stage records,
isolation, input-guard lifetime and content-free serialization. Protocol tests
use a fake channel that cannot dispatch to a desktop and compare response frames
with timing disabled/enabled. Connection-generated random IDs are normalized only
where necessary for comparison.

The ignored release probe compares disabled/enabled timing on the same synthetic
work in alternating paired batches. It reports instrumentation overhead only.
Its sink, payload, batch size and measured boundary must accompany the results;
do not extrapolate them to screenshot speed or desktop-task latency. Ordinary
tests impose no wall-clock performance threshold.
The disabled comparison uses this version's wrapper, not the previous
unwrapped Host. It does not measure the adapter's additional boxing or prove
that the default path has no regression against the previous version.

Connection/session negotiation, transport, MCP conversion, model/Agent Host
round trips, automatic cleanup, WGC initialization/readback/encoding sub-stages
and full task completion remain separate measurements. Do not infer queue time
by subtracting client and Host timings. Before native measurements, follow the
ownership, runtime-identity and fair-comparison requirements in
[latency-benchmark.md](latency-benchmark.md). Use task assertions and report
failures, unknown outcomes and cleanup alongside successful latency samples.
