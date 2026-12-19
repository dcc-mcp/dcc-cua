---
name: cua-cli
description: >-
  Default general dcc-cua control skill for exact-window DCC, browser, form,
  native application, and independent background UI tasks. Automatically route
  complex or dependent workflows through bounded decision programs, reuse an
  existing live process, window, and document, serialize work on the same
  document, parallelize explicitly isolated targets, and preserve evidence for
  resume. Use for arbitrary dcc-cua tasks and for continuing an existing
  application window.
license: MIT-0
metadata:
  dcc-mcp:
    dcc: computer-use
    layer: infrastructure
    compatibility: dcc-cua 0.2+ on Windows, macOS, or Linux.
    version: "0.6.1"
    search-hint: "default general dcc-cua arbitrary complex workflow automatic bounded decision programs existing-window reuse task journal process launch identity PID HWND document lease renewal no relaunch same-document serialization parallel isolated browser DOM form independent background controls shared native focus checkpoint evidence resume UIA execution frame dcc-buddy yield-overlay voxy companion custom skin codex pet paired-tab file upload"
    tags: "computer-use, ui-control, infrastructure, dcc-buddy, voxy"
---

# General DCC-CUA router

## Runtime installation prerequisite

Installing this plugin or skill only installs instructions and integration
metadata; it does **not** include the `dcc-cua` runtime binary. Before using
this route, install the runtime and make the `dcc-cua` executable resolvable
from `PATH` (or another supported runtime location). On a fresh machine,
download the runtime from the releases below or install it
with `dcc-mcp-cli components ensure dcc-cua` (also available as
`dccmcp components ensure dcc-cua`). If it is already installed, use
`dcc-cua update --apply` for an in-place update. The `dcc-mcp-cli` executable is
distributed with `dcc-mcp-core` releases, while the `dcc-cua` runtime and its
per-target `dcc-cua-install-manifest-<target>.json` are published in the
[dcc-cua GitHub releases](https://github.com/dcc-mcp/dcc-cua/releases).

Use this installed skill as the default entry point for general application UI
work. It applies to DCC interfaces, browsers, forms, native applications, and
independent background controls. Workflow-specific skills add guidance only
after this routing policy has selected the exact target and operating mode.

Use the project-owned DCC-CUA path whenever the task requires UI control. Use
an available typed DCC-MCP tool or an explicit application gesture adapter when
it directly expresses the operation, then verify the typed result. Do not fall
back to generic Computer Use or a browser-side control skill.

For a task that explicitly asks for native UI modeling or hand-built artifact
work, native UI is the required path. A typed geometry operation may support
inspection or an explicitly requested scripted or batch route, but it must not
replace the requested UI gestures or their evidence.

Before the first observation or input, report
`provider=dcc-cua runtime=<version> pid=<pid> hwnd=<hwnd>` for the bound target.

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

## Recognize complex work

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

Use a bounded decision program automatically when the next actions depend on
repeated observations, the task spans targets or documents, or several UI and
typed routes must be coordinated. The user does not need to request a program,
parallel worker, or checkpoint.

The following are ordinary DCC-CUA tasks for this skill, not exceptions that
require a modeling-specific workflow:

- Browser navigation, DOM inspection, and form entry.
- Native DCC menus, dialogs, viewport gestures, and numeric controls.
- Independent Windows background UIA edits or non-focus browser controls when
  the Host advertises the required concurrency.
- Continuation of a live application window and its current document.

## Reuse the live target

1. Inspect the local task journal and discover the current application target
   before considering a launch. Match the recorded instance or process launch
   identity, PID, HWND, and open document against live application state.
2. Reuse the existing exact window. Renew its task lease or create a newly
   authorized task for that same live window, then take a fresh observation.
3. Treat a CUA session registry count of zero as insufficient evidence that a
   window is absent. An existing exact window with a matching journal entry
   remains eligible and must not trigger a replacement launch.
4. Distinguish an attached application from a runtime-created instance. A CUA
   launch returns a runtime-owned process identity, PID, and HWND. Carry that
   identity and the current document forward through related steps.
5. Do not open another GUI to retry a failed step. A different instance or
   document is a new decision boundary and must be explicitly within scope.

Use `start_task`, then `get_window_state`, then a bounded observation and action
plan against that exact target. For same-document production continuation, do
not run a new-document test fixture or modeling launcher.

## Keep one task connection

Agents use `dcc-cua mcp-server`. A terminal script may use
`dcc-cua task-jsonl` only when the installed runtime advertises it. Inspect
`dcc-cua manifest` and the command help before selecting the terminal path. A
compatibility version in this skill does not prove that `task-jsonl` exists. If
the runtime does not advertise it, use `mcp-server` or update the runtime.

Keep one `mcp-server` or `task-jsonl` process open from `start_task` through all
observations, actions, readbacks, and `stop_task`. Task IDs and observation,
element, browser, and window-state references are connection-scoped. They
cannot cross a disconnect or be reused by another connection.

For `task-jsonl`, send one `{id,name,arguments}` object per line. Match every
reply to its request ID and check protocol errors plus `result.isError` before
reading `result.structuredContent`. Both surfaces expose the same
`start_task`, `get_window_state`, bounded task calls, and `stop_task` lifecycle
on their original connection.

When running from a non-interactive terminal while a resident Host is active on
the user's interactive desktop, pass `--via auto` (or `--via host`) so
discovery and task sessions route cleanly through the resident Host.

After a reconnect, create a new authorized task for the same verified live
process, window, and document, then obtain a fresh observation. The local task
journal can preserve native target identity across connections. It cannot make
the old task or opaque references resumable.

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

## Bound the decision program

The packaged executable coordinator is
[checkpoint_plan.py](scripts/checkpoint_plan.py).
Import its `Binding`, `Action`, `Batch`, `Readback`, and `run_program` contracts
from the installed bundle. The caller supplies readback, decision, and dispatch
callbacks for the current task. Do not copy the helper into a task document.

- Declare at most 64 named actions in one batch and at most 64 batches in one
  program.
- Derive each next batch from a fresh application readback. Stop at visual,
  creative, destructive, or otherwise unresolvable decisions.
- Journal the binding, epoch, decision facts, declared actions, and planned
  evidence before dispatch.
- Require application readback after delivery. Record each action as verified,
  not applied, in flight, or unknown. Report queued or otherwise unsettled
  delivery as in flight or unknown. Report not applied only after delivery has
  settled and application evidence confirms that the action had no effect.
- Revalidate the action's stable target or selection identity immediately
  before delivery. Process, window and document identity alone cannot prevent
  a pending action from being applied to a newly selected object.
- If a planned batch no longer matches its frozen facts, stop without
  dispatching or silently regenerating that batch. Reconcile the settled
  proofs, preserve completed batch identities, and start a new program when
  the result requires a new decision.
- If the 64-batch ceiling is reached, confirm the last verified checkpoint,
  take a fresh readback, and start a new program with a new ID and checkpoint
  directory while carrying forward completed batch identities.
- Do not replay an in-flight or unknown action. Reconcile its actual effect on
  the same target before deciding whether more input is authorized.

A navigation or submission that replaces the document ends the current
program. Verify the destination, bind the new document identity, and start a
new program. Do not continue dispatching against the old document.

The explicit fresh-fixture demo for Blender is documented in the installed
`dcc-backpack-modeling` skill's `references/native-ui.md` under "Run the
isolated Task JSONL acceptance fixture". It launches new Blender documents for
an isolated test. It is not production continuation guidance and must not be
run to retry work in an existing scene.

## Parallelize only isolated domains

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

When the Host supports scheduling, park dependent requests on completion
events. Do not poll an Agent, send a model prompt or hold an input grant
while waiting. Wake only on verified completion. Recheck current authority,
target, document and fresh controls after waking. A failed, interrupted or
uncertain predecessor stops dependent work. Treat a held key or multi-contact
gesture as one foreground turn until all releases are confirmed. Never
emulate missing touch support with concurrent clicks.

Workers may plan concurrently. They may execute UI work concurrently only when
each worker has its own exact PID or window and browser-tab binding, persistent
connection, checkpoint, and isolated application state. The Host must advertise
the required concurrency.

Serialize every UI step that targets the same live document, including
independent background controls that can mutate shared application state.
Foreground gestures, held keys, active-tab changes, focused form entry, modal
flows, and a dependent background operation run in order in one persistent
session. Keep a selection and its commit on the same worker.

Treat explicit isolation as a separate decision. It must bind a distinct
document or desktop and verify that no shared focus, transaction, or
application-global state remains.

## Preserve evidence for resume

Persist enough evidence to resume without guessing. Required evidence includes
the target provider, runtime, PID, HWND, document identity, connection lifetime,
batch ID, action receipt, and independent application proof.

On resume, revalidate the same live binding and compare the recorded facts with
a fresh readback before dispatch. Verified work remains completed. Not-applied
work may be reconsidered. Unknown or in-flight work blocks replay until the
application establishes a settled result.

## Visual Companion (`dcc-buddy`)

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
  input actions emit session-attributed `Interaction` (`type|click|long_press|drag|scrub`).
- **Zero-cost headless no-op (`< 2 ns`)**: When `dcc-buddy-daemon` is absent or
  `DCC_BUDDY_DISABLE=1` is set, all client hooks inside `dcc-cua-host` no-op in
  `< 2 ns` with zero blocking and no legacy in-process cursor/banner fallback.
- **Headless CI / Docker / Cloud Personal Agent containers**: In headless CI,
  Docker, SSH, or cloud personal-agent containers without a desktop display, do
  **not** install or start `dcc-buddy-daemon`; `dcc-cua-host` automatically
  degrades to a `< 2 ns` zero-cost no-op (or set `DCC_BUDDY_DISABLE=1`).
- **Atomic `YieldOverlay` 15 ms handoff**: Before every `pixels_only` or desktop
  pixel capture, `dcc-cua-host` calls `YieldOverlay` (`15 ms` timeout budget,
  `500 ms` auto-restore TTL) and invokes `RestoreOverlay` via RAII drop guard
  right after capture so zero-trust screenshots stay clean alongside
  `WDA_EXCLUDEFROMCAPTURE`.
- **Open skins & Codex Pet interop**: `dcc-buddy-daemon` honors `DCC_CUA_SKIN`,
  `.dcc-mcp/cua-skin.json`, `~/.dcc-mcp/cua-skin.json`, and `--skin <...>`.
- **Fire-and-forget Protocol v2 stream** (never sleep/block on animations):
  - `dcc-buddy emit --session lead --role lead --status busy --detail "Smooth SubD 2"`
  - Or write Protocol v2 JSONL to `\\.\pipe\dcc-buddy-v1` (Unix `~/.dcc-mcp/buddy.sock`):
    `SessionStart`, `Status`, `Interaction`, `Orav`, `Focus`, `Spotlight`, `SessionEnd`.
  Keep quick read-only probes (`list`, `apps`, `doctor`) silent unless requested.

## Paired-tab browser auto-pairing and file uploads

Read [browser setup](references/BROWSER_SETUP.md) before treating a missing or
unpaired extension as a blocker. Explain its benefits and request any missing
installation authorization once, then automatically configure the bridge,
perform supported exact-tab pairing and verify an approved harmless test. Reuse
existing authorization. For public browsing without a login dependency, an
advertised task-owned isolated browser remains available independently.

For user-authorized pairing on an exact logged-in tab without manual toolbar
clicks, request the independent exact-origin scope
`{"action":"browser_extension_pair","input_kind":"browser","secret_input":false,"authorization_category":"external_effect","browser_origin":"https://..."}`
and call `browser_extension_pair` with `{"expected_origin":"https://..."}`.
The runtime verifies the active address bar (`OmniboxViewViews`) matches the
authorized origin before clicking the extension button, and fails closed if the
resulting `pairing.origin` mismatches.

For user-authorized file uploads on paired logged-in browser tabs (including
visually hidden `<input type="file">` controls), request the independent
exact-origin scope
`{"action":"browser_extension_set_input_files","input_kind":"browser","secret_input":false,"authorization_category":"external_effect","browser_origin":"https://..."}`,
inspect a fresh paired-tab `snapshot` for `role: "file_input"` and
`actions: ["set_input_files"]`, and call `browser_extension_call` with
`method: "set_input_files"` and `params: {"snapshot_id": "...", "ref": "...", "files": ["/abs/path"]}`.
Password fields remain strictly `sensitive: true` and `trusted_human_required`.
For automated unpacked extension upgrades without silent sideloading, stage
verified bundles with `dcc-cua browser-extension update --browser chrome --apply`
and hot-reload via `browser_extension_call` `method: "reload_extension"`.

## Hand off workflow-specific work

Use the installed `dcc-backpack-modeling` skill only when the request actually
asks to rebuild or audit the three showcase backpacks. Use a model-quality skill
only when the request asks to assess an existing model's quality. These skills
add domain techniques. They do not replace this general router's target reuse,
connection, concurrency, and evidence rules.
