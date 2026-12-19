# Task-owned browser tabs

The paired extension advertises `task_tab_cleanup_v1`. With the existing optional
`tabs` permission, `list_open_tabs` includes a read-only `opened_by` field:

| Value | Evidence |
| --- | --- |
| `task` | `resolve_tab_in_group` created the tab with `create_if_missing: true` |
| `page_from_task_tab` | The tab's `openerTabId` matches the paired tab during an authorized click dispatch |
| `user_or_unknown` | No matching task/session creation record or identity proof |

The native relay injects `task_scope` from the authenticated task owner. Callers
cannot override it through `browser_extension_call` params. Records bind this
scope and the pairing session nonce to the exact tab ID, browser window ID, and
initial URL. Neither `claim_tab` nor pairing establishes creation ownership.
Another task or pairing session sees `user_or_unknown`, even for the same URL.
The Host's existing group lookup remains read-only; it does not enable creation.

Opener attribution is restricted to the click dispatch interval, not the entire
pairing lifetime. Unrelated openers and late popups stay unknown. Failed clicks
discard their child records. Real pointer or keyboard activity in the paired
page cancels the interval and discards child attribution, independently of the
visual human-yield preference. When browser metadata cannot prove the origin,
the extension keeps the tab rather than inferring ownership from title or URL.

Records are memory-only and bounded to 128 entries; eviction and extension
worker restart lose eligibility for cleanup. Removal, replacement, detaching a
tab from its window, or subsequent navigation invalidate its record. An initial
pending URL may commit once to that exact URL; redirects lose proof. A pending
navigation is never eligible for closing. Reloading the same URL after the
initial load also invalidates ownership.

## Explicit close operation

Use `browser_extension_call` with `method: "close_tab"` and
`params: {"tab_id": 12}`. It requires browser input authorization and the separate
exact-origin `browser_extension_close_tab` action scope (`input_kind: "browser"`,
`secret_input: false`, `authorization_category: "external_effect"`, and
`browser_origin` equal to the paired origin). Activation authorization alone
does not authorize closing. The native protocol uses `target_tab_id` together
with the relay-injected task scope and the current pairing binding.

The extension closes only a recorded tab belonging to that task and session,
including a recorded popup in its original window. It rechecks authorization,
human pause, optional permission, live tab ID, recorded window, URL, and record
identity immediately before issuing `tabs.remove`. A missing, foreign, navigated,
reused, or otherwise uncertain identity is refused. User tabs, claimed user
tabs, and user-opened paired tabs stay open. The operation never searches for
another tab by title or URL and never retries an uncertain close.

Each explicit one-tab operation returns a redacted receipt containing only
`closed`, `kept`, `refused` counts and a typed `reason`:

| Reason | Counts (`closed`, `kept`, `refused`) |
| --- | --- |
| `closed` | `1, 0, 0` |
| `tab_not_owned` | `0, 1, 1` |
| `tab_identity_changed` | `0, 1, 1` |
| `tab_close_failed` | `0, 1, 1` |

Refusal receipts omit URLs, titles, owner identifiers, and browser error text.
Authorization, human-pause, and permission errors use existing protocol errors.
Task stop, unpair, and disconnect never close tabs automatically; this contract
does not implement an automatic cleanup opt-in. Default MV3 permissions and
optional permission declarations are unchanged.
