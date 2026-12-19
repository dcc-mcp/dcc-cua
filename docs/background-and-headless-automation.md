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

### Windows UIA readback for repeated form edits

For a process dedicated to repeated background form edits, set
`DCC_CUA_UIA_PREWARM_READBACK=1` in the local task host environment before
starting `task-jsonl --via local`. The default is off. This trades one extra
idle PowerShell child per Windows UIA session for less startup work on the
next verification. First observations can get slower, so leave this off for
one-shot tasks, read-only work and hosts with many concurrent sessions.

The spare process waits for its bootstrap script without receiving any
target or input. After a successful background `set_text` or `set_value`, the
worker that received the text is discarded. The next read can initialize the
unused child through the usual PID and protocol handshake. A fresh exact-window
observation remains mandatory. The option grants no input or retry authority.

To compare builds, alternate them on the same dedicated test window and use
one connection per block. Locate one enabled ordinary editor with
`accessibility_snapshot`, set a different known value with its current token,
then verify that value and the target in an independent `accessibility_snapshot`.
Check the background delivery, cursor and foreground receipts on every edit.
Measure the first cycle separately from later cycles, and time through verified
readback. Keep the full sample distribution and any refusals or unknown results.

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
