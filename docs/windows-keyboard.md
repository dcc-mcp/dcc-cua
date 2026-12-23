# Windows exact-window keyboard contract

The Windows foreground `move` action takes an unmodified observation-local pixel point. It requires its own raw input grant. The native driver checks the foreground instance and physical recipient, refuses a pressed mouse button, moves once and checks the resulting cursor position. It never clicks or presses a key. Inspect the next window observation to determine whether the application responded to the hover.

Call `dcc-cua manifest` and read `runtime.keyboard` on Windows. The schema is `dcc-cua/windows-keyboard/v1`. The `keys` and `modifiers` arrays contain canonical names and aliases. Use the canonical names for generated plans. Names are case-insensitive. Layout-sensitive OEM keys refer to positions in the active Windows layout. Use the text action for Unicode text.

This contract describes the Windows guarded foreground path. It does not grant authority, select focus, permit a different input backend, or establish that a particular application accepts a shortcut. System-reserved shortcuts can be intercepted by Windows. Firmware-only Fn layers have no portable virtual-key identity. Use a grant for the exact target and require fresh observations.

| Intent | Fields inside the authorized action |
| --- | --- |
| One shortcut | `"action":"keyboard_shortcut","keys":["Ctrl","Shift","F15"]` |
| Separate right modifier | `"action":"keyboard_shortcut","keys":["RCtrl","BracketLeft"]` |
| Ordered chords | `"action":"key_sequence","keys":["Ctrl+A","Ctrl+Shift+End","NumpadEnter"]` |
| Multi-select | `"action":"click","modifiers":["Shift"],"x":20,"y":30` |
| Pan | `"action":"drag","button":"middle","modifiers":["Shift"],"path":[{"x":20,"y":30},{"x":110,"y":80}]` |
| Zoom | `"action":"scroll","modifiers":["Ctrl"],"scroll_y":-1,"scroll_by":"line","x":20,"y":30` |

Each example also requires a current observation, caller intent, granted raw input action and foreground delivery. The active display and recipient must remain valid. For key sequences, use up to four distinct modifier families and one base key per step. The limit remains 64 steps. Use `Equal` or `NumpadAdd` in sequences so the chord separator is unambiguous. The two Enter keys have different extended prefixes. Duplicate aliases within one family are rejected before mutation. The held movement contract remains restricted to its documented keys and durations.

The platform test matrix enumerates 134 base keys and 192 combinations of modifier sides. It checks parsing, identical sequence and shortcut encoding, down order and reverse release order without dispatching system-wide shortcuts. Runtime tests independently cover partial insertion, interrupted drags, changed focus and rejected modifier names. A delivery receipt must still be followed by application readback.
