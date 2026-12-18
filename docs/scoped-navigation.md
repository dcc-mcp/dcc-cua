# Scoped navigation on Windows

Use the DCC-MCP ui-control adapter with an explicit navigation authorization and the pinned local runtime. Reuse the build instructions in [Window-scoped guidance](guide-target.md). Require `scoped_navigation_v1` in `manifest.host.capabilities`. Use one `task-jsonl --via local` connection. Existing read-only guide leases remain ineligible for input.

The only current profile is `wecom_workbench_robot`. It admits an exact authorized WXWork.exe or WeCom.exe main window. The adapter owns any separately authorized foreground transition. No navigation method activates or restores a window. The profile fixes step 0 to 工作台 and step 1 to 智能机器人. Never send credentials. The caller must stop before creation, configuration, authorization, sending or credential entry.

Run the focused headless checks from the same PowerShell build shell.

```powershell
vx cargo test --locked --lib -p dcc-cua-cli -p dcc-cua-host -p dcc-cua-core -p dcc-cua-platform-windows -- guide_tests guide:: observation_only_authorization_ public_tool_schema_advertises_closed_pixel_actions task_call_scope_rejects_methods_not_declared_by_the_agent task_call_schema_advertises_scoped_diffing_params accessibility_snapshot_params_are_validated minimize_cannot_escape_declared_method_scope_or_start_fence navigation_tests
```

The fixture tests cover protocol validation, authority isolation and reference consumption. They do not activate a live window or establish which controls a particular client version exposes.

Use the following message shapes sequentially. Substitute the actual PID, HWND, task ID, and the most recent reference for each step. After startup, verify the returned binding and report provider, runtime, PID and HWND before observing or delivering input.

```jsonl
{"id":1,"name":"start_task","arguments":{"application_label":"企业微信","surface":"window","target_process_id":123,"target_window_handle":456,"observation_mode":"semantic","navigation_profile":"wecom_workbench_robot","allowed_methods":["navigation_observe","navigation_click"],"allowed_actions":[{"action":"navigation_click","input_kind":"navigation","authorization_category":"navigation","secret_input":false}]}}
{"id":2,"name":"dcc_cua_task_call","arguments":{"task_id":"<task_id>","method":"navigation_observe","params":{"index":0}}}
{"id":3,"name":"dcc_cua_task_call","arguments":{"task_id":"<task_id>","method":"navigation_click","params":{"index":0,"target_ref":"<first_ref>"}}}
{"id":4,"name":"dcc_cua_task_call","arguments":{"task_id":"<task_id>","method":"navigation_observe","params":{"index":1}}}
{"id":5,"name":"dcc_cua_task_call","arguments":{"task_id":"<task_id>","method":"navigation_click","params":{"index":1,"target_ref":"<second_ref>"}}}
{"id":6,"name":"stop_task","arguments":{"task_id":"<task_id>"}}
```

Check `result.isError` and `result.structuredContent` after every call. A successful observation has `ok=true`, `status=unique`, `target_ref`, `ttl_ms=3000`, `coordinate_space=physical_desktop_pixels` and signed physical desktop bounds. Only the fresh reference can authorize its own index. Re-observation replaces the previous reference. A successful click reports `status=dispatched` and `verified=false`. Verify the destination independently. Wait for the transition before observing the next step. Stop and release the task on any error, ambiguity, loss of focus, interruption or uncertain outcome. Never retry a click automatically.

The first step requires the second label to be absent before navigation. UIA filters descendants of the bound HWND by PID, exact label, non-password status and navigation role. Supported controls include buttons, links, menu and tree items, list items and tabs. Custom and toolbar controls need invoke/selection capability or an eligible MSAA role through the UIA LegacyIAccessible bridge. No accessibility tree or label values are read back. Failure to obtain an unambiguous enabled on-screen match, runtime ID or provider clickable point stops the operation. The fresh query must agree with the previous runtime ID, role, point, geometry and window instance. The guarded native dispatcher checks foreground, point visibility, occlusion and input readiness. No raw coordinates, free-form labels or additional actions can be specified in this profile.

There is no visual fallback. A crop after full-window capture would already have acquired protected content. A narrow strip alone does not prove that the current layout excludes conversations or credentials. Return control to the person when the application exposes no safe accessibility target.
