# Driver 0.86.0 compatibility mapping

Baseline: official `cua-driver-rs-v0.86.0` tag, commit `c0d4b49c851fc27859d9ecf39e6e3782900fb264`
(contract `0.9.0` -> `0.10.0`, breaking tool consolidation).
GitHub marks the release as `prerelease` per the upstream monorepo `Latest` pointer convention;
no newer SemVer `cua-driver-rs-v*` release exists. Nightly tags (for example
`nightly-cua-driver-rs-v0.86.1-nightly.20261225.51723782266`) are not pinned.

## Fork commits and open PRs

No fork-only compatibility branches are carried forward on top of `c0d4b49c851fc27859d9ecf39e6e3782900fb264`:

| Source | Status in 0.86.0 baseline |
| --- | --- |
| Fork PR #25 (`c98467107` verified browser tab control) | Replaced by event-driven `BrowserState` + `browser_cdp`; exact tab activation verification stays in the DCC bridge. |
| Fork PR #24 (`45deda28` route cache) | Obsolete; reproduced via `get_browser_state` with `refresh_target_id` and exact tab-set validation before CDP dispatch. |
| Fork PR #22 (cancelled browser CIM cleanup) | Upstream-equivalent since 0.85.0 (`#10102`). |
| Fork PR #21 (verify browser tab activation) | Not upstream; foreground activation and `document.visibilityState` verification remain in `BrowserSession::activate_tab`. |
| Upstream PR #5448 (existing-profile CDP readiness) | Not cherry-picked; existing-profile recovery stays in the DCC bridge. |

## Upstream fixes verified in `0.86.0`

- `#10280` (`d283957582`): Retires the legacy `page` stack and consolidates redundant desktop tools (macOS/Windows/Linux full registry `52/52/55 -> 41`, default MCP `4 -> 3`).
- `#10260` (`a01e6afd58`): MCP browser targeting, explicit `--allow-foreground` focus policy, and per-field image defaults.
- `#10257` (`2316fd012b`): Honest browser access hints (`grant_required`, `endpoint_required`, `available`, `attached`), 65x65 clipped native point-plan checks, and passive popup classification on macOS.
- `#10316` (`0c90e01d6f`): Bounded macOS window capture deadline (`capture_timeout_ms`), ScreenCaptureKit warm-up, and stage timings.
- `#10320` (`a3795cfeea`): Shared bounded accessibility reads and browser setup; avoids building UIA pattern objects for every control.
- `#10321` (`37de77d1a3`): Windows foreground `press_key` chord delivery via `SendInput` after pixel focus click.
- `#10324` (`452b42d6db`): Filters transient Windows MSAA descendant menu events in Electron and waits for live caret blinks.
- Also included between `0.85.0` and `0.86.0`: `#10231` (Windows DPI scaling for agent cursor/badge), `#10239` (Windows UIA per-element reads), `#10251` (Windows session badge hover bounds), `#10274` (honest overlay availability), `#10294` (per-connection live session labels), `#10301` (Cargo-emitted SDK lib for bindings), `#10302` (shared desktop dispatch and fast foreground input), `#9575` (accurate Windows scroll `element_token` / Linux `launch_app` `bundle_id` descriptions).

## Post-`0.86.0` upstream `main` PRs (not included)

None of the following changes are contained in `cua-driver-rs-v0.86.0`, and no newer SemVer release
publishes them yet. They are tracked for a future official release instead of pinning unpublished
`main`:

| Upstream PR | Merge commit | Summary | Included in 0.86.0? |
| --- | --- | --- | --- |
| `#10380` | `25cbc01ce5` | Lean CDP browser attach wrapper (removes settings-page/consent UI automation) | No |
| `#10338` | `14829d621f` | Windows UI read and macOS click latency improvements | No |
| `#9548` | `66370c633c` | Avoid forcing foreground on Windows `scope: "desktop"` clicks | No |
| `#10377` | `d4b71f5cd1` | Converge OS sub-state machines into `cua-driver-core` | No |
| `#10369` | `9dcbcbd728` | Press Windows punctuation chords on target thread keyboard layout | No |
| `#9525` | `3cfdc6731f` | Confirm each Windows foreground `type_text` UTF-16 unit before sending next | No |

## Contract `0.9.0 -> 0.10.0` adaptations in DCC-CUA

| Previous SDK call | 0.86.0 adaptation in DCC-CUA |
| --- | --- |
| `hotkey` (`keys`) | `policy::driver_action_command` translates `keyboard_shortcut` to `press_key` with `key` and `modifiers`. |
| `move_cursor` | Ordinary background `move` sends screenshot coordinates to `click` with `button: "none"` on exact `pid`/`window_id` without pre-scaling (upstream applies `screenshot_scale` on all platforms). Already-scaled visual/live fallback `move` and `cursor_tool("move_cursor")` map native window coordinates via `map_window_cursor_move` to the windowless overlay hover branch (`click` with `button: "none"`, `scope: "window"`, screen `x`/`y`, and no `pid`/`window_id`/`delivery_mode`) so they neither fail without an SDK screenshot nor scale twice. |
| `zoom` | `ComputerUseSession::zoom` crops locally from the cached observation PNG (`latest_target_frame_png`, bound to `observation_id`) with the `png` crate. `accessibility_snapshot()` clears the cached PNG and `validate_zoom_request` rejects `pixels_captured: false` or mismatched observation IDs. |
| `get_screen_size` / `get_cursor_position` | `ComputerUseDriver::screen_size` and `cursor_position` call `get_desktop_state` with `metadata_only: "display"` / `"pointer"`. |
| `set_agent_cursor_enabled`, `set_agent_cursor_motion`, `set_agent_cursor_theme` | Internal marker lifecycle calls consolidated `set_agent_cursor`; `cursor_tool` retains the legacy names and translates them into `set_agent_cursor` payloads. |
| `Cargo.lock` | Drops transitive `openssl`, `openssl-sys`, `native-tls`, `tokio-native-tls`, and `vcpkg` after upstream retired the second CDP websocket client. |

## Unchanged safety boundaries and known limitations

- Exact PID/window/tab/origin binding, task authorization, pause/stop/revoke leases, refresh fences,
  latest-frame mailbox semantics, and background-no-focus-steal guarantees remain enforced.
- No desktop or browser input permissions are expanded; remote debugging and consent prompts are
  never enabled or clicked automatically.
- `browser_set_input_files` and `browser_download` remain explicit typed refusals because upstream
  removed their packed implementations. Real browser-to-Unreal Fab file handoff (`#357`) remains
  unavailable through the raw CDP bridge and must be reported as such during live acceptance.
- Upstream benchmark numbers cited in PR descriptions are not claimed as DCC-CUA performance results;
  paired Windows release comparisons (old release vs candidate release build) on the designated test
  host remain pending QA verification.
- Existing release gates (`#662`) remain unchanged. Prior tag `v1.36.0` publishes zero release
  assets and must not be treated as an installable release bundle; this PR does not trigger a
  release, merge, or local client upgrade.
