# Windows pixels_only action latency

This note records a bounded investigation of the roughly 0.5 s cost of one
foreground `pixels_only` click with `capture_after`, and the fixed cost that
remains when actions cannot be grouped.

## Measurement contract

One visible, unobscured target window bound to an exact PID/HWND, one
`dcc-cua mcp-server --via local` connection, fixed observation-pixel click
centers, and a `pixels_only` task granting a raw `click`. `snapshot` and three
modes are compared:

- `serial0`  - six single `execute_action` calls, `post_snapshot_delay_ms: 0`
- `serial75` - six single calls, `post_snapshot_delay_ms: 75`
- `batch0`   - six-click `execute_batch`, `settle_ms: 0`, `post_snapshot.mode: full`

Each call reuses the returned post-action `observation_id`. Client wall time is
measured around the MCP tool call. Host phase totals come from the opt-in
`DCC_CUA_ACTION_PROFILE=1` diagnostic. DOM `pointerdown`/`click` events on the
target page confirm that each click reached the intended control in order.

`measure_action_latency.py` reproduces these numbers. `action-latency-windows-sample.json`
is a recorded sample captured with the release binary before `PreDispatch` was
instrumented, so its phase totals do not include that column. The script never
moves, focuses or launches windows; the target must already be foreground and
unobscured.

## Reference result (Windows, exact-window Chrome, six pads)

Numbers are single-pass observation-pixel timings, not a controlled benchmark
suite. They describe where time goes, not a guaranteed SLA.

| Mode | RPC p50 | Returned (Host) | Native action | Post wait | Post observation | Pre-dispatch (unmeasured before this change) |
|---|---:|---:|---:|---:|---:|---:|
| serial0  | ~500 ms | ~500 ms | ~30-45 ms | ~0 ms  | ~180-220 ms | ~230-280 ms |
| serial75 | ~650 ms | ~640 ms | ~25-40 ms | ~80 ms | ~200-230 ms | ~240-300 ms |
| batch0 (6 clicks) | ~680 ms total | ~720 ms | ~30 ms x 6 | ~0 ms | ~210 ms | ~230-280 ms |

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
  `HostTimingPhase::PreDispatch` now measures it, and the CLI action profile
  publishes it as `action_profile.pre_dispatch`. With the instrumented binary,
  the previously hidden block reads ~104-107 ms per click, so the measured
  phases now account for the native action, the post-action capture and the
  pre-dispatch revalidation in one request.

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
