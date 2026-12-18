# Opening the Smart Robot entry from the workbench

Use the DCC Buddy ui-control adapter and a pinned Windows build. This route can open one ordinary **智能机器人** application tile in an already visible workbench. Ending the session immediately after delivery leaves creation, account changes, permissions, messaging and credentials to the user. A dispatch receipt does not assert which page loaded.

## Client contract

Check the SHA-256 of the executable as well as its version. Inspect `manifest.host.capabilities` for `workbench_auto_v1`. Require `workbench_auto_probe_v1` for the read-only probe and `workbench_auto_consent_v1` for the optional confirmation method. The executable runs as a direct child of the local DCC Buddy presenter using `task-jsonl --via local`. Use one connection and one new task for each deliberate attempt. A wrapper process cannot substitute its own presenter ID. The broker binds the parent process and its creation time. The approved Windows executable names are `dcc-buddy.exe`, `DccBuddy.exe` and `dcc-mcp-desktop.exe`.

All IDs here are examples. Replace the PID and HWND with the already authorized foreground main window. Verify the exact task result, target, provider and runtime before making a call. Each line is one JSON object. Read replies from `result.structuredContent`.

```jsonl
{"id":1,"name":"start_task","arguments":{"application_label":"企业微信","surface":"window","target_process_id":123,"target_window_handle":456,"observation_mode":"semantic","navigation_profile":"wecom_workbench_robot_auto","allowed_methods":["workbench_auto_observe","workbench_auto_presented","workbench_auto_open"],"allowed_actions":[{"action":"workbench_auto_open","input_kind":"navigation","authorization_category":"navigation","secret_input":false}]}}
{"id":2,"name":"dcc_cua_task_call","arguments":{"task_id":"<task>","method":"workbench_auto_observe","params":{}}}
```

Only `ok=true`, `status=unique`, `context=workbench_apps` and `click_allowed=true` with a fresh `target_ref` allow presentation. `bounds` contains signed `x`, `y`, `width` and `height` in `physical_desktop_pixels`. Preserve negative monitor origins. Do not scale a physical rectangle a second time. The source is `semantic` or `local_ocr`. A `hint_only` result carries no input authority.

Display the non-activating bubble adjacent to the tile before requesting a receipt. Keep it stationary and unobscured until `presented`. The native checks sample the visible cue twice, at least 220 ms apart. Hide it before opening. The original 8-second deadline starts at issuance and the receipt never extends it.

```jsonl
{"id":3,"name":"dcc_cua_task_call","arguments":{"task_id":"<task>","method":"workbench_auto_presented","params":{"target_ref":"<target_ref>","cue_hwnd":789}}}
{"id":4,"name":"dcc_cua_task_call","arguments":{"task_id":"<task>","method":"workbench_auto_open","params":{"target_ref":"<target_ref>","presentation_ref":"<presentation_ref>"}}}
{"id":5,"name":"stop_task","arguments":{"task_id":"<task>"}}
```

Send the fourth line only after receiving `ok=true,status=presented` with a new `presentation_ref`. `ok=true,status=dispatched,verified=false` reports a single guarded delivery. Stop on any timeout, refusal, uncertainty, dismissal or interruption. Always stop the task, including on errors. Never automatically retry delivery, invoke a generic input method or convert an old guide, region or probe grant.

## Separately authorized Workbench sidebar

Only enable `workbench_rail_v1` after the user authorizes local recognition of the fixed left navigation column. This profile covers the horizontal Chinese layout with the icon to the left of the caption. The ordinary app-area profile never authorizes the sidebar. The sidebar task ends after a single request to open Workbench. A client that also needs the Smart Bot tile must separately obtain permission to inspect the app area.

Use `navigation_profile: "wecom_workbench_rail"` on the same type of exact local main-window binding. There are two mutually exclusive declarations.

| Purpose | Methods | Allowed actions |
| --- | --- | --- |
| Local OCR check | `workbench_auto_observe` | Empty |
| Open Workbench | `workbench_auto_observe`, `workbench_auto_presented`, `workbench_auto_open` | One `workbench_rail_open` action of kind and category `navigation`, with `secret_input=false` |

