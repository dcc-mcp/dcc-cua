# Interactive Stage Execution and Viewport Cadence Clocks

Issue reference: [#444](https://github.com/dcc-mcp/dcc-cua/issues/444).

## Separated Clock Model (`dcc_cua_protocol::stage_cadence`)

Long-running foreground modeling/stage runs distinguish four independent clocks per stage operation so viewport or compositor latency cannot distort native execution timing or exhaust downstream operation leases:

1. **`command_accepted_at_ms`**: When the DCC application natively accepts the typed operation. Each `OperationTimerLease` starts strictly at `accepted_at_ms` (`deadline_at_ms = accepted_at_ms + budget_ms`), isolated from any earlier unacknowledged shortcut wait (`UnacknowledgedShortcutRecord`).
2. **`stage_completed_at_ms`**: When the native scene/geometry mutation completes inside the DCC process (`stage_execution_ms = stage_completed_at_ms - command_accepted_at_ms`).
3. **`viewport_redrawn_at_ms`**: When the viewport finishes redrawing the updated geometry (`viewport_redraw_lag_ms = viewport_redrawn_at_ms - stage_completed_at_ms`).
4. **`obs_frame_changed_at_ms`**: When the recorded/composited OBS stage surface actually changes pixel digest (`obs_frame_lag_ms`). `scripts/voxy_obs_stage.py --cadence-log <path>` records content-free SHA-256 pixel-change timestamps only when presented pixels mutate.

## Continuity, Reopen, and Guard Invariants

- **`StageCadenceJournal`**: rejects interrupt-generation changes (`Interrupted`), foreground loss (`ForegroundLost`), clock regressions (`ClockRegression`), and duplicate `operation_id` / `stage_index` commits (`DuplicateDelivery`).
- **Independent reopen verification**: `ReopenVerification` verifies post-run reopened part count and geometry digest match before marking `completed_all_stages()`.
- **`compare_stage_prefix`**: verifies stage-by-stage index and geometry digest parity across an interrupted reference run and a completed full foreground take.
