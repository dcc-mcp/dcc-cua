# dcc-cua agent plugin

## Automation model

The packaged `dcc-cua mcp-server` treats the connected Agent Host as the user
authorization boundary. Codex, DSH, Claude, Cursor, WorkBuddy, CodeBuddy, and
other hosts apply their own sandbox, tool approval, and permission policy before
calling DCC-CUA. The runtime does not repeat that decision with an authorization
card, Windows Hello/PIN, a physical-key sequence, or another prompt.

The MCP surface is intentionally small:

- `start_task` declares one exact PID/HWND or a closed DCC-CUA-owned browser
  launch plus bounded Host methods, final action scopes, browser origins, and
  expiry. It creates the internal lease, opens the session, and returns
  provider, runtime version, PID, and HWND in one call.
- `dcc_cua_task_call` performs one method inside that retained task scope.
- `task_status` reads lifecycle state.
- `stop_task` closes the session and revokes its internal lease.
- `dcc_cua_metrics` reads connection-scoped latency, message-size, token and
  observation-reuse counters.
- `dcc_cua_record_model_usage` records exact model input and output token
  counts supplied by the Agent Host.
- `dcc_cua_record_task_outcome` records a completed task's success and measured
  end-to-end elapsed time from either entry.

There are no MCP UI resources or separate prepare, authorize, and start tools.
The internal constructor-owned broker remains process-local so an MCP caller
cannot supply or widen grant IDs, authorization IDs, capabilities, receipts,
targets, methods, action categories, origins, or expiry after `start_task`.
Every call still revalidates the retained scope, target identity, lease expiry,
stop state, fresh-observation fence, and post-action state.

[ADR 0028](adr/0028-delegate-task-authorization-to-agent-hosts.md) records this
boundary. The lower-level signed cross-client receipt API described by
[ADR 0027](adr/0027-cross-client-task-authorization.md) remains available to
custom in-process embeddings, but it is not part of the packaged MCP flow.

## Plugin discovery

This checkout is a standalone Codex-compatible agent plugin. The root manifest
is [.codex-plugin/plugin.json](../.codex-plugin/plugin.json); it exposes the
repository `skills/` directory and local `dcc-cua mcp-server` bridge. The
marketplace package under `plugins/dcc-cua-computer-use` includes the bridge
configuration and the [backpack modeling skill](../plugins/dcc-cua-computer-use/skills/dcc-backpack-modeling/SKILL.md).
The skill resolves its recipes and scripts inside the installed package. The
root `cua-cli` skill points to that same copy in the checkout and release archive.

[`cua-cli`](../skills/cua-cli/SKILL.md) is the default general route for DCC,
browser, form, and independent background UI work. For complex workflows it
automatically selects a bounded decision program, uses an explicit application
gesture adapter when one owns the operation, runs isolated targets in parallel
when the Host advertises that concurrency, serializes shared native focus, and
retains checkpoint evidence for resume. Related steps keep the existing DCC
process and document, distinguish attachment to an existing PID/HWND from a
runtime-created instance, and use the resulting exact binding throughout the
task.

## Installation

Install the matching released `dcc-cua` binary on `PATH`, install or point the
Agent Host at this plugin, then start a new task so the MCP server is
rediscovered:

```powershell
codex plugin marketplace add .
codex plugin add dcc-cua-computer-use@dcc-cua
```

The package contains one executable, `dcc-cua`, for interactive CLI and MCP
commands. The MCP command is `dcc-cua mcp-server`; no wrapper child or separate
background executable is shipped. Protocol, task authorization, EOF cleanup,
diagnostics and exit handling remain in the same shared runtime.

