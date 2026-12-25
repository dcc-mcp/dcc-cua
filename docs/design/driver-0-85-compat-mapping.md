# Driver 0.85.0 compatibility mapping

Baseline: official `cua-driver-rs-v0.85.0` tag, commit `202c54051f97dd5f1533a4377aa9bb3860662232`.
No post-release driver commits are included; `#10239` (`9b22d35dcd`) landed after the tag and is
not part of this baseline.

## Fork commits and open PRs

| Source | Status in 0.85.0 baseline |
| --- | --- |
| `c98467107` verified browser tab control | Replaced by event-driven BrowserState + `browser_cdp`; exact tab activation verification retained in the DCC bridge. Fork PR #25 is not carried forward. |
| `5a6ca620` CI image proof against PR base | Historical CI-only branch unrelated to the runtime upgrade; not carried forward. |
| `45deda28` session tabs after exact revalidation | Reproduced via `get_browser_state` with `refresh_target_id` plus exact tab-set validation before CDP dispatch; fork PR #24 route cache is obsolete. |
| Fork PR #22 cancelled browser CIM cleanup | Upstream-equivalent in 0.85.0 (#10102). |
| Fork PR #21 verify browser tab activation | Not upstream; verified foreground activation and `document.visibilityState` retained in `BrowserSession::activate_tab`. |
| Upstream PR #5448 existing-profile CDP readiness | Open upstream; no post-release cherry-pick in this baseline. |

## Upstream fixes already included in 0.85.0

#10102 (Windows browser CIM cleanup), #10198 (point typing guard), #10204 (hybrid Chromium hotkeys),
#10216 (window coordinate space), #10220 (cached UIA root probe). `#10239` (bounded UIA walk) is
post-tag and explicitly excluded.

## Public browser contract adaptations

- `browser_prepare`, `browser_snapshot`, `browser_navigate`, `browser_activate_tab`, `browser_click`, `browser_type`, `browser_pointer`, `browser_dialog` stay on the public MCP surface and translate to policy-filtered `browser_cdp` commands.
- `browser_set_input_files` and `browser_download` return typed refusals because Driver 0.85.0 removed their packed engine implementations.
- `browser_cdp` is exposed as an explicit, policy-filtered raw CDP method with exact target/tab/snapshot binding, origin checks for `Page.navigate`, and task authorization fences.
