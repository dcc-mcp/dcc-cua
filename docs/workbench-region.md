# One-time local workbench guidance

This Windows-only DCC-MCP ui-control route points to the exact 智能机器人 caption in a user-confirmed part of the visible application list. It accepts no input actions. The user opens the entry and handles configuration, authorization and credentials. Never use an OCR box as a click target.

## Adapter contract

Verify the pinned local executable and require `workbench_region_v1` in `manifest.host.capabilities`. Use one persistent `task-jsonl --via local` process. Remote endpoints, generic MCP calls, workflows and other observation or action methods cannot join this grant.

1. Start only on a fresh user request for this specific local inspection. Require the ordinary, foreground WXWork.exe main window with class WeWorkWindow. Verify and report the returned provider, runtime, PID and HWND before inspection.
2. Send prepare once. Require `result.structuredContent.ok=true`, `status=ready`, `coordinate_space=physical_desktop_pixels`, a fresh `region_ref`, `ttl_ms=60000` and `safe_bounds`. Prepare does not copy pixels.
3. Let the person explicitly select an unobscured patch of the visible workbench application list. The adapter must obtain this gesture and confirmation locally. It must never derive approval from chat text, a timer, a previous selection or the mere existence of a suggested area. Stop if the page or the absence of private content is uncertain.
4. Remove the selection and coach overlays before submitting locate. Require the unchanged window, focus, DPI, process lifetime and frame. Send one rectangle in signed physical virtual-desktop pixels. The example numbers below are placeholders. Do not scale physical positions a second time.
5. On a unique result, render an inert callout within the same window. Remove it on focus, page, window or geometry change. Always stop the task and verify cleanup. On failure or interruption, stop without automatic retry.

```jsonl
{"id":1,"name":"start_task","arguments":{"application_label":"企业微信","surface":"window","target_process_id":123,"target_window_handle":456,"observation_mode":"semantic","navigation_profile":"wecom_workbench_robot_region","allowed_methods":["workbench_region_prepare","workbench_region_locate"],"allowed_actions":[]}}
{"id":2,"name":"dcc_cua_task_call","arguments":{"task_id":"<task_id>","method":"workbench_region_prepare","params":{}}}
{"id":3,"name":"dcc_cua_task_call","arguments":{"task_id":"<task_id>","method":"workbench_region_locate","params":{"region_ref":"<fresh_uuid>","user_confirmed":true,"bounds":{"x":-810,"y":280,"width":440,"height":240}}}}
{"id":4,"name":"stop_task","arguments":{"task_id":"<task_id>"}}
```

The outer `safe_bounds` excludes client margins for the sidebar, title and search area, right edge and footer. It is never itself an eligible selection. A unique named tab or toolbar can further restrict the patch through `candidate_bounds`. If present, require containment within **both** rectangles. Without an identified container the person must explicitly draw the application-only rectangle. Minimum size is 32 × 12 pixels, maximum side 4096 pixels, maximum area 1,500,000 pixels. Do not include chats, menus, popup windows, input controls or private fields. User confirmation is supplied by the trusted adapter. The Host cannot independently determine page semantics from opaque, custom-drawn controls.

The Host checks ownership, focus, popup state, visible input and password controls, child windows and occlusion before copying. A foreign-process child intersecting the patch blocks the operation. The capture uses only the exact client DC with the requested source offset and a same-sized in-memory DIB. Windows OCR requires a local Simplified Chinese engine. There is no screenshot serialization, network recognition, full-window capture or text response. The DIB and application-owned temporary recognition buffers are cleared after use.

Example successful structured content follows.

```json
{"ok":true,"status":"hint_only","bounds":{"x":-760,"y":340,"width":80,"height":18},"coordinate_space":"physical_desktop_pixels","click_allowed":false,"automatic_retry":false}
```

Treat `missing`, `ambiguous`, `region_refused`, `ocr_unavailable`, interruption, authorization failure or any unknown response as a stop. A negative result cannot establish that the entry is absent. Some fonts, sizes, clipping and GPU-rendered surfaces may yield no usable result. Neither a hint nor a region reference can authorize [semantic navigation](scoped-navigation.md).

## Isolated Windows build and headless verification

Use the pinned source revision and locked dependencies. The offline commands assume the dependencies are already available. The separate engine test uses synthetic captions and requires Microsoft YaHei UI and local Simplified Chinese OCR. It never accesses a real application window.

```powershell
$env:CARGO_TARGET_DIR = Join-Path $PWD 'target'
$env:CARGO_PROFILE_DEV_DEBUG = '0'
$env:CARGO_BUILD_JOBS = '6'
$env:DCC_CUA_HOME = Join-Path $env:CARGO_TARGET_DIR 'test-cua-home'
$env:DCC_CUA_NO_UPDATE_CHECK = '1'
$env:DCC_MCP_DISABLE_UPDATE_CHECK = '1'
vx cargo test --locked --offline --lib -p dcc-cua-cli -p dcc-cua-host -p dcc-cua-core -p dcc-cua-platform-windows -- guide_tests guide:: observation_only_authorization_ public_tool_schema_advertises_closed_pixel_actions task_call_scope_rejects_methods_not_declared_by_the_agent task_call_schema_advertises_scoped_diffing_params accessibility_snapshot_params_are_validated minimize_cannot_escape_declared_method_scope_or_start_fence navigation_tests workbench_region workbench_ocr::tests
if ($LASTEXITCODE -ne 0) { throw 'Checks failed' }
vx cargo test --offline --locked --lib -p dcc-cua-platform-windows -- workbench_ocr::tests::offline_synthetic_caption --ignored --exact
if ($LASTEXITCODE -ne 0) { throw 'Local OCR check failed' }
vx cargo build --offline --locked -p dcc-cua-cli --bin dcc-cua
if ($LASTEXITCODE -ne 0) { throw 'Build failed' }
$dir = New-Item -ItemType Directory -Force -Path .\target\workbench-region
$exe = Join-Path $dir.FullName 'dcc-cua.exe'
Copy-Item -LiteralPath .\target\debug\dcc-cua.exe -Destination $exe
Get-FileHash -Algorithm SHA256 -LiteralPath $exe
(& $exe manifest | ConvertFrom-Json).host.capabilities -contains 'workbench_region_v1'
```