The first declaration returns `rail_checked`, a closed reason and boolean checks. It cannot produce a target reference, bounds, an image, text, or a click. The accent checks indicate the caption and icon color only. They do not grant a click or attest that the new page loaded. This is a local visual check distinct from the app profile's non-pixel `workbench_auto_probe`.

The second declaration requires an authenticated presenter. Only a unique `workbench_rail` result from `local_ocr` can be presented. Show the adjacent Workbench cue, verify its receipt, hide it, and submit the one-use references as above. The profile rejects application gestures, custom labels, manual bounds and any other step index.

The signed layout must pass its root, visibility and sensitive-control checks. Client-relative offsets are physical pixels converted from DIP once. The inner sample covers x 6–54 DIP and y 104–720 DIP at most, stopping at least 132 DIP above the bottom. Three aligned icon/text rows must be present before the caption sample can extend to x 96 DIP. The shared strip must be identical in both reads. Local OCR requires the complete unique caption at two scales, an icon in that row and aligned named neighbors. An editor must be verifiably outside the sidebar. The app-area rule still rejects any text caret. Input, identity, geometry, occlusion or pixel changes invalidate the attempt. All image buffers are ephemeral and remain inside the provider.

A visible native child confined to a different panel does not invalidate a rail inspection. Any intersection with the rail, even by a child of the same process, stops the operation. This condition is checked again during capture and before dispatch.

When the icon and its exact caption are both accented, the opening task returns `hint_only`, `highlighted=true` and no target reference. The presenter can point at the row but cannot click it. A single conflicting accent blocks the request. Highlighting alone does not verify the contents of the destination.

## Smart Bot on the selected Workbench panel

The optional `workbench_panel_v1` capability uses `wecom_workbench_panel`. It requires authorization for both the fixed sidebar and the current application-list interior. It has no permission to click the sidebar. It never accepts the application's own claim that Workbench is selected. Use it on the signed horizontal Chinese layout only.

An inspection declares `workbench_auto_observe` alone with no actions. The result contains `panel_checked`, a closed reason, and boolean checks. An opening declares the same three ordered methods as the sidebar profile with its own `workbench_panel_open` action of kind and category `navigation`. It accepts no manual bounds, no confirmation flag, and no grant from a different profile.

Before reading any application pixels, the provider checks the exact foreground window, excludes text input and dialogs, and verifies one same-process content pane through both native ownership and its accessible identity. The application interior must be contained by that pane and by the normal inset limits. The sidebar must independently show a unique, highlighted Workbench icon and caption. A host that cannot supply this evidence receives no visual fallback.

Only the application-list interior is processed. Color segmentation separates icons from adjacent text. The provider checks the exact caption against the original caption crop, excludes qualifiers and duplicates, and requires known neighboring applications and aligned application rows and columns. The initial two observations and all pixel digests stay local. The result can only authorize an opening in the `workbench_panel` context.

Use a new presentation receipt and the normal visible cue for the Smart Bot tile. Before opening, the provider verifies the same native instances, panel, sidebar, input epoch, geometry and pixel digests. It stops on any difference. No follow-up inspection of a configuration screen is performed. Transfer control to the user and accept connection success only after a fresh, independent client verification.

## Explicit confirmation for a custom-drawn shell

The optional fourth authorized method is `workbench_auto_confirm`. Declare it in the same initial `allowed_methods` array beside all three automatic methods. Keep the same action. The normal automatic path has priority. Only the separately declared method set can receive a proposal when the client exposes a verified shell without an application landmark.

The proposal contains `ok=true,status=confirmation_required,click_allowed=false,proposal_ref,bounds,coordinate_space,ttl_ms=20000`. There has been no pixel access. Draw a non-intersecting outline around exactly those bounds. Show a dedicated one-action DCC Buddy window labeled “我确认高亮区仅为工作台应用列表，识别并打开”. The user must decline if any other content, chat, settings, login, search, private data or credentials fall inside the outline. No drag or client-specified rectangle is accepted.

