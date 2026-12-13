# In-process Qt capture boundary

This implements the blank-frame quality gate and constructor-owned
in-process Qt capture hook API for [capture issue 391](https://github.com/dcc-mcp/dcc-cua/issues/391).

## Implemented components

1. **Blank-frame quality gate (`dcc_cua_core::capture_diagnostics`, `contracts`)**:
   - All exact-window BGRA preparation paths (`prepare_exact_frame`,
     `prepare_exact_visible_frame`, `prepare_exact_frame_with_mode`) and
     `in_process_qt` completions run `dcc_cua_protocol::frame_quality::assess_bgra`
     before PNG publication.
   - Uniform frames fail closed with `ComputerUseErrorCode::BlankCapture`
     (`"blank_capture"` on the Host wire), attach `FrameAssessment::BlankCapture`
     (attempted mode + mean/stddev/entropy statistics), and never mint an
     observation ID, accessibility state ID, or input token.
2. **Constructor-owned in-process Qt hook API (`dcc_cua_core::in_process_qt`)**:
   - `InProcessQtRegistry` + `InProcessQtHookHandle` provide `register_capture_hook`,
     `run_on_document_load`, `notify_document_load`, bounded queue enforcement
     (`InProcessQtQueuePolicy`), widget path & duplicate-`object_name`
     disambiguation (`WidgetUnavailable` / `AmbiguousWidget`), document-generation
     invalidation, and deterministic RAII teardown on drop/unregister/disconnect
     without writing `456.py`/`123.py` startup scripts.
3. **Host IPC & discovery (`dcc_cua_host::in_process_qt`)**:
   - Registers `in_process_qt_capture_v1` in `HOST_CAPABILITIES` and exposes live
     per-target probes via `in_process_qt_capabilities`, `open_session`, and
     `get_window_state` (`supported` remains `false` when no live hook is active).
   - Routes `snapshot` requests with `capture_mode: "in_process_qt"` and explicit
     `widget` selector (`widget_path` / `object_name`) through the bounded adapter
     command queue (`register_in_process_qt_hook`, `update_in_process_qt_state`,
     `in_process_qt_next`, `complete_in_process_qt`, `unregister_in_process_qt_hook`).

## Ownership

A DCC adapter must own its Qt objects and document lifecycle. The external CUA
Host cannot implement `QWidget.grab()` by injecting a startup file or evaluating
caller-supplied Python. The adapter's existing main-thread dispatcher is the
appropriate execution port; the existing Qt inspector supplies widget discovery.
Keep host-side capture inside that process and route it through project UI Control.

The next adapter integration needs a constructor-owned registration containing:

- the connection/task owner, exact host process birth and native root window;
- one exact widget identity, with ambiguous object names rejected;
- an adapter-owned document generation and ready/not-ready state;
- a bounded queue with explicit full, expired and disconnected outcomes;
- a host lifecycle callback that removes the registration, pending commands and
  document-load callback at task end or disconnect.

The caller selects an advertised mode and discovered widget, never a script,
startup-file path, arbitrary callback or different PID. An adapter that cannot
provide its GUI-thread and teardown guarantees must advertise this mode as
unsupported. Disconnecting the desktop does not grant new authority.

The shared `dcc_cua_protocol::in_process_qt` module now defines the adapter
boundary for this exchange. It validates the connection, task, process,
window, document-generation and widget-generation binding, carries the
bounded queue policy, requires `ready` capability state before a capture
request, and validates that command status, frame assessment and failure value
remain coherent. It also provides typed readiness, command status and failure
values. These types make the adapter contract explicit without treating a
declaration as proof that a live DCC adapter has installed the hook.

Core capability discovery is tracked separately in
[core issue 2867](https://github.com/dcc-mcp/dcc-mcp-core/issues/2867). A schema
enum is not evidence that any live adapter implements that mode. Supported
declarations must remain tied to the connected host and its actual probe result.

## Shared frame quality contract

`dcc_cua_protocol::frame_quality` defines a pure assessment of complete, tightly
packed BGRA bytes. It performs no UI operation and retains no pixels. Native
and future adapter ports can use the same vocabulary after their ownership,
freshness, geometry and lifecycle checks.

The assessment records dimensions, pixel count, per-channel RGB mean and
population standard deviation in thousandths, and per-channel Shannon entropy
in thousandths of a bit. Histograms and alpha/high-byte data are not exposed.
BI_RGB's fourth byte does not establish content and is ignored.

The initial blank threshold is exact uniformity in all three RGB channels.
This catches uniform black, white and colored frames without inventing a
near-blank heuristic. Classification uses occupied histogram bins, not rounded
statistics; sparse differences cannot disappear through rounding. A deliberately
solid widget is reported as `blank_capture` even if it was intentionally painted.
Conversely, `informative` means only nonuniform RGB pixels, never that the right
widget, graph or scene was captured. Input authority still requires the owning
runtime's independent evidence checks.

Blank outcomes retain the attempted capture mode and numeric statistics.
Zero dimensions, incomplete/extra bytes and buffers above the existing binary
transport ceiling are typed data failures, not valid frames. Backends must remove
row padding before assessment; no successful crop or implicit repair is inferred.

The module is now wired into exact-window capture publication and `in_process_qt`
completions, failing closed on uniform frames with `blank_capture`, retaining the
attempted mode and numeric statistics, and never minting observation/input tokens.

## Verification status

- Unit and Host IPC tests validate blank-frame rejection, ambiguous widget
  rejection, document-generation invalidation, bounded queue overflow, readiness
  timeout, and RAII teardown.
- Live `PySide6` widget verification (`mayapy.exe`) verified non-uniform
  `QWidget.grab()` capture (`800x500` HiDPI PNG, non-zero stddev), uniform blank
  widget rejection (`blank_capture`), missing/destroyed/ambiguous widget errors,
  document generation bump, queue overflow (`max_depth=1`), readiness timeout,
  and disconnect cleanup with zero startup-file residue. Disconnected Windows
  RDP session acceptance itself must still be validated in a detached RDP session.
