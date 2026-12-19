# Window recording with DCC-CUA and StageCut

DCC-CUA owns the exact application window, permission, source clock and input.
StageCut can consume verified captures offline. Existing native MP4 recording
works without StageCut. Never point StageCut at the desktop or switch capture
providers when a DCC-CUA call is denied.

For scoped Windows key, mouse and wheel playback, see the [native input timeline](native-input-timeline.md).

## One-step recording

Run from the project root. Pick a new directory and the exact, previously
authorized target. The helper does not activate the window, click anything,
collect audio or read global input. Report the binding before the capture.
Use an already inspected, modal-free DCC scene with a live viewport.

Set `$runtimeVersion` to the verified version of the selected executable.

```powershell
python scripts/cua_record_window.py --runtime $cua --version $runtimeVersion --pid $appPid --hwnd $window --label "Tree preview" --seconds 6 --out $nativeTake
python scripts/cua_record_window.py --runtime $cua --version $runtimeVersion --pid $appPid --hwnd $window --label "Tree preview" --seconds 6 --out $otherTake --stagecut $stagecut --sha256 $trustedDigest --fps 30
```

Each invocation records a distinct take. The first requires only DCC-CUA,
DCC-MCP, Pillow and psutil. To convert the same take later, use the offline
importer below and pass the folder containing `showcase.mp4`. If StageCut
is unavailable, the completed native recording remains available. No
fallback captures another screen or repeats a dismissed authorization.

## Import the original without transcoding

With a StageCut build that provides `import-cua`, pass `--project` to the
one-step recorder alongside `--stagecut` and `--sha256`. This creates
`stagecut-project.json` beside the take, referencing the original MP4.
No FFmpeg executable or intermediate PNG sequence is needed for direct import.
Keep the video folder with the screenplay. Unsupported imports fail without
opening another capture. The original capture remains available.

For an existing take, select the output type by filename. Use the actual PID
and handle from this take. A .json output requests direct import. A .mp4 output
uses the timestamped conversion path for older StageCut builds and CFR delivery.

```powershell
python scripts/cua_stagecut.py $nativeFolder --pid $appPid --hwnd $window --stagecut $stagecut --sha256 $trustedDigest --output $freshProjectJson
```

The direct importer requires the same verified frame count, segment count,
duration and original video SHA-256 in StageCut's receipt. It checks the selected
media path before publishing the project. The original video stays unchanged.

## Native build performance

The example builder `scripts/cua_capture_build.py` runs inside the source tree.
Choose a separate Cargo output directory. The regular Cargo build still supports
a portable fallback. The helper detects silent assembly fallback in x64 builds
and verifies the actual OpenH264 native objects referenced by Cargo. Pass an
existing NASM executable. A previous portable cache can retain an unaccelerated
build. Use a fresh output path in that case. ARM64 uses the native build path
and does not need x86 NASM.

```powershell
python scripts/cua_capture_build.py --target-dir $buildDir --nasm $nasm
```

For local profiling add `--profile dev`. The same object checks run on the
debug binary. Keep the returned build receipt with each take. A fast recorder
can still be limited by an idle source, an occluded window or a busy encoder.
The MP4 nominal FPS alone does not measure delivery.

The encoder uses buffer-based rate control and keeps admitted samples during
large viewport changes. Output bitrate can vary. The bounded queue and file
size limits remain in effect. The final manifest records
`capture_provenance.frame_delivery.missing_source_sequences` between
encoder inputs within each uninterrupted range and
`empty_encoder_samples` for inputs with no encoded payload. Neither
counter detects a compositor that never supplied a frame. Compare actual
capture timestamps with the physical button-down and button-up times and
inspect the pixels for visible motion. Check the scan layer separately.

The encoder converts verified BGRA sources to I420 using cached sample columns
and reusable planes. One row pair is converted at a time.
Neither the admission fence nor the cancellation and evidence rules change.

## Windows native recorder