Both cue windows must be top-level, visible, non-activating (`WS_EX_NOACTIVATE`), owned by the exact main HWND and hosted in the verified parent process. Keep each entirely inside that window, 120–700 by 44–400 DIP, within 96 DIP of its rectangle and clear of the rectangle. The confirmation button must itself be the hit-tested HWND. Draw the outline outside the proposed area. Only the button is interactive.

Send the following request as soon as the button is visible. Maintain the cue until the call returns. The confirmation method waits for a fresh primary-button press and release on that exact HWND. There are no keyboard hooks or event logs. No confirmation flag is accepted. The time spent showing the button counts toward the 20-second deadline. Allow at least 30 seconds for the client transport, including up to 7 seconds for the subsequent local lookup. A changed input timestamp, including pointer motion after release, can invalidate the attempt. After a successful `unique` response remove the proposal UI and continue with the ordinary presentation and open calls.

```jsonl
{"id":6,"name":"dcc_cua_task_call","arguments":{"task_id":"<task>","method":"workbench_auto_confirm","params":{"proposal_ref":"<proposal_ref>","cue_hwnd":790}}}
```

## No-pixel diagnostics

Use a separate task with exactly `allowed_methods:["workbench_auto_probe"]`, `allowed_actions:[]`, and the same profile and target. Call `workbench_auto_probe` with `params:{}` once. A successful `probed` report has a fixed reason and boolean fields only, in addition to the protocol status. It never returns a rectangle, identifier, text or image and cannot authorize a click.

| Evidence | Interpretation |
| --- | --- |
| `visible_foreign`, `foreign_intersects`, `foreign_sized`, `foreign_nested`, `foreign_parent_is_root_process` | Presence, intersection with the eligible interior, minimum size and hosting relationships under the bound root |
| `foreign_creation_verified`, `foreign_wxworkweb`, `foreign_flutter`, `foreign_install_verified`, `foreign_signature_verified`, `foreign_parent_chain_verified`, `foreign_lineage_verified` | Stages of child identity checks. Only an independently verified complete candidate can participate in lookup |
| `compatible_web`, `updated_web`, `flutter` | Verified visible process types, with no implied page identity |
| `uia_single_shell`, `uia_content_panel`, `uia_inset_panel`, `uia_nested_panel`, `uia_rail`, `uia_grid` | Layout categories only |
| `uia_workbench_name`, `uia_workbench_alias`, `uia_workbench_id`, `uia_app_area_alias`, `uia_app_area_id`, `uia_bot_alias` | Fixed provider-side equality tests, without returning any property value |
| `workbench_selected`, `workbench_landmark`, `app_area_verified`, `cards_verified` | Positive structural evidence in the restricted lookup |
| `visual_grid_eligible` | A dedicated app panel supports local recognition under a new action grant |
| `known_layout`, `confirmed_region_supported` | The known custom-drawn version and a possible confirmation route. The latter still requires an explicit new grant and gesture |
| `shell_outer_normalized` | A single native shell pane exactly matched the outer frame. The proposal uses its visible client intersection. This grants no pixel or input access |
| `uia_owned_title_bar`, `uia_owned_shadow`, `uia_root_frame_verified` | The legacy provider exposed the two expected window decorations. These flags never establish which page is active or enable OCR |

The 1.31.1 candidate distinguishes `root_structure` (unexpected native root or shell role), `shell_geometry` (no provable shell interior), `geometry_changed` (bound frame or DPI changed), `focus_lost`, `authorization`, `overlay_exclusion` (indicator exclusion unavailable) and `occluded` (area not provably clear). These are terminal. Keep the first cause when a transient change has already invalidated the attempt. An auto request can also return `status=unavailable,reason=focus_lost` before lookup.

The outer-frame exception is limited to a single direct Pane or Group on the known, verified custom-drawn shell. The original UIA identity, raw rectangle, exact client rectangle and projected evidence are checked again. An arbitrary overhang, an additional child HWND, a changed frame or a partially hidden application card cannot use the exception. An outside outline may touch the area edge. Any overlap, even one physical pixel from a tooltip, invalidates the area.

