# Scoped navigation on Windows

For the independent application-grid route, read [Opening the Smart Robot entry from the workbench](workbench-auto.md).

Use the DCC-MCP ui-control adapter with an explicit navigation authorization and the pinned local runtime. Reuse the build instructions in [Window-scoped guidance](guide-target.md). Require `scoped_navigation_v1` in `manifest.host.capabilities`. Use one `task-jsonl --via local` connection. Existing read-only guide leases remain ineligible for input.

The two-step profile is `wecom_workbench_robot`. It admits an exact authorized WXWork.exe or WeCom.exe main window. The adapter owns any separately authorized foreground transition. No navigation method activates or restores a window. The profile fixes step 0 to 工作台 and step 1 to 智能机器人. Never send credentials. The caller must stop before creation, configuration, authorization, sending or credential entry.

## Start from an already open workbench

Require `scoped_navigation_bot_v1`. Use a fresh `wecom_workbench_robot_only` task for the ordinary, unowned WXWork.exe main window (WeWorkWindow). Only index 1 is legal. This profile never activates the window or dispatches index 0. It cannot consume an earlier task's reference.

For location without input, request only `navigation_observe` with `allowed_actions: []`. To opt into the optional child-host flags, require `scoped_navigation_host_diagnostics_v1` and explicitly set `host_diagnostics` on that observation.

```jsonl
{"id":1,"name":"start_task","arguments":{"application_label":"企业微信","surface":"window","target_process_id":123,"target_window_handle":456,"observation_mode":"semantic","navigation_profile":"wecom_workbench_robot_only","allowed_methods":["navigation_observe"],"allowed_actions":[]}}
{"id":2,"name":"dcc_cua_task_call","arguments":{"task_id":"<task_id>","method":"navigation_observe","params":{"index":1,"host_diagnostics":true}}}
{"id":3,"name":"stop_task","arguments":{"task_id":"<task_id>"}}
```

The optional `host_diagnostics` object contains only `has_same_process_child` and `has_other_process_child`. These booleans describe native child HWNDs, including descendants. They cannot establish which process provides a specific label. The lookup stays in the bound PID. A negative match may still carry the flags. A click-capable task cannot request them.

Only after independent, explicit authorization for opening the second entry, use this separate task. Check each reply before continuing. The binding, cleanup, timeout and handoff rules below also apply.

```jsonl
{"id":1,"name":"start_task","arguments":{"application_label":"企业微信","surface":"window","target_process_id":123,"target_window_handle":456,"observation_mode":"semantic","navigation_profile":"wecom_workbench_robot_only","allowed_methods":["navigation_observe","navigation_click"],"allowed_actions":[{"action":"navigation_click_bot","input_kind":"navigation","authorization_category":"navigation","secret_input":false}]}}
{"id":2,"name":"dcc_cua_task_call","arguments":{"task_id":"<task_id>","method":"navigation_observe","params":{"index":1}}}
{"id":3,"name":"dcc_cua_task_call","arguments":{"task_id":"<task_id>","method":"navigation_click","params":{"index":1,"target_ref":"<fresh_ref>"}}}
{"id":4,"name":"stop_task","arguments":{"task_id":"<task_id>"}}
```

The runtime requires a single selected or pressed 工作台 control on the left navigation rail. The unique bot control must belong to the named workbench navigation container and expose invoke or unselected selection-item support. The active item, target, ancestor identities, roles, geometry and provider point must remain stable at delivery. Without positive evidence, the result can only be a hint or a refusal. Do not replay the first step.

## Read-only hints

Require `scoped_navigation_hints_v1` as well as `scoped_navigation_v1`. Open a separate read-only task for manual navigation. Substitute the authorized PID and HWND, verify and report the binding, then use the returned task ID. Wait for the user to navigate before requesting the second index.

```jsonl
{"id":1,"name":"start_task","arguments":{"application_label":"企业微信","surface":"window","target_process_id":123,"target_window_handle":456,"observation_mode":"semantic","navigation_profile":"wecom_workbench_robot","allowed_methods":["navigation_observe"],"allowed_actions":[]}}
{"id":2,"name":"dcc_cua_task_call","arguments":{"task_id":"<task_id>","method":"navigation_observe","params":{"index":0}}}
{"id":3,"name":"dcc_cua_task_call","arguments":{"task_id":"<task_id>","method":"navigation_observe","params":{"index":1}}}
{"id":4,"name":"stop_task","arguments":{"task_id":"<task_id>"}}
```

Both read-only and click-authorized tasks can return the following `result.structuredContent`.

```json
{"ok":true,"status":"hint_only","click_allowed":false,"coordinate_space":"physical_desktop_pixels","bounds":{"x":-120,"y":68,"width":44,"height":28}}
```

Display a non-activating callout inside the bound window. Remove it on a step, foreground or geometry change. A hint never contains a reference. Never convert its bounds into input. If a click-authorized task receives a hint, hand control back to the user and stop that task.

Only the two built-in labels are eligible. The provider compares exact Name, or LegacyIAccessible.Name and HelpText when Name is empty. Text, Image, Pane, Group and Custom matches alone supply no input authority. The verifier checks up to two parent links for a bounded left navigation rail or a dedicated workbench container. Unrelated same-name matches, missing scope proof, foreign processes and invisible or protected controls cannot produce a usable rectangle. A matching child and parent can resolve to one control only when the parent independently satisfies the original action predicate, contains the label and belongs to the verified navigation area. The click rechecks the same ancestry, runtime identifiers, roles and geometry.

