# Windows `pixels_only` action latency (baseline instrumentation)

This note records a bounded investigation of the roughly 0.5 s cost of one
foreground `pixels_only` click with `capture_after`, and the fixed cost that
remains when actions cannot be grouped. **This is the first step: diagnostic
instrumentation and a repeatable benchmark, not a reduction in fixed latency
and not the acceptance of #638.** The `observation.rs` capture and occlusion
synchronization breakdown suggested by #638 remains future work.

## Measurement contract

One visible, unobscured target window bound to an exact PID/HWND, one
`dcc-cua mcp-server --via local` connection, fixed observation-pixel click
centers, and a `pixels_only` task granting a raw `click`. `snapshot` and three
modes are compared:

- `serial0`  - six single `execute_action` calls, `post_snapshot_delay_ms: 0`
- `serial75` - six single calls, `post_snapshot_delay_ms: 75`
- `batch0`   - six-click `execute_batch`, `settle_ms: 0`, `post_snapshot.mode: full`

Each call reuses the returned post-action `observation_id`. Client wall time is
measured around the MCP tool call with `response_projection: "full"`
(including the native post-action image block) in all three modes; `snapshot`
and `execute_action` pass it explicitly, and `execute_batch` omits it because
the field is only accepted on those two methods and defaults to `full`.
Host phase totals come from the opt-in
`DCC_CUA_ACTION_PROFILE=1` diagnostic. DOM `pointerdown`/`click` events on the
target page confirm that each click reached the intended control in order.

`measure_action_latency.py` reproduces these numbers; it performs a real JSON-RPC
`initialize` handshake, verifies `post_snapshot.success` and a non-empty
`observation_id` in both `execute_action` and `execute_batch`, and calls
`stop_task` before exiting. `action-latency-windows-sample.json` is a recorded
pre-instrumentation sample captured with the release binary before `PreDispatch`
was added; it has no `pre_dispatch` phase and is kept only as the before/after
instrumentation reference. Run the script with the instrumented binary to obtain
an updated JSON sample with `pre_dispatch`.

## Reference result (Windows, exact-window Chrome, six pads)

Numbers are single-pass observation-pixel timings, not a controlled benchmark
suite. They describe where time goes, not a guaranteed SLA. Before this change
`PreDispatch` was not a separate phase, so it was folded into the residual of
`Returned (Host)`; the phase column below is the previously hidden remainder
computed from the sample (not a measured `pre_dispatch` value).

| Mode | RPC p50 | Returned (Host) | Native action | Post wait | Post observation | Verification (total) | Pre-instrumentation residual |
|---|---:|---:|---:|---:|---:|---:|---:|
| serial0  | ~500 ms | 513.0 ms | 32.5 ms | 0.0 ms  | 178.4 ms | 4.8 ms (2.4 ms x 2) | 297.3 ms |
| serial75 | ~650 ms | 651.1 ms | 40.1 ms | 84.7 ms | 208.1 ms | 7.6 ms (3.8 ms x 2) | 310.6 ms |
| batch0 (6 clicks) | ~680 ms total | 720.1 ms | 31.1 ms x 6 = 186.6 ms | 0.0 ms | 208.1 ms | - | 325.4 ms |

The residual is `Returned (Host)` minus the phases recorded in the sample
(`input_queue` and `pixel_projection` are 0/absent). For `serial0` and
`serial75` it covers the newly instrumented `PreDispatch` block (lease,
interruption and exact-target revalidation) plus still-unmeasured work in
`handle_execute_action`: the two `OverlayYieldGuard::yield_if_pixels_only`
hide/restore IPC calls around native input, pre-queue authorization, and
response encoding. For `batch0` it covers the six per-step pre-dispatch and
authorization cycles because `handle_execute_batch` has no `PreDispatch`
wrapper; the sample's `native_action` aggregate (`mean_ms: 31.1`, `count: 36`)
already sums the six native steps (186.6 ms total).

`HostTimingPhase::PreDispatch` now isolates the lease/interruption/target
revalidation portion for `execute_action` and publishes it as
`action_profile.pre_dispatch`. An instrumented single-pass check on the same
setup reads ~104-107 ms for that phase; the rest of the residual above remains
unattributed to a phase and should not be reported as `pre_dispatch`.
`handle_execute_batch` is not instrumented with `PreDispatch`, so no batch
`pre_dispatch` measurement exists yet.

## Findings

- The native input itself is a small fraction of a single click. The dominant
  fixed costs are the guarded post-action pixel publication and the
  pre-dispatch lease/interruption/target revalidation.
- Adding a client-selected 75 ms post-snapshot delay adds roughly 80 ms of
  wait and does not reduce the post-observation capture; it is pure added
  latency for independent clicks.
- Grouping independent clicks into one `execute_batch` amortizes the
  per-action observation and pre-dispatch cost. Steps that depend on fresh
  pixels still need a single action with `capture_after`.
- Before this change, pre-dispatch revalidation had no diagnostic phase, so
  roughly half of a single click's wall time was invisible to the profiler.
  `HostTimingPhase::PreDispatch` now measures that block for single actions;
  completing the phase ledger for batches and the remaining unmeasured
  intervals is a follow-up.

## Recommended low-latency settings

- Independent clicks that do not need intermediate pixels: one
  `execute_batch` with `settle_ms: 0` and a single `post_snapshot.mode: full`.
- A single click that must be followed by a fresh observation: `execute_action`
  with `capture_after: true` and `post_snapshot_delay_ms: 0`. Do not add a
  fixed delay for independent clicks; use a `wait` step only when the
  application genuinely needs time to react.
- Keep the exact target foreground and unobscured. Occlusion proof and
  foreground revalidation remain mandatory and are not bypassed by these
  settings.

All authorization, target-freshness, focus, occlusion, interruption and
post-action readback guarantees are unchanged.
