# Window-scoped navigation guidance on Windows

Use this read-only task when a person will click a known navigation control.
The embedding must authorize the exact PID, HWND and fixed labels with roles.
Supply only public navigation labels. Keep account details and credentials out of requests.
The adapter owns the visual indicator. The person retains all input.

## Build and negotiate

From the repository root on Windows with MSVC, the Windows SDK and the workspace Rust toolchain, run these PowerShell commands in a dedicated shell.

```powershell
$env:CARGO_TARGET_DIR = Join-Path $PWD 'target'
$env:CARGO_PROFILE_DEV_DEBUG = '0'
$env:CARGO_BUILD_JOBS = '8'
$env:DCC_CUA_HOME = Join-Path $env:CARGO_TARGET_DIR 'test-cua-home'
$env:DCC_CUA_NO_UPDATE_CHECK = '1'
$env:DCC_MCP_DISABLE_UPDATE_CHECK = '1'
vx cargo test --locked --lib -p dcc-cua-cli -p dcc-cua-host -p dcc-cua-core -p dcc-cua-platform-windows -- guide_tests guide:: observation_only_authorization_ public_tool_schema_advertises_closed_pixel_actions task_call_scope_rejects_methods_not_declared_by_the_agent task_call_schema_advertises_scoped_diffing_params accessibility_snapshot_params_are_validated minimize_cannot_escape_declared_method_scope_or_start_fence
vx cargo build --locked -p dcc-cua-cli --bin dcc-cua
$exe = Join-Path $env:CARGO_TARGET_DIR 'debug\dcc-cua.exe'
Get-FileHash -Algorithm SHA256 -LiteralPath $exe
$manifest = & $exe manifest | ConvertFrom-Json
if ($manifest.host.capabilities -notcontains 'guide_target_v1') { throw 'Guide unavailable' }
```

Pin the absolute executable path in the DCC-MCP ui-control adapter. Check the capability even when runtime versions match. Start that same executable with `task-jsonl --via local` on the interactive desktop. Keep one process and one connection through cleanup. The local Host negotiates `guide_target_v1` again before opening the session. Auto routing, remote endpoints and resident Hosts are refused. No service installation or PATH changes are needed.

## Task protocol

The lines below show the message shapes. Send them individually. Substitute the authorized window identifiers and the actual returned task ID. Check `result.isError` and `result.structuredContent` for each reply.

```jsonl
{"id":1,"name":"start_task","arguments":{"application_label":"Example","surface":"window","target_process_id":123,"target_window_handle":456,"observation_mode":"semantic","allowed_methods":["guide_target"],"allowed_actions":[],"guide_targets":[{"name":"工作台","roles":["button","tab_item","list_item"]},{"name":"智能机器人","roles":["button","list_item","hyperlink"]}]}}
{"id":2,"name":"dcc_cua_task_call","arguments":{"task_id":"<task_id>","method":"guide_target","params":{"index":0}}}
{"id":3,"name":"dcc_cua_task_call","arguments":{"task_id":"<task_id>","method":"guide_target","params":{"index":1}}}
{"id":4,"name":"stop_task","arguments":{"task_id":"<task_id>"}}
```

1. Require a started task. Verify and report `provider=dcc-cua runtime=<runtime_version> pid=<target.process_id> hwnd=<target.window_handle>` before querying.
2. Use zero-based indices. Accept 1–4 distinct exact labels of 1–64 characters each. Each label has a nonempty set of roles from `button`, `tab_item`, `list_item`, `hyperlink`, `menu_item` and `tree_item`. A single native predicate covers all roles, so two matching controls are ambiguous even across roles.
3. Render only for a successful unique result on the still-bound foreground window. Use signed physical virtual-desktop coordinates and keep the indicator within the target. Remove it when the window moves, loses focus or the step changes. Wait for the person to navigate before querying the next index.
4. Stop on failure, interruption or handoff to credential entry. Always issue `stop_task` for an opened task and check cleanup. Never fall back to snapshots or input. Verify completion separately in the client.

Example successful `result.structuredContent` follows.

```json
{"ok":true,"status":"unique","coordinate_space":"physical_desktop_pixels","bounds":{"x":-100,"y":200,"width":80,"height":32}}
```

Missing, ambiguous and unavailable results have `ok=false` and no bounds. Treat all errors and malformed replies as unavailable. The UIA worker has a 1,800 ms publication deadline. A blocked provider may finish later. Its reply is discarded and the worker slot stays occupied until the thread exits. Allow additional transport and session startup time.

The Host checks the task lease, observation permission, Escape fence, PID, HWND and native instance including process creation time. It queries UIA beneath the exact window, filters by process, non-password control, name and role, and requires one enabled, on-screen match with positive bounds inside the visible frame. Custom-drawn or cross-process controls may be unavailable. The route requests no screenshots, text values, window captions, unfiltered control trees or action patterns. It mints no observation, element or input tokens.