For step 0 the container must be a vertical rail near the left edge. It must have a toolbar, tab, menu or menu bar role, or be a pane, group or custom container explicitly named 导航栏. Step 1 requires a toolbar, tab, menu or menu bar explicitly named 工作台. A chat or general content panel with that name is insufficient. If these checks fail, leave the callout hidden and the user in control.

## Verification

On startup failure, `status=navigation_refused` keeps `automatic_retry=false`. The optional `refusal_stage` is limited to `scope`, `local_route`, `capability`, `profile_mismatch`, `target_unavailable`, `authorization`, `timeout`, `interrupted`, `host_startup` or `unavailable`. Treat an absent or unknown stage as a generic refusal. A failed start does not establish whether a navigation label exists. Only validate the returned target binding after a successful start.

Run the focused headless checks from the same PowerShell build shell.

```powershell
vx cargo test --locked --lib -p dcc-cua-cli -p dcc-cua-host -p dcc-cua-core -p dcc-cua-platform-windows -- guide_tests guide:: observation_only_authorization_ public_tool_schema_advertises_closed_pixel_actions task_call_scope_rejects_methods_not_declared_by_the_agent task_call_schema_advertises_scoped_diffing_params accessibility_snapshot_params_are_validated minimize_cannot_escape_declared_method_scope_or_start_fence navigation_tests
```

The Windows tests include an in-process UIAutomationCore fragment with no HWND, account or input. They translate the runtime's actual COM predicates to UiaFind conditions and validate native match count and physical rectangles. Run just this fixture with `vx cargo test --locked --lib -p dcc-cua-platform-windows guide::hints::tests::provider`. The test controls expose no working mutations. These tests do not cover a real window attachment, physical delivery or which labels a particular client exposes. An allocated empty Name can match the exact HelpText alias. A null Name and a label with a shortcut suffix can fail the comparison.

To keep earlier previews intact, use the following commands from the repository root in the same build shell. Pin the resulting absolute path and verify its capabilities before opening a task.

```powershell
$env:CARGO_TARGET_DIR = Join-Path $PWD 'target'
$env:CARGO_PROFILE_DEV_DEBUG = '0'
vx cargo build --locked -p dcc-cua-cli --bin dcc-cua
if ($LASTEXITCODE -ne 0) { throw 'Build failed' }
$dir = New-Item -ItemType Directory -Force -Path .\target\scoped-navigation-hints
$exe = Join-Path $dir.FullName 'dcc-cua.exe'
Copy-Item -LiteralPath .\target\debug\dcc-cua.exe -Destination $exe
Get-FileHash -Algorithm SHA256 -LiteralPath $exe
$manifest = & $exe manifest | ConvertFrom-Json
foreach ($cap in 'scoped_navigation_v1', 'scoped_navigation_hints_v1') {
    if ($manifest.host.capabilities -notcontains $cap) { throw "Missing $cap" }
}
```

## Explicit click permission

Use the following message shapes sequentially. Substitute the actual PID, HWND, task ID, and the most recent reference for each step. After startup, verify the returned binding and report provider, runtime, PID and HWND before observing or delivering input.

```jsonl
{"id":1,"name":"start_task","arguments":{"application_label":"企业微信","surface":"window","target_process_id":123,"target_window_handle":456,"observation_mode":"semantic","navigation_profile":"wecom_workbench_robot","allowed_methods":["navigation_observe","navigation_click"],"allowed_actions":[{"action":"navigation_click","input_kind":"navigation","authorization_category":"navigation","secret_input":false}]}}
{"id":2,"name":"dcc_cua_task_call","arguments":{"task_id":"<task_id>","method":"navigation_observe","params":{"index":0}}}
{"id":3,"name":"dcc_cua_task_call","arguments":{"task_id":"<task_id>","method":"navigation_click","params":{"index":0,"target_ref":"<first_ref>"}}}
{"id":4,"name":"dcc_cua_task_call","arguments":{"task_id":"<task_id>","method":"navigation_observe","params":{"index":1}}}
{"id":5,"name":"dcc_cua_task_call","arguments":{"task_id":"<task_id>","method":"navigation_click","params":{"index":1,"target_ref":"<second_ref>"}}}
{"id":6,"name":"stop_task","arguments":{"task_id":"<task_id>"}}
```

Check `result.isError` and `result.structuredContent` after every call. An actionable observation requires `ok=true`, `status=unique`, `click_allowed=true`, `target_ref`, `ttl_ms=3000`, `coordinate_space=physical_desktop_pixels` and signed physical desktop bounds. Only the fresh reference can authorize its own index. Re-observation replaces the previous reference. A successful click reports `status=dispatched` and `verified=false`. Verify the destination independently. Wait for the transition before observing the next step. Stop and release the task on any error, ambiguity, loss of focus, interruption or uncertain outcome. Never retry a click automatically.

The first step requires the second label to be absent before navigation. UIA filters descendants of the bound HWND by PID, exact label, non-password status and navigation role. Supported controls include buttons, links, menu and tree items, list items and tabs. Custom and toolbar controls need invoke/selection capability or an eligible MSAA role through the UIA LegacyIAccessible bridge. No accessibility tree or label values are read back. Failure to obtain an unambiguous enabled on-screen match, runtime ID or provider clickable point stops the operation. The fresh query must agree with the previous runtime ID, role, point, geometry and window instance. The guarded native dispatcher checks foreground, point visibility, occlusion and input readiness. No raw coordinates, free-form labels or additional actions can be specified in this profile.

These navigation grants have no automatic visual fallback. After releasing a task, only a separate user request can start [local workbench region guidance](workbench-region.md). A region hint grants no input.
