---
name: cua-cli
description: >-
  Default general dcc-cua control skill for exact-window DCC, browser, form,
  and independent background UI work. Automatically use bounded decision
  programs for complex or dependent workflows, reuse exact live process and
  document targets across related steps, parallelize isolated targets when
  safe, serialize shared native focus, and retain evidence for resume.
  Use this project skill instead of generic Computer Use or a DCC-specific MCP
  sidecar.
license: MIT-0
metadata:
  dcc-mcp:
    dcc: computer-use
    layer: infrastructure
    compatibility: dcc-cua 0.2+ on Windows, macOS, or Linux.
    version: "0.6.1"
    search-hint: "default general dcc-cua complex workflow automatic bounded long decision programs existing-window reuse task journal process launch identity PID HWND document lease renewal no relaunch same-document serialization parallel isolated browser DOM form independent background controls shared native focus checkpoint evidence resume UIA execution frame dcc-buddy yield-overlay voxy companion"
    tags: "computer-use, ui-control, infrastructure, dcc-buddy, voxy, read-only"
---

# Standalone dcc-cua CLI

## Runtime installation prerequisite

This Skill ships instructions only — not the `dcc-cua` binary. Do not build
from source or duplicate installer steps; follow the single canonical guides:

- **CLI & runtime (`dccmcp components ensure dcc-cua --yes`)**:
  [dcc-cua install guide](https://github.com/dcc-mcp/dcc-cua#install-and-enable-the-official-cli)
- **Shared Agent Skills** (Claude Code, Codex, Antigravity, Cursor, CodeBuddy,
  WorkBuddy, etc.):
  [dcc-mcp-agent-plugins install guide](https://github.com/dcc-mcp/dcc-mcp-agent-plugins#install)

For in-place runtime updates, use `dcc-cua update --apply` (default policy:
`ask`). Use `dccmcp` as the primary CLI name (`dcc-mcp-cli` is a compatibility
alias only).

Use the [decision-driven program interface](references/decision-programs.md) by
default for complex application work. This includes long dependent sequences,
browser DOM and form workflows, and coordination across independent windows or
background controls. Turn observed state into bounded batches, pause at visual
decisions, and resume only from verified application evidence.

This project is an independent CUA control plane. It does not depend on Maya
MCP, a DCC adapter, or generic Computer Use (`dccmcp` is used only as the
optional CLI/component installer wrapper). Use the released
`dcc-cua` binary for UI work instead of generic Computer Use or the in-app
Browser skill. Keep authoritative scene, asset, or engine operations on an
available typed DCC-MCP route; use dcc-cua for the exact-window UI path that the
typed route cannot cover.

For the three-backpack showcase in Blender, Maya or 3ds Max, use the
[bundled modeling skill](../../plugins/dcc-cua-computer-use/skills/dcc-backpack-modeling/SKILL.md).
It includes the recipe, DCC-specific scripts and instructions for checking the
saved scene. Use the native batch route for an editable artifact. When a task
also requires a recording or UI timing, collect exact-window evidence separately.

### Prepare an interactive DCC workspace

On an authorized interactive launch, scene reopen, or reconnect for Blender,
Maya, Houdini, or Unreal, run the workspace-preparation phase automatically.
First bind the exact PID/HWND with `start_task` and publicly report the
returned provider, runtime and native target. Use a separately granted
`change_window_state` activation on this task only if needed, then call
`prepare_workspace` with `{"task_id":"<task-id>"}` on the same connection.
The provider selects the profile and runs the bounded observe/act/verify flow.
For an earlier runtime that does not advertise this tool, inspect the exact
window with the existing scoped snapshot flow and yield on uncertain screens.
Continue editing on `dismissed` or `workspace_observed`; inspect the fresh
observation or yield on any other status. For an inspection, discovery or
read-only task, take the requested observation directly. Preserve the original
task's method and action grant and serialize physical input with other callers.

## Visual Companion (`dcc-buddy`)

For independent windows use separate exact tasks. Keep the dispatcher's
stable session ID across calls. If the Host multiplexes agents, put
`_meta.agent_context` alongside `name` and `arguments` on `start_task` only. Reuse
the same ID for duplicate reports and give unrelated workers distinct IDs.
Thread metadata identifies feedback only and grants no permissions.

Prefer a semantic task for accessible controls. Check `interaction_routes`
after binding. Request one fresh `accessibility_snapshot` for the controls
you need. Use an authorized semantic action with `delivery_mode=background`
only on a unique, enabled, verified control. Verify its effect with fresh
readback. Keep physical drags and shortcuts on an exclusive foreground
turn through button/key release. Never retry a refused or uncertain
background action by moving the mouse or activating a window.

Treat background delivery and foreground preservation separately. For a
WebView2 button, inspect `windows_uia.target_foreground_before_restore`,
`foreground_restore_attempted` and `foreground_changed`. If invocation activates
the client, schedule further clicks between physical gestures. Keep the next
window's foreground check fresh. `cursor_position_changed` compares only the
two sampled endpoints. A null or missing result is unknown. A provider can
activate its own window even with UIA automatic focus disabled.

For DCC Buddy, keep the human portrait in conversation. Display a pet
only while an explicit MCP or CUA dispatch is active. A running daemon,
status update or ordinary chat does not qualify. Keep overlays off clean
captures, respect reduced motion and clear them when dispatch ends. Require
matching readback before showing success.

Render a dispatched companion through the existing `dcc-buddy-daemon`
or the DCC Buddy desktop owner (`dcc-mcp-desktop`). Keep the installed
transport names and explicit skin options. Use StageCut for real demo
footage after reporting the scoped dcc-cua runtime, PID and HWND.
A skin is presentation only and grants no UI authority.

```powershell
dcc-buddy status --json
```

Start the CUA task normally. After target authorization, the Host reuses
a running companion or calls the installed Buddy CLI's `ensure` operation.
If Buddy is missing or disabled, the task uses CUA's native feedback.

- **Companion overlay daemon (`dcc-buddy` v0.2.2+)**: `dcc-buddy daemon` runs `dcc-buddy-daemon` out-of-process, tracks target window Z-order, clamps maximized windows to `MONITORINFO::rcWork` with DPI-safe header dock slots, and ghost-fades (`18%` alpha) + dodges aside when the human pointer approaches.

- **Automatic `dcc-cua-host` telemetry**: `OpenSession` / `OpenDesktopSession`
  emits `SessionStart`, `StopSession` / `StopDesktopSession` emits `SessionEnd`,
  `Snapshot` / `DesktopSnapshot` emits `Status(capture)` + `Orav(observe)`, and
  input actions emit session-attributed `Interaction` (`type|click|long_press|drag|scrub`)
  so the overlay draws the acting agent's paw and role hue.
- **Zero-cost headless no-op (`< 2 ns`)**: When `dcc-buddy-daemon` is absent or
  `DCC_BUDDY_DISABLE=1` is set, all client hooks inside `dcc-cua-host` no-op in
  `< 2 ns` with zero blocking and no legacy in-process cursor/banner fallback.
- **Headless CI / Docker / Cloud Personal Agent containers**: In headless CI,
  Docker, SSH, or cloud personal-agent containers without an interactive desktop
  display, do **not** install or start `dcc-buddy-daemon`; `dcc-cua-host`
  automatically degrades to a `< 2 ns` zero-cost no-op (or set
  `DCC_BUDDY_DISABLE=1` explicitly to guarantee zero overlay IPC probes).
- **Atomic `YieldOverlay` 15 ms handoff**: Before every `pixels_only` capture,
  `dcc-cua-host` calls `YieldOverlay` (`15 ms` timeout budget, `500 ms` auto-restore
  TTL) and invokes `RestoreOverlay` via RAII drop guard right after capture so
  zero-trust screenshots stay clean alongside `WDA_EXCLUDEFROMCAPTURE`.
- **Open skins & Codex Pet interop**: `dcc-buddy-daemon` honors `.dcc-mcp/cua-skin.json`,
  `~/.dcc-mcp/cua-skin.json`, `DCC_CUA_SKIN`, or explicit `--skin <...>`.
- **Fire-and-forget Protocol v2 stream** (never sleep/block on animations):
  - `dcc-buddy emit --session lead --role lead --status busy --detail "Smooth SubD 2"`
  - Or write Protocol v2 JSONL to `dcc-buddy daemon --stdio` / pipe `\\.\pipe\dcc-buddy-v1`
    (Unix `~/.dcc-mcp/buddy.sock`): `SessionStart`, `Status`, `Interaction`, `Orav`,
    `Focus`, `Spotlight`, `SessionEnd`.

Keep quick read-only probes (`list`, `apps`, `doctor`) silent.

## Default complex-task routing

For complex work, plan the whole goal before acting. Prefer a reviewed
local script for each long, predictable stretch. Resolve a matching approved
recipe locally first. If a decision remains, let the configured planner
choose one complete allowed path in one turn. Never run model-supplied
code. Keep each batch in one authorized window, document and permission
scope. Recheck every transition. Stop before an unknown branch, approval
boundary, sensitive action, target change, or the 64-step v2 limit.
Return only the checkpoint result and next decision to the planner.
Reuse an active advisory thread only for the same owner, workflow, policy
and verified model. Never resume a closed thread as a shortcut to a grant.
See the source checkout's `docs/design/agent-batch-handoff.md`.

For known, low-risk UIA transitions, use a checked v2 script when supported.
When the next batch depends on live state, prefer a bounded local decision
program. If the runtime advertises `start_task.decision_mode`, supply
`program` for such a loop, `single_step` for a direct one-off, or an accurate
`fallback_missing_recipe`, `fallback_unsupported`, `fallback_ambiguous` or
`fallback_review` for a fallback. Never send private text as a reason.

Cooperating Windows write tasks can wait automatically across connections
on the same exact window. Let the pending call finish without model polling
or reissuing it. After admission re-read the target and verify the current
document and preconditions. Use `stop_task` immediately after the final
readback. Queue failure or loss of ownership stops the chain.

When asked about past use or performance, first run the local read-only
`dccmcp cua -- history --days 7 --recent 8` if the installed runtime supports
it. Report classification coverage, unknown tasks, actual fallback reasons
and completion separately. Benchmark traffic is separate. Null model usage
means no meter was supplied. Do not infer tokens from message bytes or use
the number of retained connections as a decision hit rate.

Treat a workflow as complex when its next actions depend on repeated
observations, it spans multiple targets or documents, or it coordinates several
application routes. Select this skill as the general dcc-cua route for DCC UI,
browser, form, and background-control work. The user does not need to request a
script, decision program, or parallel workers.

1. Discover the typed DCC-MCP route, exact application target, and available
   capabilities. Use an owning typed tool or an explicit application gesture
   adapter when it directly expresses the operation. Verify its typed result.
   Before considering a launch, check the local task journal and discover the
   existing application target. If the journal identifies a still-live
   instance/process launch identity with matching PID/HWND and document, reuse
   that target first. Renew the task lease, or create a newly authorized task
   for the same live window, and take a fresh observation before acting. An
   existing exact window remains eligible even when the CUA session registry
   reports zero matching sessions. Registry zero does not prove that the window
   is absent and must not cause a replacement launch.

   Classify and record the binding source. An application already started
   outside CUA is an attached existing target. A launch requested through CUA
   creates a runtime-owned instance and returns the process identity and
   PID/HWND to carry forward. Report the launch selector actually used and the
   returned instance identity when a launch was authorized. Keep the same DCC
   PID/HWND and open document across related steps. A failed step or resumed
   checkpoint requires a fresh observation or a typed blocker against that same
   live target. Retrying does not launch another GUI. Launching a new target is
   a new decision boundary and must be explicitly within the requested task
   scope.
2. Decompose the remaining work into focus domains. A focus domain includes one
   interactive desktop, its foreground keyboard and pointer stream, active
   controls, modal chains, and any application state changed by those inputs.
3. Workers may plan concurrently. Run isolated UI work in parallel only when
   each worker has its own exact PID/HWND or browser tab binding, persistent
   connection, checkpoint, and application state. Independent browser DOM
   discovery, non-focus form operations, and Windows background UIA controls
   may use separate workers only when the Host advertises the required
   concurrency and the operations share no focus, document, transaction, or
   application-global state. Serialize every UI step that targets the same live
   document, including background controls that can mutate shared application
   state. Explicit isolation is a separate decision that must bind a distinct
   document and verify that no shared focus or transaction remains.
4. Serialize every worker that shares a native focus domain. Foreground
   gestures, held keys, active-tab changes, focused form entry, modal flows, and
   dependent background controls run one step at a time in one persistent
   session. Keep a selection and its commit on the same worker.
5. Automatically use a bounded decision program for the long portion of the
   workflow. Declare finite batches of at most 64 named actions, choose the next
   batch from a fresh readback, and stop at visual or creative decisions. A
   program may generate at most 64 batches. A request for a 65th batch raises
   `ProgramBatchBudgetExhausted`. Catch only that exception, confirm the last
   verified checkpoint, and start a new program with a new program ID and
   checkpoint directory from a fresh readback. Propagate every other
   `CheckpointBlocked` outcome. Carry the prior verified batch IDs in the
   readback facts used by the next decision so rollover does not replay or
   forget completed work. When an isolated target can advance independently,
   assign it to another worker and domain rather than interleaving it through
   the shared-focus worker.
6. Persist the plan, exact binding, epoch, decision facts, and evidence before
   dispatch. Require a fresh readback after delivery and record verified,
   not-applied, unknown, or in-flight proofs. Resume the same checkpoint after a
   reconnect or interruption only after revalidating the binding and proof. An
   unknown or in-flight input blocks replay until the application establishes a
   settled outcome.

Treat a changed document binding as a program boundary. After a form submission
or navigation replaces the document, verify the destination, bind its new
document ID, and start a new program. Do not use the old binding for further
dispatch or readback, and do not replay the submission.

This routing policy applies to browser pages and forms, native DCC interfaces,
and independent background controls. The [resumable code plans](#resumable-code-plans)
section defines the checkpoint implementation and callback contract.

For resident-Host commands (`ping`, `host-call`, `host-batch`), a
`host_not_running` error means the selected local endpoint was missing or
refused the connection. Run `dcc-cua host-ensure` before retrying; preserve the
same `--endpoint PATH` if one was supplied. A successful `--spawn` probe checks
its temporary stdio Host, not the resident endpoint. `call --tool NAME` is the
direct driver surface; use `list` or `host-call --method list_windows --json
'{}'` for window inventory. Do not treat unrelated permission, handshake, or
`invalid_action` failures as an absent Host.

## Connection lifetime

Keep one `mcp-server` stdio connection open from `start_task` through all
`dcc_cua_task_call` observations/actions to `stop_task`. Task IDs belong to
that MCP connection; opaque observation/element/browser/window-state refs
belong to their owning session and must still be current. No cross-connection
resume is supported. After disconnect, expiry or stop, start a new authorized
task and take a fresh observation. Inspect `manifest.connection_lifetime`.
The local task journal may preserve the native process, instance, PID/HWND and
document identity for recovery, but task IDs and observation IDs cannot cross
connections. Reconnect to that same live target unless explicit isolation is a
separate authorized decision.

Each one-shot CLI invocation creates a new session, even with the same
`--session` label. Do not copy opaque element tokens from `snapshot` to a later
`act`. One-shot `act` already captures fresh evidence internally; element
indexes are re-resolved against that new tree and can drift. For exact token
continuity use the persistent MCP task loop. On `stale_observation`, reobserve
and reassess in the same live task rather than blindly replaying input.

On `completion_unknown`, do not blindly retry input. The code or a timeout
alone does not prove whether input was sent or the action completed. Preserve
any typed input/effect facts, take a fresh observation, revalidate the same exact
process/window target, and inspect the actual result before deciding whether
further authorized action is needed. If the owning session ended, start a new
authorized task before observing; do not reuse stale observations or references.

`host-call` also creates a new Host connection each time. A resident Host or
`host-ensure` does not preserve the old connection's sessions or issue task
grants. `dcc-cua tools` lists driver tools, not Host IPC methods: `start_session`
is not a Host IPC method. Host clients use `open_session` with a `TaskGrant`
and keep the returned capability on that connection. Agent clients should use
`start_task` then `dcc_cua_task_call`, which injects the private session binding.
For a visual-only task, select `observation_mode: "pixels_only"` at startup
to avoid unnecessary accessibility traversal. Keep capture diagnostics off
except while measuring; their hashes and histograms add work.

For complex work, automatically select the decision-program route once the task
has been decomposed and the next batch and targets are known. Use a short script
for a finite batch after that routing decision. Keep the existing task
connection. Use a single guarded key
sequence for adjacent chords and a bounded [action sequence](scripts/action_sequence.py)
for mixed moves, clicks, drags or key batches. Save the declared steps and
their execution journal together. Record coordinates relative to the observed
window, including path points and duration for a drag. Browser pointer steps
use unique control labels and resolve fresh references on the same tab.
Stop at a decision boundary. A delivered step becomes verified only after
application readback. An unconfirmed step can have partial effects.
When continuing on the same window and task, pass `capture_final=True` to
`window_sequence` and give its returned snapshot to the next plan. Leave the
option off for a terminal plan whose application readback is sufficient.
If verification takes a newer snapshot on this connection, return it with
the evidence as `WindowReadback(evidence, latest_snapshot)`.

For a Windows workflow that switches applications, open the next exact
PID/HWND task within the existing user-authorized scope. Grant
`get_window_state` and `change_window_state`. Read the state, call
`restore_activate` if foreground input requires activation, then take a fresh
snapshot on that task. If startup races an activation request, inspect the
actual foreground state before proceeding. Windows can refuse activation.
Honor that refusal and reconcile delivered steps with application readback.
Each application has its own observation IDs and execution frame.

For `dcc_cua_task_call` / `execute_action`, pass `observation_id` and an
`action` containing `action`, `input_kind` and `intent`. Semantic input also
needs the current `accessibility_state_id` and element reference. Request the
scope's observed authorization category (`task_grant` for ordinary controls);
`ordinary_navigation` is not a task authorization category. `intent` is audit
context, not permission to weaken an observed account or security category.
Keyboard actions use `keys: ["ENTER"]`, not a singular `key` field.

For a deterministic Blender workflow, inspect the installed runtime and its
platform capabilities first. Look for `guarded_key_sequence_v1` in the Host
capabilities. Supported Windows, macOS and local X11 exact-window foreground tasks support
the separately granted `raw_input/key_sequence` action. Submit 1–64 ordered
taps or chords in `keys` with one fresh observation on the same connection.
The [modeling](../../examples/blender-extrude-column.json) and
[rig animation](../../examples/blender-rig-keyframes.json) actions use
Blender 5.1.1 factory settings and its default English keymap. The model uses
zero inter-step delay. The animation allows 12 ms between chords. Submit its
first batch through the eight Right taps. Verify Pose mode at frame 9 with
the first pose keyed, then reuse the post-action observation for the final
three chords starting at Alt+R. Blender evaluates animation asynchronously.
The modeling example selects the second result for “Add Mesh Plane”. Check the
menu before using that sequence with another version, locale or search history.
End the batch when the
next choice depends on the UI. A stopped sequence may have delivered a prefix.

Keep the Agent frame visible. Check the target's foreground state and the
native delivery receipt's `post_dispatch_validated` field. The execution frame
lease ends after dispatch. If another surface covers the editor, inspect
the refusal and previously completed work before issuing any input. Reuse
`post_snapshot.observation_id` when continuing visually. For a terminal edit
with a typed scene readback, verify the mesh, bone hierarchy or animation
curves with `capture_after=false`.

Compare client wall time through verified completion with
`result.delivery.key_sequence_timing.dispatch_ms` and `inter_step_wait_ms`.
Record image bytes separately from Host-reported model usage. The X11 route
requires a local non-composited display, exact focus and space for an exposed
exterior band. Use its advertised pixels-only move, click and drag actions
for Blender pointer scripts. Keep a primary-button drag on the bound client
window and verify intermediate motion and release through application events.
On macOS capture needs Screen Recording permission. Input also
requires Accessibility, exact AX window focus, an exposed native frame and a
working Escape monitor. Check the returned capability and native refusal reason
on the user's desktop.

Raw `x`/`y` refer to the encoded image dimensions in `coordinate_space`, never
UIA virtual-desktop bounds or the size of an on-screen preview. Convert a
native point using `(screen_x - source_rect[0]) * width / source_rect[2]` and
the corresponding Y expression. Do not apply display scaling again. Take a
fresh image immediately before coordinate input; an accessibility-only
observation is not a replacement screenshot. Use semantic references where
supported, and verify the expected state transition: an Invoke acknowledgement
alone does not prove that a custom popup opened.

If resizing is needed and `get_window_state` reports `frame_recovery`, follow
its `next_call` on the same task, then obtain fresh native state before
requesting a frame token. A maximized or minimized window cannot mint that
token. Ordinary snapshots and supported UIA actions do not require a frame
token; do not restore or activate a maximized window merely to observe it or
use a supported UIA control. If frame recovery requires a new task, request its
indicated method within the authorized scope; do not ask the user to restore
the window until the exact native recovery route has failed. Never borrow
tokens or infer permission from the recovery hint.

`host-jsonl`/`host-batch` preserve their own connection, not authorization by
themselves. Treat `invalid_request` as a schema/validation error and
`session_not_found` as absence on the current connection; neither is fixed by
starting another Host or borrowing a different connection's capability.

## Decide locally before observing again

Keep one authorized connection. Tick a stateless selector on fresh evidence.
Stop on interruption, stale identity, uncertain input or ambiguous targets.
Partial speech permits no input. Check existing post-action evidence first.

For a paired browser, resolve the group and **exact URL before search or
creation** using `browser_extension_call`, method `resolve_tab_in_group`,
params `{group, url_hint}`. Verify the window, provider and actual URL.
A different tab requires explicit pairing. Lookup never creates a tab.
On other routes inspect existing tabs first. Recheck every created URL.

For extension cleanup, inspect read-only `list_open_tabs.opened_by`: `task` or
`page_from_task_tab` indicates creation proof for this task and pairing session;
`user_or_unknown` never authorizes closing. Use explicit `browser_extension_call`
method `close_tab`, params `{tab_id}`, only with its separate exact-origin
`browser_extension_close_tab` browser/external_effect action grant. The native
relay supplies the owner scope; never supply or borrow `task_scope`. Claiming or
pairing a user tab grants no cleanup ownership. Stop/unpair never auto-close.
Treat `tab_not_owned`, `tab_identity_changed`, and `tab_close_failed` receipts as
refusals; keep uncertain tabs and do not retry by URL/title. Restart, navigation,
replacement, human activity during opener attribution, or a new pairing may lose
proof. See [the cleanup contract](../../docs/design/task-tab-cleanup.md).

Check required controls in one `accessibility_snapshot`. Use advertised
`control_names` without diff and `compact_text` when consuming structuredContent.
Send the planner only the verdict. For live pixels, use a supported
`live_observation_state` wait_for_change. A wake-up is a hint. Get fresh
evidence before action. Never treat a timeout as success.

For a stable panel, scope a live wait to a verified source rectangle for at
most 500 ms. Check the stream, sequence, region and dimensions. Use the
same-window semantic grant for a control readback after a change. For exact
color checks, advertised `pixel_probes` can project a verified live PNG under
`structured_only`. Stop on ambiguous samples, missing evidence or focus loss.
Never replay an uncertain action.

When a known sequence is authorized, prefer one reviewed, version-2
`task-script` over a new connection for each click. The Agent Host can
select a recipe locally or ask an explicitly configured model for an ID.
Keep the current PID, HWND, grant, anchor and selector catalog local. Check
the expected pre-state, post-state, and current target at every step. Use
`--check` first to validate JSON structure without observing a window.
Never retry an uncertain plan. Version 2 currently supports Windows UIA
background navigation only. In the source checkout see
`docs/design/agent-planned-steps.md` and `examples/agent-plan/`.

When several Agents share a Host, park dependent recipes in one
`scripts/cua_plan_queue.py` queue with `after=(receipt_future,)`. Do not poll a
model while waiting. Use the same project key for shared scene writes.
On wake check fresh authority and target identity. Stop on interruption,
changed workspace, unverified delivery or failed cleanup. An opt-in memory
preference can select a current allowed recipe only. Never restore PID,
HWND, coordinates or authority from memory. See
`docs/design/agent-plan-queue.md`.

## Control loop

1. Discover the real target before acting:

   ```powershell
   dcc-cua doctor
   dcc-cua list --on-screen
   dcc-cua list --app maya.exe --on-screen
   dcc-cua profiles
   ```

2. Bind one exact process/window. Prefer `--pid` plus `--window-id`; use a
   process or title selector only for discovery and then rebind to the returned
   identity. Never widen an exact-window session to the whole desktop because a
   child surface lacks semantic nodes.

3. Use the latest observation as the only action coordinate/token source:

   ```powershell
   dcc-cua snapshot --pid $pid --window-id $hwnd --output before.png
   dcc-cua act --pid $pid --window-id $hwnd --action-json '{"action":"click","element_index":12,"delivery_mode":"background"}'
   dcc-cua act --pid $pid --window-id $hwnd --action-json '{"action":"click","x":100,"y":100,"delivery_mode":"foreground"}' --observation-width $imageWidth --observation-height $imageHeight
   dcc-cua snapshot --pid $pid --window-id $hwnd --output after.png
   dcc-cua verify --pid $pid --window-id $hwnd --expect-json '[{"window":{"exists":true}}]'
   dcc-cua clipboard-write --pid $pid --window-id $hwnd --text "bounded text"
   dcc-cua clipboard-read --pid $pid --window-id $hwnd --include-text
   ```

   Start with passive capture; activation is not a prerequisite for observation.
   The background semantic example applies only to a supported Windows UIA
   control from the exact target's fresh accessibility observation. Windows UIA
   supports `click`, `toggle`, `set_text` and `set_value` on suitable live
   elements; `type`, `double_click`, coordinates and keyboard actions do not
   inherit that support. Use the explicitly granted semantic task route for
   these operations, keep the same target and fresh references, and verify the
   actual post-action state. Physical input retains foreground and visibility
   checks. Do not switch task modes merely to bypass refused activation.

   A Windows WebView2 renderer descendant may be clicked, toggled, or edited
   through fresh semantic UIA references only after the runtime proves that its
   native child HWND belongs to the exact selected top-level window and that the
   process image is `msedgewebview2.exe`. The observed renderer PID and HWND are
   part of the freshness fence. Do not try to widen this with raw coordinates,
   detached windows, arbitrary embedded processes, or another task target.

   Prefer an accessibility element token within the same persistent task. A
   one-shot element index is resolved again against its new snapshot. Use coordinates only for a
   custom-drawn surface after a fresh pixel snapshot. A semantic action gets a
   fresh accessibility observation; do not reuse stale element indexes or mix
   tokens from pixel snapshots, other backends, windows, or sessions.

   For coordinate actions, read `$imageWidth` and `$imageHeight` from the
   producing snapshot's `coordinate_space`, whose dimensions come from the
   encoded PNG IHDR. Both `--observation-width` and `--observation-height` are
   required. With device-pixel `window-state` bounds, the corresponding desktop
   point is `screen_x = bounds.x + x * bounds.width / observation_width` and
   `screen_y = bounds.y + y * bounds.height / observation_height`. Do not apply
   `screen-size.structuredContent.scale_factor`; the bounds are already device
   pixels.

   `snapshot`, `act`, `verify`, `clipboard-read`, and `clipboard-write` share
   `--app`, `--pid`, `--window-id`, and `--title`. Treat multiple selectors as
   one conjunctive identity. Any conflict, missing or ambiguous match, or live
   PID/HWND/title drift must stop the command; never fall back to app-only scope.

   `snapshot --activate` falls back to capture on the same exact PID/HWND-bound
   session only when the typed activation error explicitly reports
   `background_delivery_viable: true`. Detect this safe degradation through
   `activation.status == "refused_fallback_background"`. Do not retry or widen
   the target for any other activation error.

   On Windows, if the exact live window has no responsive accessibility provider, use the
   explicit provider-free route:

   ```powershell
   dcc-cua snapshot --pid $pid --window-id $hwnd --pixels-only --output frame.png
   ```

   Add `--activate` when explicitly authorized to bring this exact target to
   the foreground. Activation and capture use the same PID/HWND session and
   skip UIA; capture still requires fresh native identity, geometry, `dcc-buddy`
   `YieldOverlay` handoff (15 ms budget, restored via `RestoreOverlay` after
   capture when the daemon is running), and occlusion proof. Activation does not waive capture
   or input checks. Do not combine
   `--pixels-only` with `--escalate`. A refused native capture reports typed,
   content-free `error.details.capture` metadata; raw backend errors and
   foreign window titles are never included in this diagnostic.

   This route requires both selectors and never publishes a whole-desktop
   screenshot. When native window-content capture cannot prove one exact HWND,
   Windows may use the `VisibleDesktopCrop` fallback: it reads only the target's
   physical rectangle from the desktop DC, and only after complete z-order,
   visibility, PID/HWND, native instance, bounds, and DPI evidence is proven
   before and after capture. Verified native window-content capture may remain
   available behind an occluder. A partially occluded desktop crop masks proven
   foreign rectangles with opaque black; only its visible target pixels are
   published. Ambiguity or drift discards the pixels. Pointer input still needs
   a reachable, unredacted point and keyboard input requires full visibility.
   Treat this visible desktop-rectangle provenance separately from
   native window-content pixels, `pixels_only`,
   `accessibility_unavailable_degraded`, and
   `accessibility_timeout_degraded`.
   Any identity, bounds, DPI, generation, visibility, or occlusion change
   invalidates the frame; rediscover and take a fresh observation.
   If a returned frame contains foreign UI despite a successful proof, stop
   input and retain the image and receipt. A success envelope does not override
   contradictory pixels. For explicit Windows metadata diagnostics, run
   `dcc-cua capture-proof --pid $pid --window-id $hwnd`: it starts neither UIA
   nor a Host, reads no pixels, and never activates or moves a window. Its
   bounded content-free trace records the production root traversal, native
   geometry and DPI/DC state before and after a compositor flush. The result
   always has `authorizes_capture_or_input=false`; it cannot certify pixel
   ownership or replace a fresh accepted observation. This command accepts
   only the exact numeric PID/HWND selectors.
   On macOS and Linux the manifest omits this Windows-only capability and
   `--pixels-only` returns `BackendUnavailable`; do not advertise or invoke it.
   If standalone `accessibility` returns `no_accessibility_provider`, treat the
   result as non-retryable for that window class and use `snapshot
   --pixels-only` plus OCR or another perception layer. A
   `backend_unavailable` error is a provider/backend failure, not evidence that
   the window class permanently lacks a provider.

4. Verify state after every mutation. A successful input call proves that input
   was delivered, not that the application reached the requested state. Use a
   post-snapshot, changed title/tree/value, or an independent application state
   check as the acceptance oracle. `window.exists=true` proves liveness only.
   A successful `clipboard-write` also needs an exact-bound value readback for
   non-sensitive test data or an application-specific pasted-value check; never
   expose private clipboard content as evidence. If a Windows background UIA result reports
   `action_executed: true` with `foreground_restore.success: false`, do not
   retry the input; only the independent foreground restoration failed.

5. Use `desktop-snapshot`/`desktop-act` only for a deliberately desktop-scoped
   target that cannot be represented by an exact window. Keep the scope and
   coordinate source explicit.

For MCP pixel tasks, use `interaction_recovery` in verified native window-state
or activation-refusal responses to separate observation from input. An authorized
snapshot does not require foreground activation; fresh capture proof still
applies. `foreground=true` does not certify input readiness. Native
`background_delivery_viable` hints do not authorize background `execute_action`
in the closed bridge. If activation is refused, retain diagnostics and stop the
input chain; continue authorized passive observations if useful. Do not blindly
retry activation or repeatedly ask the user to switch windows. Repair the native
or Agent Host handoff before another input attempt.

Windows pixels-only dragging requires an explicit raw-input `drag` action scope.
Use two screenshot-local `path` endpoints, optional `button` (left by default),
`duration_ms` from 1 to 10000 (default 500), and `steps` from 1 to 200 (default 20).
Do not mix coordinates, modifiers, text, selectors or backend overrides into the
drag. Take a fresh snapshot first: the whole line must be unredacted and each
sampled point natively reachable on the unchanged foreground target. A failure
releases the operation's held button and consumes the observation; never blindly
resume or retry. Verify the actual node position or other intended result after
delivery. Older runtimes whose closed action list omits `drag` cannot use it.

For a Windows standard native popup menu (`#32768`) without accessible menu
items, the public MCP task route can cancel that exact active popup without
keyboard input or activation. Start an exact `window` / `pixels_only` task with
`allowed_methods=["get_window_state","change_window_state"]` and the independent
action scope
`{"action":"dismiss_menu","input_kind":"window_state","secret_input":false,"authorization_category":"window_state"}`.
This scope permits only `dismiss_menu` in `change_window_state`; it does not
grant activation, restoration, application close, raw input, or frame movement.

Call `get_window_state` with empty parameters, then copy the returned
`state.menu_dismiss_window_state_id` into
`change_window_state` parameters
`{"operation":"dismiss_menu","window_state_id":"<menu token>"}`. The token
is session-bound, purpose-bound, one-use, and expires after five seconds.
Ordinary `window_state_id` frame tokens and snapshot observation IDs cannot
authorize this operation. Reading an ordinary or inactive window cannot mint a
menu token and sends no cancellation. Never guess another owner or target.

The native proof requires one unique active standard popup and its exact
same-process, same-thread menu owner from native GUI thread metadata. When a
host passes a same-process, same-thread child HWND as `hwndMenuOwner` (common
in toolbars/menu bars where the `#32768` popup reports `GW_OWNER == 0`), the
runtime resolves its deterministic Win32 `GA_ROOT` ancestor and still verifies
the same process, birth time, thread, and non-popup class. If `get_window_state`
still refuses with `native_menu_inactive_or_unproven`, treat the popup as
unproven: do not guess an owner, inspect the returned numeric diagnostic
(`menu_owner`, `root`, `owner_pid`, `owner_thread`), and reobserve or use an
explicit foreground menu-dismiss interaction only after verifying the target.
The operation sends at most one bounded standard `WM_CANCELMODE` to the verified
`hwndMenuOwner` (including the re-verified child HWND when resolved via
`GA_ROOT`), without selecting a menu item. A zero native message result can be normal;
delivery alone is not confirmation. Confirmed success requires all three
native readbacks: `popup_hidden_or_gone=true`, `menu_inactive=true`, and
`owner_alive=true`. This never claims that the application closed.

A pre-dispatch refusal reports `action_attempted=false` and known completion.
Any failure after dispatch reports `action_attempted=true`,
`completion=unknown`, and `effect_unknown=true`; do not blindly retry or call
that success. Both cases report no keyboard/mouse input and consume prior
metadata and action observations. Reobserve and explicitly rebind when the
popup is gone; the route never follows a replacement popup or owner.

## Continuous Windows viewport snapshots

For repeated full-size screenshots in a bound `pixels_only` window task,
prefer one explicit live subscription if the runtime advertises it. Include
`live_observation_start`, `live_observation_state`, `live_observation_stop`
and `snapshot` in the authorized methods. After workspace preflight, use
`live_observation_start` with `{"request":{"fps":30,"max_dimension":4096}}`
for windows up to 4096 physical pixels on the longest edge. Lower the limit
when a smaller bound is desired. A larger physical window can select the
one-shot path instead. Starting a recording alone does not opt in.
When both methods are granted and the task needs recording and snapshots,
start live observation at 30 fps **before** `recording_start` on the same
connection. Verify the stream is active and the recorder is healthy.
Check the physical image size and new source sequence after each action.

Read each returned observation ID and its coordinate space. Verify
`live_stream_id` and an advancing `live_frame_sequence` when measuring
live delivery. Identical pixels may reuse encoded PNG bytes. Never replay
a stale image as proof of a new action. End the live stream explicitly
before closing the task, after finalizing any recording that shares it.

Raw pixel drags use 2–201 points and up to 10,000 ms. Only a two-point path
accepts a separate step count. This route does not accept keyboard modifiers
on drags. Preserve both endpoints when resampling. Stop on lost foreground
or uncertain input, then inspect new evidence before deciding what to do.

When using the lower-level host API, keep one `host-jsonl` connection open, grant
`allow_live_observation: true` in `open_session`, then send
`live_observation_start` with a `params.request` payload of
`{"fps":30,"max_dimension":4096}`. Within the configured limit, subsequent
`snapshot` requests use fresh exact-window WGC frames without UIA work. Query
`live_observation_state` for capture/replacement counts and always send
`live_observation_stop` before `stop_session`. Use a separate
`accessibility_snapshot` only when semantic controls are required.
For custom-rendered real-time games, start live observation before the first
movement action even when the initial snapshot reports a few UIA nodes. Those
nodes may be only a title bar; held movement must remain on the exact-window
WGC/scoped-input route rather than falling back to a generic key tap.
For a custom-rendered transition, set `capture_after: true` and a bounded
`post_snapshot_delay_ms` (up to 5000) so one request returns the settled frame;
do not sleep and issue a redundant standalone snapshot. When `capture_after`
is false, treat `observation_required: true` as a mandatory snapshot fence.

For a terminal-controlled plan, keep one `dcc-cua task-jsonl` process open.
Send one `{id,name,arguments}` per line and check the matching ID, protocol
errors and `result.isError`. Use the same `start_task → dcc_cua_task_call →
stop_task` lifecycle and exact target as an agent using `dcc-cua mcp-server`.
Report the verified outcome once with `dcc_cua_record_task_outcome` and the
task's measured `elapsed_ms`. Both entries expose the same connection metrics.
The lower-level `host-jsonl` bridge serves embedders that own their Host
connection and input authorization.

For a planned step with structured verification, set
`"response_projection":"structured_only"` beside `method` on a `host-jsonl`
line or a `dcc_cua_task_call`. Both accept it for `snapshot` and
`execute_action`. Reuse the returned observation ID on the same connection.
For visual decisions, request `full` on the active `task-jsonl` or MCP task
connection and pass the native image block to the planner. Embedders using the
Host bridge select `host-jsonl --response-format mcp` for the same image shape. A compact receipt carries structured evidence and capture metadata.

For a multi-turn terminal task, keep the original `task-jsonl` process open
so the task ID and observation references stay valid. An MCP client likewise
keeps its original connection. An embedder that owns the Host connection and
input authorization keeps its `host-jsonl` session open and sets one bounded
`idle_timeout_ms` for the logical task (15 minutes by default); every authorized
session request renews it. If it expires, open a fresh session and take a fresh
observation—never replay the previous action. Embedders should prefer
`dcc_cua_client::LogicalTaskSession`, which owns one negotiated connection and
injects the exact session credentials into every request. Keep the Host-owned
execution frame and session alive for the whole task and close the session only
at a checkpoint or terminal result (`session_opened` reports `"banner": {"managed_by": "dcc-buddy", ...}`
when visual companion state is bridged to `dcc-buddy-daemon`). Do not
replace a long task with repeated one-shot CLI processes, because that drops the
persistent task session and loses observation/session continuity. Prefer the
`snapshot → execute_action → snapshot` loop on that one connection. If the
Host reports a suspended input state, take a fresh snapshot and inspect the
structured reason; never blind-retry an input whose dispatch status is unknown.

For real-time games and other held-key controls, use a bounded held keypress:

```json
{"action":"keypress","keys":["D"],"duration_ms":1000,"delivery_mode":"foreground"}
```

`duration_ms` is a bounded key-down/key-up interval (currently at most 10
seconds). It accepts one or two unique WASD/arrow keys with no modifiers, so a
game that supports diagonal movement may use `{"keys":["W","D"]}`. A plain
`keypress` is a tap and is not a substitute for a held WASD movement input.
The Host watches the shared Escape interrupt (`dcc-cua-interrupt`) while the key is held,
releases every key it pressed, and returns `user_interrupted`, keeping interruption
effective even during a long interval. After every
held interval, take a fresh exact-window snapshot and verify the game state;
prefer short intervals and stop or release input at a checkpoint rather than
leaving a key logically held.

## Existing-profile browser setup

For extension detection, benefits and installation approval, followed by
automatic bridge configuration, exact-tab pairing and a verified smoke test,
read [browser setup](references/BROWSER_SETUP.md). Reuse existing authorization;
`unpaired` alone is not a global browser blocker. Public browsing can use an
advertised task-owned isolated browser without changing a user's login profile.

An existing-profile `browser_prepare` refusal with reported setup-page effects
may include `structuredContent.recovery.kind: "existing_profile_setup"` for
the last validated native PID/window ID. Follow its manual setup guidance;
recognized Edge/Chrome applications include the internal setup URL and
`Allow remote debugging for this browser instance` checkbox label. Unknown
applications receive no guessed URL. Do not retry preparation automatically.
If `cleanup.status` is `manual_cleanup_required`, have the user identify and
close any leftover setup tab; the SDK has not supplied reusable tab-cleanup
authority. `closed_by_driver` and `not_opened` are reported prior effects, not
fresh tab or setting evidence. A reported `setup_tab_creation_unproven: true`
requires manual review of that exact window even if `opened_setup_page` is false;
recovery reports `manual_cleanup_required` for this uncertain outcome.
Keep the original refusal, revalidate the exact
target and obtain fresh authorized observations before continuing. Recovery
guidance never grants input, navigation, tab closure, or extra methods.

## Profile-guided routing

A semantic profile is not an automation script. It describes how an agent
recognizes an application, names a task area and target, and chooses the owner
of execution:

1. Inspect the profile before acting:

   ```powershell
   dcc-cua profiles
   dcc-cua profile --id fab
   ```

   The default `profiles` result contains only usable entries. If an installed
   package is missing or malformed, inspect it explicitly with `dcc-cua
   profiles --state invalid`; this diagnostic view reports its path, validation
   reason, and remediation hint. Use `--state all` only for a combined audit.

2. Match a selector against the real native window or URL, then choose one
   `surface` and stable target ID. `supported_locales` describes available
   aliases; every locale remains active, so do not guess the UI language or
   translate the target ID. Treat `supported_actions` as an allow-list.
3. Dispatch by `surface.route`:
   - `accessibility`: the profile CLI may inspect or execute against exactly one
     fresh match;
   - `unreal_typed_api`: use the owning Unreal adapter/Skill;
   - `browser_dom`: use dcc-cua's exact-bound browser route;
   - `os_native_dialog`: bind the exact OS dialog and use native control;
   - `visual_fallback`: take a fresh exact-window snapshot and use scoped CUA.
4. Treat `fallback` as a reference, not a jump. Load its `profile_id` and
   `surface_id`, discover and bind the new exact window, and take a new
   observation. Never carry an element token, index, or coordinate across the
   transition.

The optional `dcc-cua-browser-extension` component is developed in this
repository, built for Chrome, Edge, and Firefox, and released independently
from the native binary. Route browser work as follows:

1. Keep CDP as the default. Run `dcc-cua browser-extension plan --browser
   chrome|edge|firefox --extension-id PUBLISHED_ID --cdp-state
   available|unavailable` when provider choice is unclear.
2. If CDP is unavailable and the native host is not registered, ordinary users
   must first install the signed store extension. With the exact published ID,
   run `dcc-cua browser-extension install-native-host --browser BROWSER
   --extension-id PUBLISHED_ID`. This registers the bridge only; it never
   silently sideloads an unpacked extension.
3. Automatically pair when the runtime advertises the capability and the
   user's setup authorization covers the independent exact-origin scope
   `{"action":"browser_extension_pair","input_kind":"browser","secret_input":false,"authorization_category":"external_effect","browser_origin":"https://..."}`,
   call `browser_extension_pair` with `{"expected_origin":"https://..."}`: the
   runtime verifies Chrome/Edge's address bar (`OmniboxViewViews`) strictly
   matches the authorized origin before clicking the toolbar icon (or opening
   the Extensions menu if unpinned), then verifies the browser-reported
   `pairing.origin` (revoking immediately on mismatch). On the existing
   logical-task Host session, call `browser_extension_status`; select only a
   provider whose paired `origin` matches the task. This supports user-authorized
   pairing on an exact logged-in tab without manual toolbar clicks.
4. Call `browser_extension_call` with that `provider_id`, `expected_origin`,
   method, params, and the exact task session credentials. Reuse the same Host
   connection/session until completion or idle expiry.
5. For user-authorized file uploads on paired logged-in tabs (including visually
   hidden `<input type="file">` controls such as YouTube Studio, GitHub, Figma,
   or X), request the independent exact-origin action scope
   `{"action":"browser_extension_set_input_files","input_kind":"browser","secret_input":false,"authorization_category":"external_effect","browser_origin":"https://..."}`,
   inspect the fresh `snapshot` for `role: "file_input"` / `actions: ["set_input_files"]`,
   and call `browser_extension_call` with `method: "set_input_files"` and
   `params: {"snapshot_id": "...", "ref": "...", "files": ["/abs/path"]}`.
   Password fields remain a trusted human boundary (`sensitive: true`,
   `trusted_human_required`).
6. For automated unpacked extension upgrades (keeping a stable Extension ID
   with `silent_sideload: false`), run `dcc-cua browser-extension update --browser
   chrome|edge|firefox --apply` (which SHA-256 verifies the official release or
   `--source-dir` bundle, checks MV3 minimal permissions, and atomically swaps
   the managed directory), then call `browser_extension_call` with
   `method: "reload_extension"` (`extension_reload_v1`) to hot-reload without
   visiting `chrome://extensions/`. Signed store installs also auto-reload via
   `onUpdateAvailable` when idle.

The extension-owned `browser_dom` route requires that explicit pairing and a
successful versioned Native Messaging handshake. Never infer installation from
the native dcc-cua version, and never fall back to CDP after an extension
permission, origin, pairing, identity, or protocol failure. The Host manifest
must advertise `browser_provider:extension.v1`; otherwise treat the extension
as unavailable rather than partially active.

## Machine-readable command failures

Parse stdout for both success and failure from one-shot CLI commands. A normal
command failure returns a non-zero exit code and exactly one JSON envelope such
as `{"success":false,"error":{"code":"command_failed","message":"dcc-cua could not complete the command"}}` on
stdout. Do not merge stderr into stdout: stderr is reserved for fixed safe
process diagnostics and never carries a duplicate envelope. Long-lived
`host-jsonl`, Native Messaging, and MCP routes retain their own framed stdout
protocols. Treat the one-shot error identity as deliberately lossy: codes are
bounded local categories and messages are fixed, so raw command/option text,
error strings, paths, arguments, tokens, and remote payloads are never public.

For an accessibility surface, use the identity returned by discovery:

```powershell
dcc-cua list --app maya.exe --on-screen
dcc-cua profile --id maya --pid $pid --window-id $hwnd --surface home --query new_scene
dcc-cua profile --id maya --pid $pid --window-id $hwnd --surface home --query new_scene --action click --activate
```

If `ue/fab/download` is unavailable, its declared fallback is
`fab/launcher_download`. Rebind Epic Games Launcher and continue through its
`visual_fallback` surface; the profile does not launch the application or click
for the agent. Destructive downloads and trusted confirmations still require
their explicit task grants.

After `browser_download` completes, consume its verified `file_path` or
`artifact_ref` directly when present; completion alone does not prove a location.
`stored_filename` identifies the actual artifact;
`suggested_filename` is separate display metadata and may be `null` with an
`unavailable` or `invalid` status. Never derive a destination path or rename a
file from that suggestion. The reported MIME type comes from the stored bytes.

## Long tasks and safety boundaries

Represent long work as checkpoints such as `discover → bind → act → verify →
next checkpoint`, with a deadline for each stage. On `desktop_unavailable`, a
disconnected session, policy/authorization failure, or `user_interrupted`, stop
the current stage and recover the environment before retrying; do not switch to
another input technology.

### Resumable code plans

Import [checkpoint_plan](scripts/checkpoint_plan.py) from the skill's `scripts`
directory. Declare `Plan(id, binding, lanes, batches)` with ordered `Batch(id,
actions)` values and `Action(id, lane, payload)` IDs unique across all lanes
and batches. Use named lanes for independent work and JSON objects for payloads.
Bind `Binding(process_id, window_handle, document_id)` to the exact target and
an app-proven identity for the open document instance. Preserve that identity
across MCP reconnects and distinguish a reopened or replaced document.

Call `run_plan(plan, checkpoint_path, dispatch=dispatch, readback=readback)`.
`dispatch(binding, batch_id, actions)` receives one ordered tuple for a guarded
attempt across lanes, including a subset on recovery. Keep the caller's existing
authorization, fresh observation, and target/document checks at dispatch. Keep
connection-scoped task IDs and observation references in the live callback.
Raise on a dispatch failure. `readback(binding, actions)` is read-only and receives
all journaled actions on resume, including verified history. After dispatch,
completion requires one fresh readback confirming every action together. An
empty tuple requests a binding check. Both callbacks return `Readback(observed_binding,
{action_id: Proof(status, evidence)})` covering every requested ID. Use `applied`
or `not_applied` only with positive app evidence in a nonempty JSON object. A
`not_applied` proof must rule out partial effects and outstanding delivery.
Use `unknown` or `in_flight` when the app cannot establish a settled outcome.

Use one checkpoint path per plan and bound document on a local filesystem,
with an existing parent directory. The `.lock` suffix is reserved for sidecars.
Keep the sidecar in place. The coordinator records intent before dispatch,
stops at the first failure, and
returns the completed journal on success. Resume with the same declaration and
path after recovery. Verified IDs are skipped after fresh confirmation. Any
unresolved ID raises `CheckpointBlocked`, and retry preserves each lane's action
order. A competing coordinator raises `CheckpointBusy` before any callback.

The Host-owned execution frame (`execution_frame`) and structured status
(`visible`, `healthy`, `target_frame_visible`, `interrupted`, and
`banner.managed_by="dcc-buddy"`) are returned by the Host so users and agents can
verify that control is active while `dcc-buddy-daemon` renders any visual companion
overlay externally. Exact-window WGC frames intentionally contain only the target
window; external overlays (`dcc-buddy-daemon`) are yielded (`YieldOverlay`) and
excluded (`WDA_EXCLUDEFROMCAPTURE`) from those PNG pixels. Visual companion
presence must not be painted into game content or synthesized by the client.

For native capture overlays that obscure an otherwise exact foreground/focused
main window, the owner can independently enable
`allow_native_capture_popup_keyboard` on its pixels task. Read the bounded
`get_window_state.native_capture_popup_inventory`, explicitly select at most
eight exact transient HWNDs with snapshot's
`native_capture_popup_window_handles`, and inspect every separately labeled
overlay image. The root image remains redacted. Use only a granted keyboard
action and the latest root observation within five seconds; every attempt
consumes the private composite proof. Missing, foreign, changed or unselected
occlusion is refused before input. Only the final read-only check after balanced
release can accept resized geometry in the same fully proven popup episode.
The input target stays the main root and pointer rules
stay unchanged. See [the agent plugin contract](../../docs/agent-plugin.md#explicit-native-capture-popup-observations).
