# Agent Buddy input feedback

The Windows exact-window Host sends the existing `BuddyEvent::Interaction`.
Only a confirmed End may carry a `delivered.` marker in `target.anchor`.
Keep the Begin gesture, session, PID, HWND, coordinates, and physical drag
endpoints. Existing semantic activations and modified gestures retain their
own anchors. Cancel and an unfinished guard never carry a delivery marker.

| Authorized foreground pixel request | End kind | Allowed anchor |
| --- | --- | --- |
| Single click or right click, `navigate` or `non_text_control` | Click | `delivered.mouse.tap:left`, `:middle` or `:right` |
| Unmodified drag with the same intent | Drag | `delivered.mouse.drag:left`, `:middle` or `:right` |
| Tool keypress or shortcut, `tool_shortcut` or `non_text_control` | Type with zero text length | `delivered.key.tap:` plus `w`, `s`, an arrow name or `ctrl+shift+s` |

The Host checks the native instance and recipient, operation, successful
insertion of the full event count, cleanup counts and post-dispatch validation
on the result of this call. An application effect still requires readback.
The current API reports a completed click, drag or chord. It supplies no
independent down/up receipts. Held keys and sequences are excluded.

A keyboard marker additionally needs the trusted embedding's
`TrustedTaskAuthorizationHost::non_text_tool_epoch` to return the same
nonzero context epoch before dispatch and after delivery. The embedding
must bind it to the granted window and observation and retire it on any
focus, sensitivity, grant or tool change. The default implementation returns
no evidence. The standalone CLI therefore keeps key names private. Intent,
process, window title and control labels cannot establish this context.
No text input, vault secrets, clipboard shortcuts or arbitrary key strings
enter this marker vocabulary. The callback cannot authorize an action.

The synthetic test transport exercises serialized Begin and terminal events
without connecting to a desktop or companion.

```powershell
vx rustup run 1.95.0 cargo test --locked -p dcc-cua-host --lib -- request_handler::buddy::delivered:: --nocapture
```
