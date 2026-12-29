# Maya plug-in trust for agents

For `dcc_mcp_maya_plugin.py`, the Agent Host authorizes a task on one
warning window. DCC-CUA separately checks permission to load that file.
A matching saved preference can satisfy the second check across sessions.
**Never click just to test for a saved preference.** A matching request can
immediately invoke **允许** and run code in Maya.

## Decide what to do next

| Host result | Agent response |
| --- | --- |
| `task_authorization_out_of_scope` with `guidance.next_action = start_scoped_task` | Stop the old task and request the [dedicated warning scope](#bind-the-warning). This refusal precedes file inspection. |
| `approval_required` with `guidance.next_action = ask_user` | Pause and [ask the user](#ask-the-user) using the verified identity. Never retry while waiting. |
| Exact preference matches and the Host proceeds | Skip the extra preference question. Check the outcome in the originating Maya instance. |
| `confirmation_denied` or `confirmation_cancelled` | Stop. Neither result clicks Maya's **拒绝** button or stores a new preference. |
| `task_authorization_required` or `task_authorization_expired` | Discard the old task evidence. Obtain a new authorized task and observation. Ask about the file only if the fresh check needs a decision. |
| `task_authorization_revoked` or user takeover | Stop. Do not reacquire authority or replay the click automatically. |
| `maya_plugin_approval_required`, ambiguous UI, or changed evidence | Stop input. Reobserve only if authorized. If the Host cannot prove the exact warning, hand it to the user. |

## Ask the user

When the preference is absent or stale, ask immediately whether to load
now and whether to remember this exact file. If a trusted prompt already
shows those choices, wait for the user's response there.

In the private confirmation surface, show the complete Host-verified
`maya_executable`, `plugin_file` and plug-in `sha256` from
`guidance.maya_plugin_pin` or the trusted confirmation request. Explain that
loading runs code in Maya. Keep these values out of shared logs and reports.

> Maya（〈已核验的程序路径〉）请求加载插件 〈已核验的插件路径〉，
> SHA-256 为 〈完整摘要〉。加载会在 Maya 中运行插件代码。
> 允许本次加载吗？如果允许，要让 DCC-CUA 记住这份文件吗？
> 请选择「仅本次允许」「允许并记住这份文件」或「拒绝」。

| User choice | Trusted callback decision | Effect |
| --- | --- | --- |
| 仅本次允许 | `allow_once` | Permit this request only. An existing saved entry stays unchanged. |
| 允许并记住这份文件 | `allow_and_save` | Save the verified identity and permit this request, subject to final checks. |
| 拒绝 | `deny` | Withhold the click and leave the preference unchanged. |

A yes to loading alone means one time. Require explicit consent to save.
If the answer is unclear, wait. A legacy `allow` is one-time. `cancel` stops
the request. Discard an answer for a superseded request. If the verified
identity changes, present the new details and ask again. Mention a changed
digest only when a verified previous value is available. A miss alone
does not reveal which field changed.

**Check the confirmation channel.** The packaged local MCP and `task-jsonl`
routes use a policy host without an interactive fallback. They can honor an
existing exact preference and return guidance on a miss. A chat reply alone
cannot authorize the click or save a preference through MCP. Explain that
limit and let the user handle the warning or manage the exact preference.
Honor `guidance.requires_fresh_observation` after the handoff. If the user
already handled the dialog, verify the result without clicking again.
Never submit a decision, file identity or digest as an action field.

An embedding can supply a trusted fallback to `PolicyBackedConfirmationHost`.
The callback must echo the current `request_digest`, distinct from the file
SHA-256. Only the policy host handles `allow_and_save`. It reloads the policy
under a write lock, rechecks denials and preserves unrelated policy fields.
A stale reply, invalid policy or failed save can also yield
`approval_required`. Report the problem and stop. Never assume a save
succeeded or downgrade to one-time consent.

## Bind the warning

1. Bind `start_task` to the actual Maya PID and **warning dialog HWND** on the
   window surface in semantic mode. Report provider, runtime, PID and HWND
   before observation or input. Keep the same connection for the task.
   The task must allow trusted confirmation even when a saved pin matches.
2. Request `accessibility_snapshot` and `execute_action` with this single
   `allowed_actions` entry. Omit browser origins. The category belongs in
   the task scope. The Host derives it again from the observed control.

   ```json
   {
     "action": "click",
     "input_kind": "semantic",
     "secret_input": false,
     "authorization_category": "plugin_trust"
   }
   ```

3. Take a fresh, non-degraded Windows UIA observation. The current Host
   requires the exact Chinese root dialog **不受信任的插件加载 - 安全警告**,
   the recognized warning text and location, and one visible **应用于此位置中的所有插件**
   checkbox explicitly reported unchecked. Leave it unchecked. The unique
   visible, enabled **允许** button must support Invoke and publish
   `policy_tier = action_confirmation` and `policy_category = plugin_trust`.
4. For an authorized load, issue one `execute_action` with the latest
   `observation_id` and matching `accessibility_state_id`. Its action contains
   `action = click`, `input_kind = semantic`, a descriptive `intent`,
   `delivery_mode = background` and the button's current `element_token`.
   An index alone is insufficient. The Host supplies `maya_plugin_trust`
   as the confirmation kind and the three `confirmation_options` internally.
5. Even on a saved match the Host rechecks the dialog, file and executable
   after confirmation, refreshes the button reference and revalidates the
   task before dispatch. Saving can precede a failed final check. Verify the
   loaded state separately in the original process using an authorized
   read. Neither a closed dialog nor a saved pin proves the load succeeded.
   Stop the warning task. Never replay an uncertain action.

## Unsupported routes

The Windows classifier can recognize English **Allow** and nested warnings.
The current file-binding proof still requires the supported Chinese dialog
as the exact root. Other locales, other plug-ins (including
`maya_ai_assistant_plugin.py`), directory trust, a checked or unknown checkbox,
pixel clicks, keyboard shortcuts, batch execution and generic click grants
cannot use this approval. Never substitute a foreground click or toggle the
directory option. The plug-in must be a nonempty regular file of at most
16 MiB on a drive-letter path without parent traversal or reparse points.

## What persists and how to revoke it

The policy host rereads the effective `dcc-cua.policy.v1` document for each
confirmation. An embedding can supply its own file. Otherwise the Host uses
`policy.json` in `DCC_CUA_HOME`, falling back to the profile's `.dcc-cua`
directory. On Windows, `USERPROFILE` takes precedence over `HOME`.

- `maya_plugin_load` holds one object or an array of exact identities.
  Each object contains only the absolute `maya_executable` and `plugin_file`
  paths and the 64-hex-digit plug-in `sha256`. The executable is matched by
  path. Only the plug-in contents are hashed. PID and HWND are checked anew
  for each task. An absent field, `null` or an empty array supplies no pins.
- **No timed expiry on a saved pin.** A different Maya executable path,
  plug-in location or file digest requires a new decision. Saving a new digest
  for the same pair of paths replaces the old one and preserves other pairs.
  `expires_at_unix` belongs to ordinary policy rules. Adding it to a pin
  makes the pin invalid. Task expiry and stale confirmation responses do not
  erase saved preferences.
- An effective policy denial for `plugin_trust/click`, `external_effect/click`
  or `external_effect/maya_load_pinned_plugin` blocks the action, including
  a saved match. Generic allow rules, audit-only or disabled enforcement
  cannot grant plug-in trust. The Host checks `maya_load_pinned_plugin`
  only for denial. It exposes no such task method.
- **Revoke one file.** The operator removes the matching object from
  `maya_plugin_load` in the effective policy. For a sole entry, remove the
  field. Keep other entries, rules and extensions intact. To clear all
  Maya plug-in approvals, remove only that field. The next eligible request
  needs a new decision unless denied. Stop any pending task separately.
  `stop_task` alone retains saved preferences. Revocation affects future
  checks. It leaves any loaded plug-in and Maya security settings unchanged.

The packaged task API exposes no operation to list, insert or delete these
preferences. Do not ask for the entire policy document or overwrite it.

## Source and synthetic coverage

- [Scope and dispatch](../crates/dcc-cua-host/src/request_handler/action_batch.rs)
  and [scope schema tests](../crates/dcc-cua-cli/src/mcp_server/tests/action_contract_tests.rs)
- [Windows classification fixtures](../crates/dcc-cua-platform-windows/src/tests/uia_policy_fixture.rs)
  and [exact dialog, file and click fixtures](../crates/dcc-cua-host/src/request_handler/maya_plugin/tests.rs)
- [File identity checks](../crates/dcc-cua-host/src/maya_plugin.rs) and
  [task and file authorization](../crates/dcc-cua-host/src/task_authorization.rs)
- [Preference implementation](../crates/dcc-cua-host/src/policy_confirmation/maya.rs)
  and [synthetic choice, mismatch, denial and stale callback tests](../crates/dcc-cua-host/src/tests/policy_confirmation/maya.rs)
- [Packaged task wiring](../crates/dcc-cua-cli/src/mcp_server.rs)
  and [trusted callback boundary](../crates/dcc-cua-host/src/action_confirmation.rs)
- [Policy rule expiry](../crates/dcc-cua-protocol/src/user_policy.rs) and
  [Host result codes](../crates/dcc-cua-host/src/request_contract.rs)
