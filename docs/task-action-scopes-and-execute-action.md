# Task Action Scopes and `execute_action` Contract

This document closes the gap between the action scopes accepted by `start_task`
and what `execute_action` can actually perform at runtime. It is the normative
reference for the closed `TrustedTaskActionScope` vocabulary and the
`execute_action` parameter shapes.

## Why a granted scope can still be denied

A `TrustedTaskActionScope` in `allowed_actions` grants a *dispatch boundary*,
not an arbitrary authorization tier. It answers "which method may send which
kind of input", not "is this particular element safe to act on".

For semantic actions, the effective authorization is derived from the observed
element's published `policy_tier` in the latest accessibility state (ADR 0017).
The `authorization_category` on a scope is used to bind the trusted
confirmation request; it never sets the action safety tier. Consequently:

- A `semantic` scope with `external_effect` or `content_change` is valid and is
  used by browser `browser_click` / `browser_type`, but it does **not** make a
  `semantic` `execute_action` task-granted.
- A `semantic` `execute_action` is task-granted only when the target element in
  a fresh native accessibility snapshot publishes `policy_tier: "task_grant"`.
  Sensitive tiers (`action_confirmation`, `pre_approval`) go through trusted
  confirmation; an absent or unknown tier fails closed as `hard_denied`.

For a semantic refusal, inspect `error`, `effective_authorization_category`
and any `guidance` before deciding how to proceed. Missing element evidence
cannot be fixed by changing the requested category. For [Maya plug-in
trust](maya-plugin-trust.md), `guidance.next_action` distinguishes a missing
task scope from a user decision. Treat `guidance.maya_plugin_pin` as private
confirmation data and keep it out of shared logs.

## `TrustedTaskActionScope` closed vocabulary

Each scope has `action`, `input_kind`, `secret_input`, `authorization_category`,
and an optional `browser_origin`. Unknown fields are rejected.

| `input_kind` | `authorization_category` | Representative actions | Purpose |
| :--- | :--- | :--- | :--- |
| `semantic` | one of `task_grant`, `account_access`, `account_security`, `content_change`, `credential`, `destructive`, `destructive_write`, `external_effect`, `payment`, `publishing` | `move`, `click`, `double_click`, `right_click`, `toggle`, `drag`, `type`, `type_chars`, `set_text`, `set_value`, `set_checked`, `keypress`, `press`, `press_key`, `keyboard_shortcut`, `hotkey` | Exact-window UIA dispatch; effective tier comes from element evidence |
| `semantic` | [`plugin_trust`](maya-plugin-trust.md#bind-the-warning) | `click` only | Exact Maya warning, `secret_input: false`, background UIA Invoke with a fresh element token and separate file approval |
| `raw_input` | `raw_input` or `credential` | the native actions above plus `key_sequence` (where supported) | Foreground pixel input from exact-window snapshots |
| `browser` | `external_effect` | `browser_extension_navigate`, `browser_extension_set_input_files`, `browser_extension_pair`, `browser_activate_tab`, `browser_extension_close_tab` | Exact-origin paired browser operations; requires `browser_origin`. Close additionally requires same-task creation proof. |
| `browser` | `credential` | `browser_type` | Secret-handle browser typing; requires `browser_origin` |
| `window_state` | `window_state` | `minimize_window`, `set_window_frame`, `dismiss_menu`, `capture_preparation_begin` | Closed native window control; `secret_input` is always false |
| `playback_audio` | `recording_audio` | `recording_audio` | Independent target playback audio permission |
| `clipboard` | `credential` | `clipboard_capture_secret` | Secret clipboard capture |

Notes:

- `key_sequence` is semantic-invalid; it is a raw-input-only action.
- `browser_click` / `browser_type` are Host method names resolved to the native
  actions `click` / `type`; they are not `execute_action` action names.
- `browser_origin` must be `null` for every non-`browser` scope.

## Browser vs non-browser action routes

**Browser surface.** Interact with page content through the dedicated browser
methods, which operate on refs from a fresh `browser_snapshot`:

- `browser_snapshot` takes a `request` wrapper (`params.request`) and, under an
  exact-browser task authorization, requires `target_id` and `tab_id`.
- `browser_navigate` requires `target_id` and `tab_id` and a currently
  task-authorized document.
- `browser_click`, `browser_type`, and the other browser methods require
  `target_id`, `tab_id`, and a `snapshot_id` from the latest snapshot.
- Do not drive browser clicks with `execute_action` semantic input. The browser
  page tree does not publish native UIA `policy_tier` evidence, so such actions
  fail closed. Use `browser_click` with a `ref` instead.

**Window surface.** Use `execute_action` for native input:

- `execute_action` requires `params.observation_id` copied from the latest
  same-task snapshot, never reused after an action attempt.
- Semantic input additionally requires `params.accessibility_state_id` from the
  latest `snapshot` or `accessibility_snapshot`, plus an
  `element_index` or `element_token` present in that state.
- The `snapshot` method publishes the accessibility state used for semantic
  authorization; `browser_snapshot` does not.

## `execute_action` parameter shapes

Every call:

```json
{
  "method": "execute_action",
  "params": {
    "observation_id": "<latest same-task observation_id>",
    "action": {"action": "click", "input_kind": "raw_input", "intent": "navigate", "x": 100, "y": 200}
  }
}
```

`action` always requires `action`, `input_kind` (`semantic` or `raw_input`), and
`intent`. `intent` is descriptive audit context; for bounded raw navigation use
`navigate` or `ordinary_edit`. It cannot weaken a semantic action.

- Raw pointer input uses `x` / `y` pixels in `snapshot.coordinate_space`, not
  UIA virtual-desktop bounds or a resized preview.
- Keyboard input uses `keys`, not `key`.
- Semantic input adds a top-level `accessibility_state_id` and an element ref
  (`element_index` or `element_token`). It requires a native accessibility
  state whose target element publishes a closed `policy_tier`.
- For `plugin_trust`, send one `execute_action` with `delivery_mode: "background"`
  and the verified Allow button’s `element_token`. An index alone or a batch
  cannot authorize the load. See [how to ask and when to stop](maya-plugin-trust.md#ask-the-user).

## One-shot CLI and `host-call`

`call --tool` uses driver tool names, and `host-call` uses Host IPC method
names. Neither accepts `start_session`, `get_guide`, or browser driver tools as
a one-shot global call. When such a tool is named, the error now points to the
persistent `start_task` + `dcc_cua_task_call` bridge instead of returning a
bare `invalid_action`. Keep one `mcp-server` stdio connection open for the whole
task: task IDs, observations, and opaque refs are connection-scoped and cannot
be resumed after reconnecting.
