# Semantic Tab Groups & CUA Semantic Memory Architecture

- **Status**: Proposed / Implementation in progress
- **Tracking Issues**:
  - Issue #512: Cross-platform semantic tab groups and group-first lookup (`browser-extension/chrome` + `dcc-cua-browser`)
  - Issue #513: CUA semantic memory store and cheap-verify fast-path cache (`dcc-cua-core` + CLI/Host)
- **Scope**: Continuous desktop, DCC, and browser automation with fail-closed security boundaries.

---

## 1. Motivation

Long-running agentic workflows repeatedly return to the same workspaces: a CI dashboard (`Orange CI`), a documentation PR (`LB-549 Markdown`), a release checklist (`PyPI Release`), or a specific DCC viewport and dialog. Without structured indexing and memory, agents pay two recurring costs:

1. **Tab sprawl & blind scanning (Browser)**: Agents either scan every open browser tab or spawn duplicate orphan tabs instead of reusing an existing workspace tab.
2. **Repeated full-tree observation (Desktop / DCC / Browser)**: Agents re-capture full accessibility/DOM snapshots and rediscover known application quirks (e.g. QML `set_value` no-ops, controls lacking `InvokePattern`) on every turn.

This document specifies two complementary, privacy-safe subsystems that eliminate both costs while strictly preserving DCC-CUA's fail-closed `exact_tab_binding` and `policy.json` security model.

---

## 2. Part I — Cross-Platform Semantic Tab Groups (Issue #512)

### 2.1 Dual-Track Cross-Browser Design

Browser support for native tab groups spans Chromium-based browsers (Chrome, Edge, Brave) and Firefox 140+, but requesting `tabGroups` as a mandatory install-time permission would widen the extension's default permission footprint. DCC-CUA therefore implements a **dual-track** design behind a single logical interface:

| Track | Activation Condition | Storage / Backing API | Default Permissions Impact |
| --- | --- | --- | --- |
| **Native Track** (`"native"`) | `browser.tabGroups` + `browser.tabs.group` are present **and** optional permission `tabGroups` is granted | `chrome.tabGroups` / `browser.tabGroups` + `tabs.group` (supplemented by virtual metadata for `origin_patterns` / `paired_tab_ids`) | Declared under `optional_permissions: ["tabGroups"]`; required `permissions` remains `["activeTab", "nativeMessaging", "scripting", "storage"]` |
| **Virtual Fallback Track** (`"virtual"`) | Optional `tabGroups` permission is not granted, declined, or API is unavailable | `browser.storage.local` under key `dcc_cua_virtual_tab_groups_v1` | Zero additional permissions required |

#### Virtual Store Record Schema

```json
{
  "orange-ci": {
    "group_key": "orange-ci",
    "title": "Orange CI",
    "color": "orange",
    "origin_patterns": ["https://ci.example.com"],
    "paired_tab_ids": [42],
    "member_tab_ids": [42, 43],
    "updated_at": 1765000000000
  }
}
```

- `group_key` is a deterministic normalized slug derived from the group title (trimmed, lowercased, non-alphanumeric runs collapsed to `-`, bounded to 128 chars). When two native groups share a title, each gets a disambiguated key `<base>#<nativeGroupId>`; these keys are preserved verbatim across storage round-trips.
- Both TypeScript and Rust bound string fields by Unicode code-point count (not UTF-16 code units), so a name accepted by the Rust bridge is also accepted by the extension.
- Supported colors match the cross-browser `tabGroups.ColorEnum`: `grey`, `blue`, `red`, `yellow`, `green`, `pink`, `purple`, `cyan`, `orange`.
- Explicit virtual group membership (`member_tab_ids`) is persisted separately from `paired_tab_ids` so unpaired assigned tabs survive listing/lookup without gaining pairing authority.
- Closed tabs are pruned from both `paired_tab_ids` and `member_tab_ids` via `browser.tabs.onRemoved` inside a serialized read–modify–write queue.
- Users can opt in or out of the optional `tabGroups` permission from the extension Options panel (`browser.permissions.request({ permissions: ["tabGroups"] })`).

### 2.2 Bridge & Protocol Primitives (`dcc-cua.browser-extension.v1`)