Some builds expose a title bar and a drop shadow as the two direct UIA panes. On a signed, otherwise opaque shell, the provider checks each owned window's process, owner, exact class, native rectangle and UIA identity. The title bar must be above the eligible area. The shadow must enclose the visible frame and still passes through the usual occlusion checks. Neither decoration supplies the proposed rectangle. Only the main window's independently verified visible client can produce a confirmation offer.

The provider keeps the 1,500,000-pixel limit on high-DPI screens. It can inset the proposal symmetrically by 12–48 DIP before showing it. The outline remains fixed through confirmation and revalidation. A text caret returns `input_active` before the first UIA query. Unset control flags in that response indicate the lookup was skipped. The full visibility checks still run before every image read. A client can show a passive first-step prompt while the user exits text entry and opens Workbench. It must never treat a prompt or its dismissal as proof of navigation. The next request requires a fresh scope. No caret coordinates or text are returned.

`no_visible_foreign`, `foreign_outside_area` and `foreign_too_small` distinguish absent or unusable child geometry from identity failures. `workbench_unverified`, `area_unverified`, `cards_unverified`, `sensitive_context`, `ambiguous`, `occluded`, `changed`, `stale`, `cue_unverified` and `timeout` are terminal for this attempt. A Host failure before a report can instead return `ok=false,status=unavailable` with a fixed reason category. Never infer a working or absent application from that failure.

## Boundaries

The Windows implementation requires the exact foreground root and lifetime, an installed and offline-verified main executable, and the existing execution, observation, authorization and input fences. The signed WXWorkWeb and Flutter candidates must belong to the same verified installation and process chain. An embedded host must prove the workbench document and its named application panel independently. The automatic path first accepts a unique exact actionable control in an aligned app grid. Unnamed cards can be recognized locally. A dedicated app-only panel without accessible cards requires a consistent visual grid and one exact caption. The optional shell proposal is restricted to the signed 5.0.16.6019 layout and the current user-confirmed rectangle.

All visual processing starts from a bounded client DC copy in memory. There is no desktop or full-window capture and no persistence or return of image bytes, OCR text or fingerprints. The visual verifier requires at least two rows and two columns, consistent icons and captions, and independent layout checks. Opening revalidates the page, binding, time, geometry, current host and an identical in-memory fingerprint for visual evidence. Any mismatch stops delivery. For confirmed shells the input epoch must still match before another read. A provider that cannot prove the required conditions receives no input.

## Offline verification

Run from a clean Windows checkout with the Rust toolchain and locked dependencies available. The ignored synthetic tests require the local Simplified Chinese OCR pack and Microsoft YaHei UI. The offline signer test reads installed executable metadata only. No running application or account is needed.

```powershell
$env:CARGO_TARGET_DIR = Join-Path $PWD 'target'
$env:CARGO_PROFILE_DEV_DEBUG = '0'
$env:DCC_CUA_NO_UPDATE_CHECK = '1'
$env:DCC_MCP_DISABLE_UPDATE_CHECK = '1'
$env:DCC_CUA_HOME = Join-Path $env:CARGO_TARGET_DIR 'test-cua-home'
vx cargo build --locked --offline -p dcc-cua-cli --bin dcc-cua
vx cargo test --locked --offline --lib -p dcc-cua-cli -p dcc-cua-host -p dcc-cua-core -p dcc-cua-platform-windows -- guide_tests guide:: navigation_tests workbench_region workbench_auto workbench_ocr::tests workbench_grid::tests
vx cargo test --locked --offline --lib -p dcc-cua-platform-windows -- --ignored workbench_ocr::tests::offline_synthetic workbench_grid::tests::synthetic_grid guide::automatic::trust::tests::offline_workbench_signers
Get-FileHash -LiteralPath .\target\debug\dcc-cua.exe -Algorithm SHA256
.\target\debug\dcc-cua.exe manifest
```