Start a `pixels_only` window task with the exact PID and HWND, `allow_recording`
and the three recording methods. Keep one MCP connection for its lifetime.
Prefer the live window source. Inspect a current window snapshot before capture,
start the silent recorder with empty parameters, check state and stop it before
closing the task. Keep each new take in a separate output directory. Keep the
original `showcase.mp4`, `showcase.capture.jsonl` and `showcase.manifest.json`
together.

### Measuring high-load viewport capture

For repeated Windows viewport checks during recording, request both live and recording methods on the same authorized task. After workspace preflight and a fresh exact-window snapshot, start live observation at 30 fps with a maximum dimension covering the physical window (up to 4096), then start recording with empty parameters. Verify active status and the live frame sequence in each snapshot. End recording before stopping the live source. Do not substitute a cached observation ID or bypass a failed visibility or foreground check.

Use `python scripts/measure_wgc_input.py <showcase.manifest.json>` to verify
the finalized frame and input sidecars and inspect each gesture. Compare
`intervals.gaps_at_least_100ms` only with runs using the same millisecond
and gesture-boundary convention. `compositor_gaps_at_least_100ms` counts
only exact internal clock differences. An empty source interval is a single
boundary gap, and no frame is synthesized for it.

On supported Windows hardware, live captures use a private D3D11 completion
event as a wake hint. Only a successful Map permits readback. The
`gpu_event_wait_us` measurement is included in `gpu_copy_map_us`.
The optional `pool_stats` describes the frame pool before publication,
including superseded samples and frames discovered by a timeout probe.
These are distinct from recorder-ingress sequence gaps. Older recordings
without instrumentation have unknown event counts.

The optional offline bridge requires Python 3.11+, ffprobe, ffmpeg, StageCut
with encode-capture and its matching FFmpeg shared libraries. Use a trusted
runtime SHA-256 from the local release or its issuer. The bridge checks the
frame evidence hash, matching PID, window handle and process creation identity,
continuous sample mapping and clock, silent video and actual decoded PTS.
It presently accepts one finalized WGC segment without pauses. A different
size, mixed targets, extra audio stream, missing frame, pause or stale sequence
is a validation failure. Keep the source and review the cause before continuing.

```powershell
python scripts/cua_stagecut.py $nativeFolder --pid $appPid --hwnd $window
python scripts/cua_stagecut.py $nativeFolder --pid $appPid --hwnd $window --stagecut $stagecut --sha256 $trustedDigest --fps 30 --output $newVideo
```

The conversion reconstructs a sequence of decoded frames, preserving the
capture-side epoch for every admitted sample. It calls only StageCut
`encode-capture`, then checks the emitted frame count and duration. The
exported MP4 and its JSON have the same stem. A fixed output rate uses the
last observed frame at each tick. Report the original counts and elapsed time
separately from the export rate. Keep action timestamps and actual host
readbacks beside the clips. Never infer a pointer or click from a typed event.

## Explicit PNG sequence on Windows or macOS

For a short sequence of window snapshots, use a new authorized task on an
even-sized application content area. Report the exact PID and HWND on Windows
or CGWindowID on macOS and the runtime version before the first observation.
This mode saves the original window PNGs. It requires Pillow, psutil and
`dccmcp`. On Mac it checks the runtime signature and arm64/x86_64 architecture,
native generation, point-to-pixel scale and process start identity. The
OS may require Screen Recording permission for the selected runtime.

```shell
python scripts/cua_timed_frames.py --runtime "$CUA" --version "$VERSION" --pid "$APP_PID" --window-id "$WINDOW_ID" --label "Tree preview" --out "$NEW_FOLDER" --frames 12
"$STAGECUT" encode-capture "$NEW_FOLDER/manifest.json" --fps 30 -o "$NEW_FOLDER/preview.mp4" --json
```

The timestamps here are the measured client PNG-ready times anchored to an
epoch clock. Native compositor times and engine frame rates cannot be inferred
from this sequence. An interrupted task leaves no completed manifest. Existing
directories and odd dimensions are refused. The native Windows recorder is
recommended for motion. The optional macOS path still needs a physical Mac run.
