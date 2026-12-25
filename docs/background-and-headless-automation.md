# Background, Non-Mouse-Stealing, and Headless / RDP Automation Guide

`dcc-cua` supports several execution tiers so agents do not needlessly steal the user's cursor or keyboard focus, and so automated workflows can choose the right channel for interactive, sandboxed, RDP-disconnected, or screen-locked environments.

## 1. Execution Tier Priority (Non-Mouse-Stealing First)

Consult `dcc-cua doctor` -> `execution_guidance` before selecting an automation route:

| Tier | Route | Steals User Mouse/Focus | Works When Screen Is Locked | When to Use |
| --- | --- | --- | --- | --- |
| 1 | `dcc_mcp_structured_tools` | No | Yes | Whenever a typed `dcc-mcp` tool exists (e.g., Blender/Maya/Houdini scene actions). |
| 2 | `browser_background_dom` | No | Yes | Chromium/Firefox web workflows via `surface: "browser"`, `delivery_mode: "background"`, or `owned_browser`. |
| 3 | `windows_uia_background_and_wgc` | No | No (`WinSta0\Default` needed for WGC/UIA) | Desktop controls supporting `InvokePattern`, `TogglePattern`, `ValuePattern`, `SelectionItemPattern`, or guarded Win32 `Edit` (`WM_SETTEXT`) / `Button` (`BM_CLICK`), paired with WGC capture without `--activate`. |
| 4 | `private_x11_window` | No host cursor movement | Requires its own active X11 server | Start a new Linux app on a [private X11 display with StageCut](private-x11-workflow.md). |
| 5 | `deterministic_task_script` | Depends on the steps | Depends on underlying steps | Check delivery modes before using coordinate or keyboard steps. |
| 6 | `foreground_physical_input` | **Yes** | No | Last resort only for custom OpenGL/Vulkan viewports, drag-and-drop gestures, or UI without accessibility/DOM bindings on an unlocked console. |

### Background edits in native Windows controls

For repeated non-secret form edits, the local task host can opt in with
`DCC_CUA_UIA_NATIVE_EDIT=1`. The default is off. This applies to individual
background `set_text` actions on ordinary native Win32 Edit controls with a
stable handle-backed UIA identity. The ValuePattern route stays in the UIA
worker. Password fields, credentials, file assertions, batches and foreground
input are ineligible for native dispatch.

The UIA worker checks the current control, ancestors and authorization fence
without receiving the requested text. For the native fallback, the platform
adapter rechecks interruption, desktop availability, window ownership, class,
visibility, enabled state and styles before one bounded `WM_SETTEXT`. A
timeout or unconfirmed delivery must never trigger an automatic retry.

On successful native delivery the same task can keep its verifier for a fresh
observation. Previous tokens are discarded. Normal observations can contain
the visible value. No worker or token is shared across tasks.

Measure through independent readback. On a dedicated test window, locate the
enabled editor using `accessibility_snapshot`, change a known non-secret value
using the current token, then verify the exact target and value in a new
`accessibility_snapshot`. Check `result.windows_uia.native_edit_dispatched`,
cursor and foreground evidence. Separate the first cycle from subsequent
cycles on that connection. Use `dcc_cua_metrics` for method counts.

For task totals, set `DCC_CUA_TRAFFIC=benchmark` in the test host environment
before collection. Pass the same absolute `--diagnostics-dir` to `task-jsonl`
and `history --traffic benchmark --recent 0`. Check that `partial` is false
before using totals. History retains the latest 64 tasks per connection.
These aggregates cannot recover exact per-edit percentiles.

## 2. Deterministic Macro Replay (`dcc-cua task-script`)

Instead of spending an LLM turn per click or writing throwaway driver scripts, package repeatable sequences into one bounded `task-script` invocation:

```bash
dcc-cua task-script --via auto --json-file ./workflow-steps.json
```

Features:
- Enforces closed schema validation (`version: 1`, `<= 64` steps, bounded `sleep_ms <= 30000`, bounded `retry`).
- Routes all calls through `TaskAuthorizationServer` with full target binding, consent grants, and Resident Host routing (`--via auto|host|local`).
- Auto selects background delivery for semantic controls and foreground delivery for raw pointer and keyboard steps. When shared input is forbidden, allow only supported background operations and stop on refusal.
- Captures `"task_id"` from `start_task` and latest `"observation_id"` / `"snapshot_id"` from observations as `$task_id` and `$last_observation` for downstream steps.
- Always revokes/cleans up active task sessions before exiting, even on step failure.

## 3. Sandboxed Shells, RDP Disconnects, Headless ("哑屏") & Screen Locks

1. **Sandboxed agent shells (`WinSta0\exebox-*`)**:
   - Use `--via auto` (default for `list`, `apps`, `doctor`, `task-jsonl`, `task-script`, `mcp-server`) or explicit `--via host [--endpoint ...]`.
   - Start one Resident Host on the unlocked user desktop: `dcc-cua host --grant existing-profile --keep-awake`.
2. **Preventing idle display-off / screen lock during unattended runs**:
   - Pass `--keep-awake` to `dcc-cua host` (Windows `SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED)`).
   - `--keep-awake` is cleanly released on host exit and **never** unlocks an already-locked screen or bypasses `Winlogon`.
3. **Headless / disconnected Windows hosts (no physical monitor / RDP disconnect)**:
   - Disconnecting an RDP client normally switches the session into a locked/disconnected desktop where physical input (`SendInput`) and WGC return access-denied.
   - Supported architectural setups for unattended desktop GUI automation:
     - **Virtual Display Driver (IDD)**: install a signed Virtual Display Driver (e.g., VirtualDrivers/Virtual-Display-Driver) so WGC/UIA keep an active virtual monitor surface even without a physical monitor.
     - **Console handoff (`tscon`)**: on operator-owned machines, return an interactive session to console (`tscon <session_id> /dest:console`, administrator required) rather than locking on RDP disconnect.
     - **Dedicated VM session**: run the desktop session inside a VM whose virtual display remains unlocked inside its host window.
   - When the OS desktop is locked (`Winlogon`), never attempt to bypass it—stay in Tier 1 (`dcc-mcp`) or Tier 2 (`browser` DOM / headless).