Windows MSVC builds retain the Console PE subsystem and embed
`consoleAllocationPolicy=detached`. Windows 11 24H2 (build 26100) and Windows
Server 2025 or later honor this loader policy before application code starts,
while the Console subsystem retains shell waiting semantics. Older Windows
ignores this policy; those clients must supply `CREATE_NO_WINDOW` when creating
the process. Non-MSVC Windows builds also require that launcher flag. Portable
MCP command/args configuration does not itself set process creation flags.
Support for that flag in every Codex/Agent Host launcher has not been established;
do not advertise universal console-free launch on older systems. See
[Microsoft console policy](https://learn.microsoft.com/en-us/windows/console/console-allocation-policy).

Preserve inherited stdin/stdout/stderr pipes. MCP stdout is JSON-RPC only;
diagnostics remain on stderr. Do not call FreeConsole or attach a console after
startup to conceal a console allocation. A changed plugin entry takes effect
only after normal client rediscovery; it does not close existing connections.

The updater validates and replaces only the canonical `dcc-cua` executable,
retaining its installation lock and recovery bytes on incomplete rollback.
Historical sibling binaries are unowned and are never automatically deleted.
Close affected resident clients before updating on Windows, then reconnect.

The checkout also includes `.claude-plugin/marketplace.json` and a portable
`.mcp.json`. Hosts without Codex plugin support may launch `dcc-cua mcp-server`
directly through their native MCP configuration.

After installation, confirm that `tools/list` exposes `start_task`,
`task_status`, `stop_task`, `dcc_cua_task_call`, `dcc_cua_metrics`,
`dcc_cua_record_model_usage` and `dcc_cua_record_task_outcome`. Instrumented builds also advertise the
read-only `dcc-cua://connection/current` and `dcc-cua://connection/metrics`
resources. Both report only the caller's current connection. They do not grant
task authority or list other clients. Use `dcc-cua connections` for the local
bounded diagnostic registry; older resident bridges have no records. See
[MCP connection diagnostics](design/mcp-connection-diagnostics.md) for the
schema and attribution limits. A stale authorization tool or card means an
older runtime/plugin is still loaded; reconnect after upgrading.

## Performance and token diagnostics

Call `dcc_cua_metrics` after a scenario, or read
`dcc-cua://connection/metrics`, to obtain one JSON report for the current MCP
connection. The report includes transport and tool latency totals and maxima,
UTF-8 message bytes, standalone snapshots, post-action snapshots, and the
number of actions that consumed a returned `post_snapshot` directly. A
`capture_after: true` response with `observation_required: false` is the next
observation and should be passed to the next action without another `snapshot`.

Protocol token fields are estimates using `ceil(UTF-8 bytes / 4)`. Exact model
usage is outside the DCC-CUA process. An Agent Host can report it without an
extra tool round trip by sending this notification on the same connection:

```json
{"jsonrpc":"2.0","method":"notifications/dcc-cua/model_usage","params":{"input_tokens":1200,"output_tokens":180,"cached_input_tokens":900,"model_elapsed_ms":1480}}
```

Send one usage delta per model call on the connection. The same usage object
may be attached under `params._meta.dcc-cua.model_usage` (the legacy
top-level `_meta` also works). `model_tokens.available` indicates whether the
host reported usage. `cached_input_fraction` divides cached tokens by input
tokens for calls with cache measurements. `cache_hit_rate` is the fraction
of those calls reporting at least one cached token. Optional `model_elapsed_ms` is the
host's elapsed time waiting for a model call, including streaming.

`transport.output_image_base64_bytes_total` counts the Base64 data strings in
native MCP image blocks on stdout. `output_other_bytes_total` covers all other
encoded JSONL bytes, including accessibility trees, metadata and framing.
These two fields sum to `output_bytes_total`. Image tokenization happens at the
model provider.

### Code workers and image delivery

After installing a runtime that advertises `response_projection` in the
`dcc_cua_task_call` schema, a code worker can request a receipt with the full
structured observation and omit native image blocks for calls whose effects it
verifies through application facts. Keep the field outside native `params`.

```json
{
  "task_id": "<current task>",
  "method": "snapshot",
  "params": {},
  "response_projection": "structured_only"
}
```

The same option applies to `execute_action`, including `capture_after: true`.
Reuse its exact `post_snapshot.observation_id` for the next action on the same
bound task. Every advertised attachment is validated before projection.
Internal capture, visibility checks, the indicator, task authorization and
input guards still execute. Unsupported methods, invalid values and placement
inside `params` fail before dispatch. An action's unknown or in-flight outcome
still requires positive application evidence before any retry.

The default `full` response carries MCP native `type="image"` blocks with
Base64 data and a MIME type. Use those images for visual decisions. A local
path or resource can defer image delivery only when the consuming Agent Host
has a resolver that can read it and supply the image to its visual consumer.
The existing CLI `host-jsonl --output-dir` route can write image attachments
for such local readers. A bare path in a tool response does not provide pixels
to a model. `structured_only` adds no image-reference route.

Reconnect the MCP server after upgrading and inspect `tools/list` before using
this field. Compare `dcc_cua_metrics` with received UTF-8 JSONL byte counts.
The three-platform Blender workflow publishes `blender-projection-full.json`,
`blender-projection-structured.json` and their comparison, including independent
scene readbacks and snapshot counts. These measurements cover MCP output.
Host binary transport and model-token savings require separate measurements.

For native buttons, request `accessibility_snapshot` with bounded `max_nodes`
and `max_depth`. Clients that consume `structuredContent` can set
`compact_text: true` alongside `method` in `dcc_cua_task_call` to send the
full tree once. The structured observation and element references remain
available for the next action.

After verifying the scenario postcondition, the host can send one outcome
per attempt. Measure from the start of the agent task through verification,
including model calls, tool execution and waits. Include failures in the same
measurement. A task can span multiple `start_task` leases. Send its outcome
once on the reporting connection.

```json
{"jsonrpc":"2.0","method":"notifications/dcc-cua/task_outcome","params":{"success":true,"elapsed_ms":4210}}
```

`agent_tasks` reports the sample count, successes, success rate and total
wall time. The rate is null until the host supplies an outcome.
For a local Codex Host that retains rollout events, run
`python scripts/codex_turn_metrics.py <rollout.jsonl> <turn_id>` to read the
completed turn duration, time to first token, usage deltas and MCP method
maxima. The reader emits counters only. A completed turn can contain multiple
scenarios. Use their independent postconditions for outcome reporting.
The server keeps only bounded aggregate counters
and does not copy prompts, responses, request IDs, paths, coordinates, pixels,
or model names into the report. Passing `include_metrics: true` to
`dcc_cua_task_call` adds the current report and that call's elapsed time under
the result `_meta.dcc-cua.performance` field. It is disabled by default so a
debug payload cannot inflate normal model messages.

Before the first observation or input, report the `provider=dcc-cua`, runtime
version, exact PID, and exact HWND returned by `start_task`. Use one persistent
task for the exact target, take fresh observations, verify every mutation, and
call `stop_task` on success, failure, interruption, or abandonment.

Start with a passive `snapshot`; capture does not require foreground activation.
In an explicitly granted semantic task, supported Windows UIA `click`, `toggle`,
`set_text` and `set_value` operations may use `delivery_mode: "background"` on
fresh same-task UIA elements. Supply the latest `observation_id` and
`accessibility_state_id`, and verify the actual post-action state. A generic
semantic action, `type`, `double_click`, coordinates or keyboard input does not
inherit this UIA capability. Physical input retains its separate foreground,
visibility and authorization checks. A refused activation does not authorize
switching task modes to bypass the refusal.

Windows WebView2 descendants are supported only by the semantic UIA path. The
runtime revalidates that the target's UIA ancestry reaches the exact selected
window, the foreign renderer is `msedgewebview2.exe`, and its native HWND is a
visible descendant rooted under that same window. The element fence also binds
the observed process ID and native HWND. Detached or reparented windows,
unrelated processes, unowned overlays, offscreen elements, invalid bounds, and
coordinate-based fallback remain refused.

If the requested operation requires restoring the exact PID/HWND target,
declare `change_window_state` in `start_task.allowed_methods` and call it
through the same task. A maximized window does not require restoration merely
to observe it or use a supported UIA control:

```json
{
  "task_id": "<task_id returned by start_task>",
  "method": "change_window_state",
  "params": {"operation": "restore_activate"}
}
```

Take a fresh observation after restoring. This operation restores only the
bound window, clears both minimized and maximized state, and verifies its
native instance and foreground state. A minimized window that returns to its
previous maximized state is normalized in a second bounded restore stage.
`get_window_state` reports the native `maximized` fact. Restore a maximized
target before `set_window_frame`, then read fresh native window state; an outer
frame match alone cannot confirm that a maximized client resized. The MCP bridge
returns `frame_recovery` when a pixels-only state read cannot mint a frame token
because the target is minimized or maximized. Its `next_call` keeps the current
task and requests `restore_activate` only when that task already grants
`change_window_state` without a dismiss-menu-only scope. Otherwise it reports
the missing method or the blocking `dismiss_menu` action scope and that a new
task is needed. Omit `dismiss_menu` from a recovery task; it never restores implicitly.
After a confirmed restore, read fresh window state before moving the frame.
The MCP bridge
also accepts `activate`, which does not restore a minimized window; it rejects
`close` and other window state operations. An unavailable interactive desktop
still blocks activation and input. Repair that environment before retrying.

## Explicit pixels-only observation

`observation_mode` defaults to `semantic`. To observe an exact native window
without starting UIA, explicitly select `pixels_only` on the `window` surface:

```json
{
  "application_label": "Exact native window",
  "target_process_id": 1234,
  "target_window_handle": 5678,
  "surface": "window",
  "observation_mode": "pixels_only",
  "allowed_methods": ["snapshot", "get_window_state", "minimize_window"],
  "allowed_actions": [{
    "action": "minimize_window",
    "input_kind": "window_state",
    "secret_input": false,
    "authorization_category": "window_state"
  }]
}
```

After reporting the returned provider/runtime/PID/HWND, call `snapshot` with
`params: {}`. Exact-window capture proof, geometry, DPI, visibility, occlusion,
and native instance checks still apply. A minimized or unproven capture fails;
window metadata cannot substitute for a screenshot. A successful pixel snapshot
returns a formal `observation_id`, `accessibility_available=false`, and no
`accessibility_state_id` or semantic element authorization.

On Windows, independently verified window-content captures remain readable in
the background, including when another window covers the target. A desktop-crop
fallback may publish a partially visible target: every proven overlapping root
rectangle is filled with opaque black, and provenance reports
`capture_mode: "redacted_desktop_crop"` plus `visibility.redacted_rectangles`
in physical desktop coordinates. Unknown occlusion geometry, changing masks,
and a fully covered desktop crop still refuse publication. These masks exclude
foreign-window pixels; they do not reconstruct the covered target content.

Pixel tasks permit observation, native state reads, the explicit minimize
operation, and these explicitly scoped foreground raw actions: `click`,
`double_click`, `right_click`, `toggle`, `drag`, `keypress`, `keyboard_shortcut`, `type`,
and `type_chars`. To use them, include `execute_action` in `allowed_methods` and
grant each required action with `input_kind: "raw_input"`, `secret_input: false`,
and `authorization_category: "raw_input"`. The Host derives raw-input permission
from those trusted scopes; granting the method alone cannot enable input.

Each action must carry the latest pixel `observation_id`. Omit
`accessibility_state_id`, semantic element indices/tokens, secret handles, and
`input_backend_id`. Only omitted or `foreground` delivery is accepted. The
captured process/window instance, native bounds, DPI, foreground window, and
occlusion proof are checked again at every physical input boundary. A failed
check refuses dispatch or reports a partial dispatch; it does not activate the
window or fall back to another backend. Any attempted action consumes the old
observation. With `capture_after: true`, the post-action observation uses the
same pixel route and cannot mint semantic element authorization. A failed post
snapshot requires a fresh observation before another action. When an action
requests `capture_after: true`, the returned `post_snapshot` is the next
observation. Reuse its observation id directly and skip another `snapshot`
call while `observation_required` is false.

The native worker holds the owning banner suppression and the existing
acknowledged exclusion of only its configured, process-local registered cursor
through input cleanup and the final postcheck. Input never requests capture's
global overlay exclusion: peer presenters and foreign or unregistered cursor
windows remain visible to the native fence.
Acquisition failure sends no input. Foreign or unregistered windows remain
subject to the unchanged native visibility and hit-test rules.

Pointer actions additionally require an unredacted point in that observation
and a fresh native hit test on the exact target or its child. Other parts of the
window may be covered. Keyboard and text actions retain the complete visibility
requirement. A readable background capture alone never authorizes foreground
input or click-through to another window.

Windows pixel `drag` accepts a bounded screenshot-local `path` with at least
two points and an optional `button` (`left`, `middle`, or `right`;
default `left`). Use multiple points for one continuous pen or brush stroke.
With two points, `duration_ms` is 1–10000 (default 160) and `steps` is
1–200 (default 20). Sampled multi-point paths send their points directly and
omit `steps`. Do not supply x/y,
modifiers, keys, text, semantic selectors, or backend overrides. The complete
submitted path must be observed and unredacted; every sampled point is
natively preflighted before input and checked again before movement. Target
identity, physical bounds, DPI, foreground and visibility remain fenced while
the button is held. Failure or interruption releases only this operation's
inserted button-down, once; it never resumes a failed drag. Delivery still needs
a fresh snapshot or typed application-state readback to prove the intended move.

For example, the `params` of a granted `execute_action` call can be:

```json
{"observation_id":"<latest>","capture_after":true,"action":{"action":"drag","input_kind":"raw_input","intent":"ordinary_edit","delivery_mode":"foreground","path":[{"x":100,"y":200},{"x":140,"y":215},{"x":190,"y":225},{"x":260,"y":240}],"duration_ms":180}}
```

Semantic selectors, browser/clipboard input, secret input, wheel, move,
and recording are outside this pixel contract. It retains the existing
separately authorized `change_window_state` activate/restore route; pixel startup,
snapshots, and raw input never implicitly activate a window.

Pixels-only `get_window_state` and typed `foreground_activation_refused`
responses include `interaction_recovery` when the exact native target can be
verified. This separates method permission from readiness: an authorized
`snapshot` may be attempted without foreground activation, but must still pass
fresh exact-window capture proof. `foreground=true` alone never certifies input
readiness; the latest observation, identity, visibility, grants, stop state and
action confirmation still apply at dispatch.

`interaction_recovery.input.background_delivery_supported` is always false for
this closed pixel route. Preserved native `background_delivery_viable` and
`suggested_delivery_mode` diagnostics describe lower-level possibilities, not
permission or support for background `execute_action` in this bridge. The
recovery projection never grants a missing method or action scope. In particular,
menu-dismissal-only scope cannot authorize foreground activation.
Native state reads do not track activation history: `status=history_unknown`
and `prior_refusal_overridden=false` never clear an earlier refusal or authorize
another activation attempt. Assess a separately authorized handoff explicitly.

For a verified refusal, follow `activation.next_step=diagnose_native_refusal`:
retain the native activation diagnostics, continue independent authorized
observations if useful, and stop the input chain. Do not blindly retry activation,
send input to the current foreign foreground window, or repeatedly ask the user
to switch windows. Repair the native/Agent Host handoff before a fresh input
attempt. No implicit activation or operating-system focus restriction bypass is
introduced by this guidance.

The existing native activation may request Win32 `SetFocus` once while its
calling thread has a valid input-queue attachment to the exact target. Immediately
before this request, it rechecks interruption, the native instance, enabled and
visible state, and that the target is neither minimized nor already foreground.
`attached_focus` retains the raw previous-focus HWND and, for NULL, the immediately
read last-error value after clearing it before the call. Neither NULL with error
zero nor a previous HWND proves activation. The native BOOL trace is unchanged;
actual foreground, instance, frame and final `WM_NULL` verification remain required.

Before attaching the queues, each `WM_NULL` probe waits up to one second for the
target or current foreground window to respond. A responsive window returns immediately.
The same bound applies to the final synchronization after activation. The interruption
and native instance checks run again before the first attach.
Probes cannot bound synchronous `SetFocus` after a later OS race. Detaches run before
propagating a returned guard or focus error. A request timeout or process shutdown
does not itself establish that a blocked native call finished or detached. Do not
retry or send input while its completion and cleanup are unknown.

An explicit semantic `activate` may continue a native foreground refusal with
one exact UIA Window-root focus request. This internal continuation requires the
same target's already-running UIA worker and its latest native-instance-bound
root fence, no more than five seconds old. It consumes that private context;
the old public observation IDs, element tokens, and epoch remain invalidated.
It cannot redirect to an owned popup, focus a child control, or open another
worker. The root must still match PID/HWND, be a visible, enabled, non-minimized
Window, and report `IsKeyboardFocusable=true` at dispatch. No generic `focus`
action is added to task authorization. Pixels-only, bootstrap, and implicit
physical-input activation never use this UIA continuation.

The continuation uses one existing-worker request with the existing 15-second
timeout and cleanup, without another snapshot, cold startup, or retry. UIA's
void `SetFocus` completion is reported separately as `semantic_root_focus`,
never as a native BOOL. Success still requires the same complete native window
instance, actual foreground, original frame, and `WM_NULL` synchronization.
Worker timeout, disconnect, incomplete attempted focus, or failed postcondition
retains the original native refusal and reports unknown focus effects; it grants
no keyboard or pointer input and no automatic retry. Worker shutdown alone is not
proof of quiescence.

To minimize, call `dcc_cua_task_call` with `method: "minimize_window"` and
`params: {"observation_id": "<latest snapshot observation_id>"}`. The retained
task must grant both the method and the exact `window_state/minimize_window`
action scope. Host and Core check the latest observation and the actual captured
native window instance before dispatch. The result reports native minimized
state; an attempted mutation consumes the old observation even when its outcome
is uncertain. Do not retry with that observation ID. `stop_task` releases this
task without closing or terminating the application.

Account verification, CAPTCHA/2FA, agreements, payments, and final irreversible
publication remain separate human boundaries. Removing the duplicated DCC-CUA
authorization card does not automate those external account/security decisions.

### Ordered keyboard macros

Use `key_sequence` for a predictable workflow in an exact Windows foreground
window. Grant `execute_action` and the non-secret `raw_input/key_sequence`
action on a `pixels_only` task. Place the cursor in the intended editor and
use its latest observation. Each entry in `keys` is a tap or a chord such as
`CTRL+A`. Keys in a chord are released in reverse order before the next tap.
Repeated taps are supported. The timeline accepts 1–64 entries and a
`delay_ms` of 0–200 between taps (default 40).

```json
{"observation_id":"<latest>","capture_after":true,"action":{"action":"key_sequence","input_kind":"raw_input","intent":"ordinary_edit","delivery_mode":"foreground","keys":["G","Z","2","ENTER"],"delay_ms":60}}
```

Both Blender examples use one foreground 3D View in Object Mode, the English
operator search and the default Blender keymap. The [modeling macro](../examples/blender-extrude-column.json)
extrudes a plane, changes the object scale and renames it. The
[rig and animation macro](../examples/blender-rig-keyframes.json) creates a
connected three-bone chain and keys a 30-degree rotation at frame 1. Run
through the eight Right taps with `capture_after=true`. Verify Pose mode at
frame 9 and the first keyframe, then reuse the post-action observation for
the last three chords to clear the rotation, insert a key and return to Object
Mode. Submit each batch as `params.action` with `method=execute_action`.
The modeling recipe uses zero inter-step delay and the rig uses 12 ms.
Every chord checks its target and
the Agent frame. Windows presents the frame outside a restored window, or
as a strip along an exposed monitor edge for a maximized window. A window
covering the entire monitor has no space for this presenter. A sequence
requires a visible frame before it can start and between chords.

Use `capture_after=true` when the next decision needs the resulting view.
For a terminal action with an application readback, verify the mesh or animation
directly. A later UI action then needs a fresh observation. Successful native
delivery reports `key_sequence_timing` with the chord count, dispatch time and
time spent waiting between chords. Dispatch time includes native checks and
input insertion. Measure screenshot round trips and application completion
separately.
For mixed mouse actions, use the [script runner](../skills/cua-cli/scripts/action_sequence.py)
on the same task connection. The [browser example](../examples/browser-pointer-sequence.json)
hovers, clicks and drags between named controls. Supply
`browser_pointer_sequence(call, target_id, tab_id, steps, journal, verify)`.
Here `call(method, request)` sends `dcc_cua_task_call` with
`params={"request": request}`, checks the tool and browser status, and returns
the inner browser structured receipt. For native windows, pass
`window_sequence(call, (pid, hwnd), initial_snapshot, steps, journal, verify)`
with an adapter returning the checked Host receipt. The optional verification
callback receives the step and receipt and can return application evidence.
Use the delivered post-snapshot or independent application state for readback.
A verifier that takes a newer snapshot on the same task must return
`WindowReadback(evidence, latest_snapshot)` so the runner can advance its
observation ID. Only the evidence is stored in the journal.
For a decision that needs the final window state, set `capture_final=True`
and use the returned snapshot to start the next plan on the same connection,
task and target. A failed final capture follows the same observation-only
recovery as an intermediate step. A terminal plan defaults to no final capture.
Save the input plan alongside the journal. Its timings include observation
and delivery, with total elapsed time through readback recorded separately.

End a macro at any point where the next decision depends on a dialog,
selection or other unknown state. An interrupted macro can leave a completed
prefix. Inspect that state before issuing further input.

## Other agent hosts

### Independent Linux agent workers

Each agent can own a native Blender process on an independent Linux X11
display with its own scoped MCP connection. The dual-display benchmark
publishes each worker's exact provider, runtime, PID, native window handle and
display. It measures action intervals and independently reopens both saved
scenes. Its FIFO scheduler serializes workers assigned to one display and
admits independent display queues concurrently.

Parallel terminal agents should set `dcc-cua task-jsonl --agent-name <name>`.
The name is display metadata, not identity or authority. Each live task keeps
its own upstream cursor, derived from the runtime session id, so multiple
workers retain distinct colors and labels while sharing one desktop. Pointer
and keyboard actions move the owning cursor before dispatch and the Windows
fast path reports key combinations plus a bounded target glow. Keep each
`task-jsonl` connection open from `start_task` through `stop_task`; do not use
the cursor label as evidence that an application mutation succeeded.

For visual object focus without physical input, a task can call `cursor_tool`
with `move_agent_cursor_presentation`. The request carries a normalized target
rectangle and optional action label inside the exact bound window. The method
moves only the synthetic observer cursor, emits a target glow on Windows, and
always reports `physical_input_sent=false`. `get_agent_cursor_state` remains a
read-only diagnostic under the same task. Its response adds `agent_name`,
`session_id`, and the last presentation receipt, including a per-session
monotonic `sequence`, resolved screen-space rectangle, and `target_glow`
highlight. The glow is transient presentation feedback. Do not infer object
selection, completed input, or application mutation from it. Windows applies
the dynamic label and target glow. macOS and Linux return
`highlight.kind="none"` and `display_label_updated=false` because their current
upstream cursor-move contract carries only a point; callers must not present
that as equivalent visual highlighting.

The repository includes a two-worker smoke test for this contract:

```bash
python -B scripts/test_parallel_agent_cursors.py \
  --binary ./dcc-cua \
  --pid <exact-pid> \
  --window-id <exact-hwnd> \
  --agent Mika \
  --agent Lin \
  --report parallel-cursors.json
```

Both workers open bounded `cursor_tool`-only tasks against the same exact target.
The report fails unless each state names its own agent, retains its own
monotonic presentation, and resolves to a different visual target. Use a
disposable or idle exact window and keep its foreground/visibility stable for
the short run.

Startup, action and reopening clocks are separate. The native benchmark runs
on Linux. The existing Windows and macOS Blender acceptance remains in place.
Agents on one foreground desktop share its native pointer. Host-model usage
requires a separate Agent Host report. See the
[reproducible benchmark](design/linux-dual-display-agent-workers.md).

Hosts that support `.codex-plugin/plugin.json` can load the checkout directly.
Hosts that only support an `SKILL.md` directory can load the individual
directories under `skills/`. `skills/cua-cli` is the base contract and
`skills/game-cua-acceptance` adds the packaged-game workflow. The base contract
selects decision programs automatically for complex browser, form, DCC, and
background-control work, parallelizes isolated workers, serializes shared
native focus, and verifies evidence before resume or completion.

The game workflow keeps the Host session alive so the user-facing ControlBanner
remains visible. It uses bounded `keypress` actions with `duration_ms` for held
WASD movement and requires fresh post-action evidence.

For a byte-pipeline diagnostic on an explicitly bound `pixels_only` task, call
`dcc_cua_task_call` with `method: "snapshot"` and
`params: {"capture_diagnostics": true}`. The flag defaults to false; semantic
snapshots reject the opt-in. The final observation's
`capture_provenance.capture_diagnostics` contains SHA-256 digests of native BGRA
and canonical PNG RGBA bytes, four bounded 256-bin channel histograms, timings,
and separate provenance for the existing first and final captures. The fourth
native byte is reported as a raw high byte, without an alpha interpretation.
Both raw captures and their publication fences remain required. Only the final
frame is PNG-encoded; the discarded validation frame reports `png_encoded=false`
and zero PNG encoding time while retaining its optional byte summaries.
This adds no capture, normalization, retry, activation, or input permission.

For repeatable Windows measurements, run the ignored
`owned_window_snapshot_latency` test in `dcc-cua-e2e` with `--features gui-e2e`.
Set `DCC_CUA_LATENCY_DIRECTORY` to an existing empty private directory. The test
publishes `binding.json` and waits up to three minutes: report its exact
provider/runtime/PID/HWND before creating the `begin` file in that directory.
It measures default and diagnostic snapshots on disposable native windows,
decodes their PNGs, verifies ownership and cleanup, and writes `results.json`.
Keep other builds stopped while sampling. These SDK timings exclude MCP
transport, perception, and input; encoding-only timings are a separate metric.

### Explicit native capture popup observations

Some applications keep their exact main window foreground and focused while
native transient roots hold mouse capture and obscure the main pixels. The
owner may opt into `start_task.allow_native_capture_popup_keyboard=true` on an
exact `pixels_only` task with `snapshot`, `get_window_state`, `execute_action`,
and independently granted non-secret raw keyboard actions. The default is false.
This secondary-observation ceiling grants no keyboard action or pointer exception.

Read `get_window_state.native_capture_popup_inventory`, then explicitly pass
one through eight unique positive HWNDs to
`snapshot.native_capture_popup_window_handles`. Select the actual native capture
root and every overlapping transient reported by the bounded native proof.
An incomplete inventory, foreign root, changed instance, or unselected occluder
refuses the composite observation. Ownership is not inferred for unowned Qt roots.

The snapshot retains the exact main-root image and its honest redactions. Its
`native_capture_popup_observation` contains separately labeled overlay frames,
their complete native observations, and image attachment descriptors. Image
order is main root first, then the requested HWND order. Independently visible
pixels from the selected frames must cover every redacted main-root pixel.
Black redactions never become evidence of hidden application content.

Existing keyboard actions still target the exact main root using the latest
root `observation_id`. A private, one-use composite receipt is valid for at most
five seconds after completed capture. Every input attempt consumes it. The final
native boundary rechecks full native births, GUI thread, focus, active/foreground
root, exact capture window, geometry, selected occlusion, desktop and interruption.
It never activates or retargets a window. Only the final read-only check after
fully balanced keyboard release may accept resized popup/redaction geometry,
after a fresh complete native proof with the same root, native identities,
selected HWND order, focus, GUI state, desktop and z-order. Every new input batch
still requires strict equality with the observed proof. A completed Enter may
end capture. After fully balanced delivery, a postcheck that finds a hidden or
destroyed selected popup may wait read-only for at most 100 ms for that same
episode to finish closing. Each read pins the original root, focus, native
identities, desktop and selected
occluder order; new or unknown occluders refuse immediately. Success still
requires the complete original composite check or the unobscured, capture-free
root check. No input is replayed. Delivery and the resulting application effect
remain separate outcomes. Take a fresh ordinary or explicitly selected snapshot
after every action.

A rejected native popup proof reports content-free `details.capture` with
`stage: native_capture_popup_input`, a closed native refusal `reason`, and the
bound target process, window and bounds. An actual unselected occluder also
reports its process, window and bounds from the rejected sample. These diagnostics
grant no authority; the existing phase and input-delivery fields still determine
whether any input was sent.
