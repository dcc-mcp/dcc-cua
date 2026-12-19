# ADR 0036 — Low-latency decisions from continuous window capture

## Context

The [Skydive overview](https://openai.com/index/meet-skydive/) describes
continuing to observe while an action runs. DCC-CUA already has a persistent
producer per exact window. It can use that concurrency within the existing
PID, HWND, task, session and authorization boundaries. This design keeps the
MCP request/response interface and its 1–30 FPS producer. It introduces no
desktop feed, microphone capture, network service or model dependency.

## Decision

1. The Windows capture worker subscribes to
   [FrameArrived](https://learn.microsoft.com/en-us/uwp/api/windows.graphics.capture.direct3d11captureframepool.createfreethreaded)
   before capture starts. The callback posts a single coalescing notification.
   The owner drains to the latest frame under a single deadline, including
   arrivals during publication validation. On silence it checks for stop, interrupt and validation
   work every 25 ms without polling the GPU. A control yield keeps the session
   alive and consumes no frame sequence. Native operations already in progress
   may take longer than that interval. On a silent window, a pending decision
   requests one new subscription after two frame periods or 75 ms, whichever
   is longer. After input, the normal grace period is 12 ms. A WGC source
   already quiet for three periods and at least 100 ms skips that grace
   period. The request is cancelled when a frame arrives or the consumer
   leaves. The same WGC item and device deliver a real new frame.
2. Copy the mapped BGRA rows directly into the shared immutable allocation.
   Skip GPU row padding. The single-shot API retains its owned vector.
   Showcase and snapshot consumers share the live pixels. Only a selected
   decision image incurs PNG preparation. Bounded resizing samples one row
   at a time with the existing integer coordinate mapping. Cache reuse checks
   exact BGRA bytes and dimensions. The visual-servo digest follows the output
   pixels and is never sufficient to reuse an image. The source frame and
   proof always belong to the new sequence.
3. A completed action records the current stream sequence and a monotonic
   time boundary. A decision can use a prefetched frame only when both are
   newer. The initial prefetch window is one requested frame period. Its
   cutoff stays fixed while waiting so slow sources can still deliver.
   WGC uses the earliest possible compositor time, including calibration
   uncertainty. Other sources use capture start as a conservative bound.
   A suspension invalidates the completion fence. Safe resume sets a new
   boundary. Source replacement, pause, stop and final native revalidation
   still guard publication. A fresh image alone cannot prove an action's effect.
4. An explicit Windows `pixels_only` live start enables physical snapshots
   within the caller's dimension limit. The source rectangle, verified Win32
   and DWM bounds, DPI, instance and resolved WGC geometry follow the pixels
   through normal input validation. A resize beyond the limit during selection
   returns a stale observation. Diagnostic and already oversized snapshots use
   the existing independent capture path and fence earlier prefetched frames.
   Prepared recording pixels remain ineligible for input.
5. Native recording validation uses a one-request acknowledgement signal.
   The absolute deadline, stop and cancellation checks still apply when the
   reply is consumed. The separate `native_live_frames_v1` shared-texture
   transport remains unsupported. Its in-memory conformance model runs only
   in tests. BGRA8 uses [DXGI format 87](https://learn.microsoft.com/en-us/windows/win32/api/dxgiformat/ne-dxgiformat-dxgi_format).

The exact-HWND publication guard revalidates its execution fence before
and after reading immutable compositor pixels. An owned exclusion lease
remains alive while its visibility proof runs. Desktop crops still need a
physical exclusion guard.

## Latency isolation

The metadata worker reads only the bound window. The capture owner checks
its own desktop concurrently and waits at most the remaining native
publication budget for the reply. A timeout retires that stream. A late
reply cannot become evidence for another frame. A native call already in
progress can outlive its receiver.

The recorder takes a shared frame reference and releases the source read
lock before updating its downstream subscription. Snapshot readers compare
pixels and copy PNG bytes outside the cache lock. A completed encoder may
advance the change baseline but may never move it to an older sequence.
These rules keep recording, observation and action independent while
preserving the original identity, authorization and freshness checks.

## Measurement

Each live snapshot exposes `capture_provenance.live_snapshot_timing_us`.
These are consecutive monotonic wall-clock intervals in microseconds.

| Field | Work included |
| --- | --- |
| `preflight` | Initial target checks and freshness boundaries |
| `frame_wait_and_gates` | Desktop availability checks and selection of an eligible frame |
| `png` | Blocking-worker scheduling, resize and encode or source PNG reuse |
| `publication` | Post-encode gates, native validation and provenance assembly through the final eligibility check |

`live_png_reused` identifies a validated same-size PNG supplied by the driver.
`frame_age_ms` includes time before the request. Transport, model inference and
application response are outside these intervals.
