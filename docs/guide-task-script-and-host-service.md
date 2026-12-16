# Resident Host Auto-Start & AutoHotkey-Style `task-script` Guide

This guide covers the streamlined agent workflow in `dcc-cua`:

1. **Zero-manual-startup Resident Host (`host-install`)** so sandboxed agents (`WinSta0\exebox-*`, Codex CLI, WSL, IDE terminals) can always reach the interactive desktop.
2. **Single-session `task-script` macros** with concise `op` syntax sugar so multi-step UI workflows run in one persistent session with continuous Swarm Companion presence.
3. **Line-by-line streaming Unicode typing (`delay_ms`)** that bypasses IME interference and stays instantly interruptible via `Escape`.

---

## 1. Install Resident Host Logon Auto-Start

Run once from an interactive desktop terminal:

```bash
dcc-cua host-install
```

What it registers:

- **Windows**: Per-user logon Scheduled Task `DccCuaResidentHost` running `dcc-cua.exe host --keep-awake` and starts it immediately on `WinSta0\Default`.
- **macOS**: LaunchAgent `~/Library/LaunchAgents/com.dcc-mcp.dcc-cua-host.plist` (`RunAtLoad` + `KeepAlive`).
- **Linux**: User unit `~/.config/systemd/user/dcc-cua-host.service` (`Restart=on-failure`).

To remove the logon service:

```bash
dcc-cua host-uninstall
```

---

## 2. Protocol Layers (Primary Agent Surface)

| Layer | Command | Best For |
| :--- | :--- | :--- |
| **Discovery (read-only)** | `dcc-cua doctor --via auto`, `dcc-cua list --via auto`, `dcc-cua apps --via auto`, `dcc-cua profile match` | Metadata-only target lookup from any shell or sandbox |
| **Batch Macros (AutoHotkey-style)** | `dcc-cua task-script --via auto --json-file flow.json` | Deterministic multi-step UI workflows in one persistent session (continuous Swarm Companion) |
| **Interactive MCP** | `dcc-cua mcp-server --via auto` | IDE / Agent Host persistent JSON-RPC 2.0 stdio connection |
| **Streaming Terminal** | `dcc-cua task-jsonl --via auto` | Dynamic multi-turn terminal agents |
| **Resident Host** | `dcc-cua host --keep-awake` / `host-install` | Long-lived interactive-desktop IPC daemon |

Avoid chaining legacy one-shot commands (`snapshot`, `act`, `verify`) for multi-step flows — each one-shot invocation opens and tears down its own session, causing Swarm Companion to flash and losing `observation_id` continuity.

---

## 3. Plan once and verify every action

Use [Host-selected models and checked plans](design/agent-planned-steps.md) for a
Windows background task that re-locates named controls, checks explicit
preconditions and waits for application receipts. The optional Agent Host
helper chooses a local recipe or a permitted model. Its keys stay outside
the driver. Validate a plan without opening a task with
`dccmcp cua -- task-script --check --json-file checked-plan.json`.

### Version 1 macro format

The default `default_delivery_mode` is `auto`. Begin with a passive snapshot
and a supported background action. Browser DOM actions and semantic element
operations can run without activating the window. Use `op: "set_text"` with
a fresh `element_token` and the matching accessibility state to replace the
field value. Verify the result on the same target.

Physical keystrokes, `op: "type"` and Windows raw pointer gestures require
foreground delivery. The script selects the supported mode before dispatch.
A script or step can request strict `background` or `foreground` delivery.
The Host enforces the existing action and target grants in every mode.
Pixel-only tasks still require a foreground target for physical input.
Only passive probes honor retries. If delivery or readback is uncertain,
inspect the current state before deciding whether another action is needed.

Inside `steps`, you can use either full `tool` + `arguments` calls or concise `op` operations (`snapshot`, `activate`, `click`, `right_click`, `set_text`, `type`), which automatically bind `$task_id` and `$last_observation`:

```json
{
  "version": 1,
  "default_delivery_mode": "auto",
  "steps": [
    {
      "id": "start",
      "tool": "start_task",
      "arguments": {
        "application_label": "Outlook",
        "surface": "window",
        "target_process_id": 116584,
        "target_window_handle": 7479460,
        "allowed_methods": ["snapshot", "change_window_state", "execute_action"],
        "allowed_actions": [
          {"action": "click", "input_kind": "raw_input", "secret_input": false, "authorization_category": "raw_input"},
          {"action": "type_chars", "input_kind": "raw_input", "secret_input": false, "authorization_category": "raw_input"}
        ]
      }
    },
    {"id": "focus-window", "op": "activate"},
    {"id": "snap0", "op": "snapshot"},
    {"id": "click-reply", "op": "click", "x": 447, "y": 404, "observation_width": 1568, "observation_height": 853, "intent": "navigate"},
    {"sleep_ms": 1500},
    {"id": "snap1", "op": "snapshot"},
    {"id": "focus-body", "op": "click", "x": 550, "y": 525, "observation_width": 1568, "observation_height": 853, "intent": "ordinary_edit"},
    {"id": "snap2", "op": "snapshot"},
    {"id": "type-draft", "op": "type", "text": "Hi Emily,\n\nThanks for reaching out.\n\nBest,\nHal", "delay_ms": 25},
    {"id": "verify-draft", "op": "snapshot"}
  ]
}
```

### Line-by-Line Streaming Typing (`delay_ms`)

- Set `"delay_ms": 20..40` on `type` / `type_chars` (max `200ms`) with `"intent": "ordinary_edit"` and `"delivery_mode": "foreground"`.
- On Windows, `dcc-cua` injects 8-character Unicode chunks via `KEYEVENTF_UNICODE` (immune to Chinese/Japanese IME interception), pauses briefly at every newline (`VK_RETURN`), and re-checks the exact-window fence and `Escape` interrupt before every chunk.

---

## 4. Built-in `outlook` Profile

```bash
dcc-cua profile match --app olk.exe --title "Inbox - Outlook"
dcc-cua profile match --app OUTLOOK.EXE --title "Inbox - Outlook"
```

The built-in `outlook` profile covers New Outlook (`olk.exe`), Classic Outlook (`OUTLOOK.EXE`), and Outlook Web (`outlook.live.com`, `outlook.office.com`, `outlook.office365.com`) with 9-locale semantic labels and `destructive_confirmation_required: true` so drafting is separated from sending.
