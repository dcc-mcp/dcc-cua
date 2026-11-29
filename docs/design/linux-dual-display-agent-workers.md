# Independent Linux Blender workers

Each worker owns a native Blender process, an X11 display, a document, and one
MCP connection per measured phase. The coordinator queues work FIFO for each
display. Independent display queues can run concurrently. Agents sharing a
desktop share its foreground and pointer.

![Native pointer operations on two separate X11 displays](../showcase/linux-dual-display/two-worker-pointers.gif)

The linked visual is an earlier native pointer excerpt with fixed viewport
crops and original-speed playback. Its recording is independent of the
integer-distance benchmark below. The media note records its scope and timing.
[Play MP4](../showcase/linux-dual-display/two-worker-pointers.mp4) ·
[Media QA](../showcase/linux-dual-display/README.md) ·
[Native measurement receipt](linux-dual-display-measurements.json)

## Parallel planning in one scene

A separate native experiment used three planner processes to prepare
components A010, A011 and A026. One foreground connection delivered stock
Blender Add Cube, numeric transforms and bevel sequentially into one scene.
The run completed in 10.815 seconds including readbacks. Independent reopening
confirmed each component's bounds and its 24 vertices and 26 faces.

That result covers parallel planning with serialized native input. The
dual-display benchmark covers concurrent input on two independent desktops.
Neither measurement establishes simultaneous native edits to one scene.

## Reproduce

Use Linux with Python 3, Xvfb, xauth, Openbox, wmctrl, a built DCC-CUA CLI, and
Blender. The existing Blender workflow downloads and verifies the pinned
Blender archive and invokes this benchmark on Linux.

```sh
cargo build --release --locked -p dcc-cua-cli
python -B scripts/blender_dual_display.py \
  --binary target/release/dcc-cua \
  --blender /path/to/blender \
  --output /tmp/dual-display-result.json
```

Use a new output filename for each attempt. `--keep-root` retains private
failure diagnostics. `--confirmation-file /tmp/new-confirmation` pauses after
printing both exact bindings. Creating that file allows the first observation
and input to proceed.

Xvfb allocates two free display numbers. The benchmark creates private
Xauthority files and retains every launched process for cleanup, including
startup failures. Window discovery reads PID metadata. Every UI observation
and action goes through the project-owned DCC-CUA route.

Each binding contains `provider`, runtime version, PID, native window handle,
and display. An identical X11 window ID on two displays identifies different
windows. Each worker opens its own scoped connection and checks the returned
identity before observing or entering input.

## Native acceptance

The schedule is serial, parallel, parallel, serial on two separate displays.
The serial rounds provide ordering controls on those same displays. A unit
test independently checks shared-display FIFO dispatch. A native shared-display
run is outside this fixture's measured coverage.

Every round adds three named planes per worker using stock native shortcuts,
extrudes them to heights 1 and 2, moves their centers to X positions 3, 6 and 9,
and saves. Integer distances keep the recipe independent of decimal-key work.
A read-only application fence confirms the full inventory after every batch.
After four rounds each scene contains twelve meshes with eight vertices and
six faces each.

A read-only modal observer records real native pointer down, held motion, and
up events, with monotonic timestamps. An F4 shortcut finishes the observer and
an F7 shortcut clears the selection. Each worker then uses Blender's native
box selection, duplicates four meshes and moves them by three units in Z.
Independent fresh Blender background processes reopen the baseline and final
files. They verify topology, world bounds, all unchanged originals, the four
copies and their world-space delta. A nonzero reopen exit or missing receipt
fails the run.

## Timing and evidence

The JSON separates application startup, connection setup, the action window,
connection cleanup and independent reopening. Per-worker intervals and their
intersection are computed on the same Linux monotonic clock. Native held
pointer overlap comes from Blender's received down/up events. Action round
trips include post-action observation and readback time.

Each connection exports `dcc_cua_metrics` once before closing when available.
Counters distinguish planned key-sequence calls, confirmed chord count,
standalone snapshots, reused post-observations and tool-internal images.
Images returned to a planner and host-model usage are separate fields. This
scripted fixture has no host-model usage measurement.

Only sanitized receipts and reviewed viewport excerpts belong in public
artifacts. The disposable diagnostics contain local paths, cookies and native
screenshots and must remain private. Windows and macOS retain the repository's
existing real Blender acceptance checks. This additional native benchmark
runs on Linux.
