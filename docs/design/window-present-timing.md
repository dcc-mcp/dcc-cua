# Correlating Windows application updates and WGC delivery

Use this opt-in diagnostic with a local dcc-cua window task that already has
a fresh native snapshot and explicit recording authority. The helper does
not capture pixels or inject input. It reads target-scoped graphics metadata
and samples thread cycles and process times. Do not infer a window binding
from a title, an old process ID or a process-wide graphics event.

## Build and collect

From a Developer PowerShell with an x64 MSVC toolchain and the Windows SDK,
compile the helper into a private output directory. The existing login must
have permission to start an ETW session. Treat an unavailable provider or an
access failure as missing evidence. Do not stop other loggers.

```powershell
cl.exe /nologo /EHsc /W4 /O2 /std:c++17 /utf-8 /Fe:window_present_trace.exe scripts/window_present_trace.cpp advapi32.lib
python scripts/trace_window_present.py ./window_present_trace.exe $bindingJson $snapshotJson $newCsv --seconds 110
```

The JSON files are the current task's structured start result and a local
receipt containing `method=snapshot` and the structured result under
`data`. The application PID, HWND and task ID must agree. Preserve integers,
especially the process creation FILETIME. Do not round-trip evidence through
a floating-point JSON parser.

A supervisor can use `trace_window_present.trace` as a context manager with
`bound_target(binding, receipt)`. Enter after window preflight. Start the
authorized recorder after the ready signal, finalize before leaving the
context and wait for the private logger to drain. Keep the CSV, .log and
.csv.cpu.csv together. The trace is bounded to 180 seconds and one target
instance. Only a whitelisted set of graphics event IDs is enabled, using
[ETW process and event ID filters](https://learn.microsoft.com/en-us/windows/win32/api/evntprov/ns-evntprov-event_filter_descriptor).
The consumer filters again. A zero HWND is process-only evidence. No raw
ETW payloads, stacks, screenshots or keystrokes are written by this helper.

## Analyze

```powershell
python scripts/correlate_window_present.py $manifest $newCsv --origin-ms $reviewStartUnixMs > interval-report.json
python scripts/test_window_present_timing.py
```

Omit the origin to measure from the first video sample. The analyzer checks
sidecar hashes, clock order, event-loss flags, trace coverage, stream and
target continuity. It supports single-segment takes with a native input
timeline and matching Win32k AppRenderingUpdate events. It fails closed if
the target exposes no such events. A separate Present analysis is required
for a DXGI-only application.

- The ETW logger uses QPC and reads [raw event timestamps](https://learn.microsoft.com/en-us/windows/win32/api/evntrace/ns-evntrace-event_trace_logfilew).
  [SystemRelativeTime](https://learn.microsoft.com/en-us/uwp/api/windows.graphics.capture.direct3d11captureframe.systemrelativetime?view=winrt-26100)
  provides compositor time. QPC fields ending in 100ns are in 100 ns units.
  Wall time only aligns input receipts and the review clock.
- A Win32k update describes an application window region. It is neither a
  render-complete fence nor evidence that a sculpt operation completed.
  The 96 by 96 threshold is an exploratory size split. Small events can be
  cursor feedback, and large events can include UI. A callback cannot
  identify a particular submitted dirty region.
- The frame callback records the timestamp of the wake hint. A stale hint,
  timeout recovery or already-queued surface is not counted as a new wake
  latency. `latest_callback_100ns` can be coalesced. Frame selection, native
  validation, cancellation, admission and publication still belong to the
  original capture owner. Never replace compositor time with callback time.
- Check previous frame age and the delay between publication and the next
  wait before attributing a long interval to delivery. CPU cycles are
  activity samples, not a CPU scheduler trace or function-level profiler.
- Preserve both the historical millisecond threshold including hold edges
  and the exact 100 ns internal-gap count. Switching the denominator can
  obscure an actual regression.

## Optional host paint path and DWM clocks

For a controlled profiling take, pass `--compositor-pid` to the trace wrapper
or `compositor_pid=...` to the context manager. Select the existing DWM
process in the target's Windows session. The native helper verifies its
image name and Windows session and confines collection to the two PIDs.
This option asks ETW for event 41 stacks, filtered by event ID. Only the
target executable's frames contribute to a bounded run-local path ID.
Addresses, symbols and raw stacks are discarded. IDs are not stable across
runs. A zero ID is unknown. A failed stack subscription falls back to
timestamp-only events and is reported in the log.

```powershell
python scripts/viewport_timing.py $manifest $newCsv --origin-ms $reviewStartUnixMs --roi $left $top $right $bottom > viewport.json
python scripts/test_viewport_timing.py
```

Use the application bitmap's dirty-rectangle coordinates for the exclusive
right/bottom viewport bounds. Check them against the actual host and DPI.
A WGC physical pixel can differ from a Win32k bitmap coordinate. An overlap
means a submitted region touched the viewport, including brush graphics
and UI. Do not count those updates as complete model frames. The adapter
does not hook the renderer, issue redraw commands or require a host restart.

In the CSV, `pid` identifies the bound recording and `emitter_pid` the event
source. `DwmClock` event 59 is a session render timestamp only. `DwmWin32k`
event 122 additionally requires the observed HWND. Treat missing 122 events
as unavailable. Never infer that a particular DWM tick displays a specific
update. All time-to-next metrics are temporal neighbors and exclude the
part of a gesture after its release.

For drag replay, retain the original duration and waypoint count in the
evidence. The local pacer compensates for recent guard cost, limits catch-up
after a late delivery, and never sleeps between the final check and dispatch.
The last point keeps its requested deadline. Exact foreground, input release,
interruption, observation and recording gates remain authoritative.

## Frame feedback during a recorded brush stroke

A live recording of the same window at 24 fps or above can supply a
non-blocking WGC clock for ZBrush left drags. It reads the latest sequence
and conservative frame age. A paused stream, a source error or a missing
clock cannot supply feedback. The controller never requests a new frame.
It cannot observe private sculpt work or force the application to redraw.

The controller uses the nominal waypoint interval (clamped to 16–50 ms).
A sustained slower source can add up to half a waypoint period to the two-period grace window. Beyond the grace window, the controller adds a bounded scheduling offset. The
offset is capped at three periods, eased out on fresh samples and limited
by the number of remaining points. No control point is removed. A requested
deadline does not bound the real time spent in input guards or OS scheduling.

Inspect `delivery.drag_feedback` for sampled moves, advancing frame observations,
delay and recovery decisions, peak age and peak offset. Advancing observations
are a subset of captured frames. Delay decisions count increases in the bounded offset after reserving endpoint recovery time. They do not measure extra wall time or sleeps.
Use the recorded down/up and waypoint timestamps to verify actual delivery.

For a source-to-source gap, add the preceding frame age at publication,
the time from publication to the next wait, and the signed interval from
that wait to the next source timestamp. The last component can be negative
for buffered frames. Source validation includes checks on both sides of
capture. Publication validation is a separate cost. Both can overlap the
clock intervals above. Compare the previous and current costs separately,
and retain null for missing measurements. An ETW region update is a proxy
for submitted drawing and cannot prove completion of a sculpt operation.

## Source cadence and screenshot timing

Use `viewport_timing.py --fps 30 --bitmap-scale 2` with the recorded
manifest, ETW trace, ROI and time origin when the host bitmap is known to
be half the physical capture dimensions. The scale defaults to one. The
`cadence` section groups consecutive positions in the projected bitmap
for analysis only. It retains revisits and never modifies a replay.

Compare the count of region updates and samples over exactly the same
held intervals. Each clock gap of at least 1.5 requested periods counts
updates in (previous, current]. A wait of half a period or more can coexist
with multiple updates in the same interval. No one-to-one attribution of
those paints to a frame is possible without a matching compositor event.
Sequence gaps at the recorder are a separate measure of delivery loss.
A source-sample interval excludes the first and last partial intervals
between a button event and its nearest in-gesture sample.

An old WGC surface that already missed three periods (at least 100 ms)
can request a fresh subscription without another grace delay. The usual
source time, live eligibility, identity and interruption checks still apply.
Exact RGBA screenshots with 256 KiB to 16 MiB of raw pixels use a bounded
whole-image PNG encode. Compare `live_snapshot_timing_us.png` separately
for byte reuse and fresh encoding, and report end-to-end request time
including transport. The isolated CPU benchmark excludes these other costs.