All four methods are implemented in the browser extension under `dcc-cua.browser-extension.v1` and advertised by the extension via the `semantic_tab_groups_v1` capability in `hello`.

### Task-scoped group lookup

The default MCP and `task-jsonl` task routes expose read-only `list_tab_groups`
and `resolve_tab_in_group` submethods of `browser_extension_call`. Update and
pair an extension that advertises `task_tab_group_lookup_v1`, then use its
provider ID and paired origin. The task must allow `browser_extension_call`
and the requested URL origin. Listing is limited to groups with live tabs in
the paired browser window. Resolution requires both the group name or key
and an exact HTTP(S) URL. It ignores same-origin lookalikes and never creates
a tab or group.

For example, with an active browser task, either transport accepts these
`dcc_cua_task_call` arguments:

```json
{
  "task_id": "<task>",
  "method": "browser_extension_call",
  "params": {
    "provider_id": "<paired provider>",
    "expected_origin": "https://ci.example.test",
    "method": "resolve_tab_in_group",
    "params": {"group": "Orange CI", "url_hint": "https://ci.example.test/runs/123"}
  }
}
```

If the result identifies the already paired tab, continue using that provider.
If `requires_explicit_pairing` is true, select the existing tab in the bound
browser window and call the separately authorized `browser_extension_pair`
with its `expected_tab_id` and origin. Verify the paired document before
operating. The lookup does not activate tabs or give them DOM authority.
For unpaired tabs, enable URL lookup in the extension options to grant the
optional `tabs` permission. When the browser withholds URL metadata, the
result can report `metadata_unavailable`. Tab and group IDs are session-local,
so rediscover them by name and URL when a browser restarts.

The extension protocol also supports the following lower-level group methods:

| Method | Request Parameters (beyond `session_nonce` + `tab_id`) | Result Summary |
| --- | --- | --- |
| `list_tab_groups` | *(none)* | `{ track, groups: SemanticTabGroup[] }` (in native mode, includes pending metadata-only groups with `native_group_id: null`) |
| `ensure_tab_group` | `title`, optional `color`, optional `origin_patterns` | `{ track, group, created }` |
| `assign_tab_to_group` | `group`, optional `target_tab_id` (defaults to paired `tab_id`), optional `color`, optional `origin_pattern` | `{ track, group, tab_id }` |
| `resolve_tab_in_group` | `group`, optional `url_hint`, optional `title_hint`, optional `create_if_missing`, optional `color` | `{ group, track, matched_by, tab_id, url, title, requires_explicit_pairing, created, metadata_unavailable? }` |

### 2.3 Group-First Lookup Order

When resolving a tab for a named workspace group (`resolve_tab_in_group`), the extension (`tab-groups.ts`) builds group membership and candidate details from a single tab snapshot and applies deterministic priority:

1. **`paired_tab`**: If the currently paired `tab_id` belongs to the matching group and is live in the tab snapshot, return it immediately with `requires_explicit_pairing: false`.
2. **`origin_hint`**: Among tabs in the matching group, compare parsed URL origins strictly before checking path prefixes, preferring exact URL > path prefix > same origin.
3. **`title_hint`**: Among tabs in the matching group, match a case-insensitive substring of `title_hint` against the tab title.
4. **`group_tab`**: If no hint was supplied and the group already contains tabs, prefer the active tab in the group, otherwise the first tab in the group.
5. **`created_tab` (extension-only)**: Only when `create_if_missing: true`, `url_hint` is a valid credential-free `http://` or `https://` URL, **and** no existing group member had unreadable metadata under `activeTab` (`metadata_unavailable !== true`), create a new tab at `url_hint` and assign it to the group (closing the newly created tab if grouping fails before assignment).
6. **`none`**: Otherwise return `tab_id: null` (with `metadata_unavailable: true` if group members existed whose URL/title could not be read under `activeTab`) without spawning an orphan or duplicate tab.

### 2.4 Rust Bridge Integration (`crates/dcc-cua-browser`)

`dcc_cua_browser::tab_groups` provides:

- Strongly typed models (`SemanticTabGroup`, `TabGroupColor`, `TabGroupTrack`, `TabGroupMatchKind`, `TabGroupResolution`, `TabCandidate`) serialized identically to the extension protocol.
- Fail-closed request validation (enforcing protocol bounds on the raw emitted strings and rejecting credential-bearing `url_hint` / `origin_pattern` values) and native-host request framing helpers (`frame_list_tab_groups_request`, `frame_ensure_tab_group_request`, `frame_assign_tab_to_group_request`, `frame_resolve_tab_in_group_request`) bound to a `BridgePairingContext { session_nonce, tab_id }`.
- Pure, side-effect-free group-first resolution (`resolve_candidate_in_group`):
  - **No creation path**: `resolve_candidate_in_group` never creates browser tabs (`created_tab` is extension-only); when no candidate matches, it returns `TabGroupMatchKind::None`.
  - **Live-tab proof required**: returning `TabGroupMatchKind::PairedTab` requires `candidates` to contain the live `TabCandidate` for `paired_tab_id`; an empty `candidates` slice never resolves a paired tab.

---

## 3. Part II — CUA Semantic Memory & Cheap-Verify Fast-Path Cache (Issue #513)

### 3.1 Local Storage Layout

Semantic memory is stored locally alongside `policy.json` under `~/.dcc-cua/memory/`:

```text
~/.dcc-cua/
├── policy.json
└── memory/
    ├── l1_workspaces.json   # L1 Workspace / Target Index
    ├── l2_elements.json     # L2 Element & Quirk Cache
    └── l3_procedures.json   # L3 Verified Procedure Snippets
```

### 3.2 Three-Tier Memory Schema

#### Tier L1 — Workspace / Target Index
Maps a human-meaningful `workspace_tag` (e.g. `orange-ci`, `maya-rigging`, `lb-549-markdown`) to its last known routing metadata:

```json
{
  "workspace_tag": "orange-ci",
  "app_profile": "browser-chromium",
  "window_title_pattern": "*Orange CI*",
  "tab_group": "Orange CI",
  "url_origin": "https://ci.example.com",
  "last_target": {
    "process_name": "chrome.exe",
    "window_id": 4096,
    "tab_id": 42
  },
  "confidence": 0.92,
  "hits": 14,
  "misses": 1,
  "updated_at_unix_ms": 1765000000000,
  "ttl_seconds": 604800
}
```

#### Tier L2 — Element & Quirk Cache
Keyed by `(profile_id, surface_id, semantic_intent)` to avoid re-discovering selector strategies and host-specific UI quirks:

```json
{
  "profile_id": "houdini-qt",
  "surface_id": "parameter-pane",
  "semantic_intent": "set_frame_range_end",
  "preferred_route": "uia_focus_then_paste",
  "selector_signature": {
    "role": "Edit",
    "automation_id": "parm_f2",
    "ancestor_roles": ["Pane", "Group"]
  },
  "known_quirks": [
    "qml_set_value_noop",
    "no_invoke_pattern"
  ],
  "confidence": 0.88,
  "hits": 9,
  "misses": 0,
  "updated_at_unix_ms": 1765000000000,
  "ttl_seconds": 2592000
}
```

Common quirk flags include `qml_set_value_noop`, `no_invoke_pattern`, `opens_external_window`, `requires_foreground_focus`, and `virtualized_list_scroll`.

#### Tier L3 — Verified Procedure Snippets
Stores bounded, parameterized `task-script` step templates together with lightweight expected post-state digests (e.g. active surface ID, URL origin, or element count hash) so multi-step routines can run with cheap post-step checks instead of full snapshots.

### 3.3 Memory-First + Cheap-Verify + Fail-Closed Fallback

```text
  [Agent Intent + optional workspace_tag]
                     │
                     ▼
        ┌─────────────────────────┐
        │ 1. Lookup L1/L2/L3 Hint │
        │ (TTL & confidence gate) │
        └────────────┬────────────┘
                     │ hit?
          ┌──────────┴──────────┐
          │ yes                 │ no
          ▼                     ▼
  ┌───────────────────┐  ┌─────────────────────────┐
  │ 2. Cheap Verify   │  │ Full Observation Path   │
  │ - exact window/tab│  │ (snapshot / discovery)  │
  │ - narrow selector │  └────────────┬────────────┘
  │ - state digest    │               │
  └────────┬──────────┘               │
           │ verified?                │
     ┌─────┴──────┐                   │
     │ yes        │ no (stale)        │
     ▼            ▼                   │
  ┌────────┐  ┌──────────────────┐    │
  │FastPath│  │Decay / Invalidate│────┘
  │Execute │  │Record Miss       │
  └───┬────┘  └──────────────────┘
      │
      ▼
  [Record Hit & Refresh TTL]
```

