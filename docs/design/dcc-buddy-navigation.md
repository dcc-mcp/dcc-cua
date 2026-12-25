# DCC Buddy in-app navigation for dcc-cua

This Windows route is opt-in. It supports only the main window and six settings pages. It performs no native click, activation, text entry, arbitrary script, external navigation or settings mutation. A host must verify the result independently. A background UIA control may still activate its window when using the ordinary accessibility route.

## Binding

1. Generate an ephemeral random 32-byte capability. Pass its 64 hexadecimal digits in DCC_BUDDY_CUA_TOKEN only to the intended DCC Buddy launch and local dcc-cua host. Never include the capability in a tool call, command line, saved script or diagnostic output. Use a separate capability per instance. The desktop removes the value from its environment before spawning sidecars.
2. Resolve the main process and native window via dcc-cua inventory. In that task's local dcc-cua process set DCC_BUDDY_CUA_TARGET to the decimal PID and HWND separated by one colon. The background provider verifies pipe server PID, native ownership, protocol version, request ID and response target. The app checks the same target, token and revision on the local named pipe. Other windows continue to use their normal providers. The existing application must have opted in at launch.
3. Start a window task in semantic mode. Request get_window_state, accessibility_snapshot and execute_action with only a semantic click scope. Report provider, runtime, exact PID and HWND before the first observation or input. Keep the authorized connection open through stop_task.
4. Use a fresh accessibility_snapshot with scope all, max_nodes >= 7 and no diff. Require backend dcc_buddy_in_app. The root and six buttons are navigation capabilities, independent of localized labels. Select a single enabled button by automation_id. Select from general, appearance, language, window, automations and computer. If the provider is unavailable or differs, stop rather than falling back to UIA or physical input.
5. Execute a semantic click with explicit background delivery, navigate intent, the current observation_id, accessibility_state_id, element_index and element_token. Set capture_after to false and check active in a separate fresh tree. Each dispatch consumes its evidence. The selected page can report outside when none of the allowed destinations is currently selected. Check target_foreground_before_restore, foreground_changed, foreground_restore_attempted and cursor_position_changed independently. Do not replay ambiguous delivery.
6. A read-only recording connection with no input scope can capture the same window in pixels_only mode. Disable feedback on that separate recorder to avoid a second actor. Keep physical gestures serialized among DCCs and allow app navigation to run independently. During a physical drag the global pointer may move. That movement cannot be attributed to the app command from endpoint sampling alone.

## Measurements

Measure dispatched click time separately from observation and verified readback. The host round trip includes revision checking and the frontend commit. It does not measure compositor presentation. Sample the WGC compositor clock between confirmed input batches, not the replay video framerate. For visible companion layers use first-party presentation traces with the exact target bindings. Count actors separately from rendered patches.

Cold launch defaults remain unchanged. DCC_CUA_WINDOW_START_BUDGET_MS may extend the exact-window startup budget from 15000 up to 90000 milliseconds. No input is delivered until native interrupt and indicator readiness has been confirmed. Action and observation deadlines are unchanged.

On Windows, set `DCC_CUA_UIA_SNAPSHOT_TIMEOUT_MS` in the local runtime process
when a slow accessibility provider needs more time to enumerate an exact window.
The default is 15000 ms. Integer overrides are bounded to 15000–60000 ms.
This changes only the wait for a read-only UI Automation snapshot. Worker
startup, actions, target checks, session expiry and capture exclusion keep their
existing limits. A missing or invalid value keeps the default.
