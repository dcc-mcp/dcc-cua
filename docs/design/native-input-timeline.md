# Native Windows recording and StageCut

Use the DCC-CUA Windows exact-window `pixels_only` session for input and
capture. The operator can enable a recording-local sidecar by setting
`DCC_CUA_RECORD_INPUT_TIMELINE=1` in the recording Host process before startup.
For a local CLI task, set the existing `DCC_CUA_RECORDING_OUTPUT_ROOT` to an
operator-owned output directory and run `dcc-cua task-jsonl --via local`.
Grant recording and only the required raw actions for the exact target.
The setting adds no input authority. It neither observes other applications nor
records global hardware events. A resident Host uses its own environment.

Report the version and exact PID/HWND before observation or input. Call
`prepare_workspace` as required by the Host, then take a fresh observation.
Use `recording_start`, verified input and fresh readback, `recording_stop`,
then `stop_task`. Retain the finalized MP4, capture JSONL, input JSONL
and manifest together. A refusal or an uncertain delivery is not a successful
gesture. The visible application result still needs independent confirmation.

The Windows wheel scope is `scroll` with `raw_input`, a fresh pixel
observation and explicit foreground delivery. Set x/y in screenshot pixels.
Set exactly one signed axis to 1–12 line steps in magnitude. Positive
`scroll_y` goes down, negative goes up. Positive `scroll_x` goes right.
The backend checks the same window, input lease, interruption status and
reachability for every detent. Page scroll, mixed axes and scroll modifiers
are unsupported. This contract is independent of any application's zoom settings.

For a blocked point, see [Windows overlay checks](windows-pointer-overlays.md).
Use the exact target and verify its current hit before continuing. If a global
shortcut activated another application, recheck foreground and capture ownership
and choose a non-conflicting shortcut. Do not repeat an uncertain dispatch.

## Wire format

`capture_provenance.input_timeline` references a local `.input.jsonl`
file with schema `dcc-cua-native-input-v1`, clock `unix_ms`, SHA-256,
record and sample totals, finalization and truncation flags. An input record
is an acknowledged physical delivery. It carries process and window IDs,
the observed source size, kind, button, approved modifier names, optional
shortcut or wheel line vector, and ordered batches with millisecond dispatch
timestamps and window-relative positions. No text, clipboard, title or
desktop position is recorded. Ordinary printable keys and unsupported chords
are omitted. The bound is 100,000 input samples per take. A truncated
timeline is explicitly marked and cannot be verified as complete.

Clicks use one batch, double clicks use two, and drags preserve the down,
every submitted intermediate move and the release. Wheel records retain the
signed line count and one batch per detent. Approved shortcuts use their
down/up timing. The proof describes OS insertion, not application acceptance.

## Import

Run `stagecut import-cua showcase.manifest.json -o take.json --json`.
Require both `mapping_verified` and `input_verified` for a native gesture
replay. The importer verifies the sidecar against the frame identity, dimensions
and source clock, then maps each position into the encoded window once.
The digests detect accidental change. They are not signatures. Legacy videos
can still be imported without claiming verified input. Direct multi-segment
recordings per source for gesture overlays.

## Measuring continuity

Run `python scripts/measure_wgc_input.py <showcase.manifest.json>` on a
single finalized Windows take. Count only admitted compositor samples.
Report the full-take rate separately from samples between the first and
last confirmed input batches. Quiet windows can legitimately produce no
new content. The next-sample delay measures sampling opportunity, without
claiming the application has responded. Inspect the viewport separately.

While recording, an owned input guard requests cooperative cursor
suppression from other Hosts for the whole gesture. A visible peer still
blocks publication. Read `input_overlay_frames_discarded` from
`recording_state` before stopping. Each frame is independently admitted
at capture and at the encoder. Revocation closes new admissions first,
then waits for all in-flight permits, including those held on the parent.