- **Confidence & Decay**: Successful cheap-verify hits increment `hits` and raise `confidence` asymptotically toward `1.0`; stale verifications increment `misses`, decay `confidence`, and evict or invalidate entries once below threshold or past `ttl_seconds`.
- **Fail-Closed Fallback**:
  - For **pre-action** cheap-verify checks (L1/L2 target and selector verification), any mismatch immediately aborts the fast-path before executing any mutation and falls back to the standard full snapshot + policy-checked path.
  - For **post-step** L3 digest checks (which run after a step has already executed), a mismatch halts subsequent steps without blindly retrying the completed step, invalidates the stale procedure entry, and falls back to full observation to reconcile current state.

### 3.4 How Part I and Part II Connect

An L1 memory entry for a browser workflow stores `tab_group` (e.g. `"Orange CI"`) and `url_origin`. On resume, the runtime queries L1 -> calls `resolve_tab_in_group("Orange CI", url_hint=url_origin)` and handles three distinct outcomes:

1. **Resolved paired tab** (`tab_id != null` and `requires_explicit_pairing == false`): enter the L2/L3 cheap-verify fast-path directly.
2. **Resolved unpaired tab** (`tab_id != null` and `requires_explicit_pairing == true`): prompt or require explicit user pairing of that specific tab before any DOM interaction.
3. **No tab resolved** (`tab_id == null`): return to discovery or user selection (e.g. inspect `metadata_unavailable`, ask the user to open/select a tab, or explicitly create one if allowed) rather than attempting to pair a non-existent tab.

---

## 4. Security & Privacy Boundaries

Both Semantic Tab Groups (#512) and Semantic Memory (#513) obey strict non-bypassable invariants:

1. **Indexing / Hints Only — Never Authorization Grants**:
   - Tab groups NEVER bypass `exact_tab_binding` (`session_nonce` + `tab_id` pairing), foreground window checks, or `policy.json` domain/app allowlists.
   - Any tab resolved from a group that is not the currently paired tab MUST return `requires_explicit_pairing: true` and cannot receive DOM read/write commands (`snapshot`, `click`, `type`, `set_input_files`, `navigate`) until explicitly paired by the user.
   - All tab-group native bridge methods (`list_tab_groups`, `ensure_tab_group`, `assign_tab_to_group`, `resolve_tab_in_group`) require an active paired session (`session_nonce` + `tab_id`) just like every other non-`ping` protocol v1 method.
   - Semantic memory entries NEVER grant permission to act on a window, origin, or file; every action still passes live `policy.json` authorization.
2. **Minimal Permissions**:
   - The browser extension keeps `permissions: ["activeTab", "nativeMessaging", "scripting", "storage"]` with no `host_permissions` and no `<all_urls>`.
   - `tabGroups` is strictly an `optional_permissions` entry; denying it degrades cleanly to the virtual `storage.local` track.
3. **Strict Privacy Exclusion in Memory**:
   - `~/.dcc-cua/memory/` MUST NEVER store passwords, secret handles' plaintext values, session cookies/tokens, raw screenshots, clipboard contents, or arbitrary page body text.
   - Only structural metadata (workspace tags, origins without credentials/query secrets, normalized group titles, selector signatures, quirk flags, and opaque digests) is persisted.
4. **Fail-Closed Validation**:
   - URLs in `url_hint` and `origin_patterns` are restricted to `http:` / `https:` with no embedded credentials (`username`/`password`).
   - All string fields, array lengths, and group keys are strictly bounded in both TypeScript (`protocol.ts`, `tab-groups.ts`) and Rust (`dcc-cua-browser/src/tab_groups.rs`).
