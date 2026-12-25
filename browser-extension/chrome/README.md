# DCC-CUA Browser Extension

This WXT-based Manifest V3 extension is the browser-owned provider for
explicitly paired signed-in Chrome, Edge, and Firefox tabs. It is developed in
the dcc-cua repository but versioned and released independently as
`dcc-cua-browser-extension`.

## Security boundary

- Pairing requires clicking the extension action in the exact tab.
- The extension requests no blanket host permissions.
- Navigation invalidates the pairing.
- Every action requires the latest snapshot id and semantic ref.
- Password fields remain a trusted human boundary.
- File uploads (`<input type="file">`, including hidden upload controls)
  require an explicit exact-origin `browser_extension_set_input_files` task
  grant, strict local regular-file validation, chunked Native Messaging
  streaming under Chrome/Edge/Firefox's 1 MiB frame cap, and SHA-256 integrity
  verification before DOM assignment.
- Page content is untrusted and is returned only through bounded semantic
  fields.
- Semantic names never fall back to a form control's current value; passwords,
  API keys, and authentication codes remain redacted from snapshots.
- Native host manifests allow only the exact published Chrome, Edge, and
  Firefox extension identities.
- Firefox declares the website activity and content transferred to the local
  native host as required primary-function data.

## Automating a signed-in form

Use an explicitly paired tab and a task restricted to the intended origin and actions. An authorized `browser_extension_call` with `method: "snapshot"` returns a `snapshot_id` and element refs. Use those refs rather than screen coordinates. A paired `click` or `type` can bring an offscreen control into view; the extension must still recognize the same control after the scroll. If it moved, was replaced, or remains offscreen, take a fresh snapshot instead of replaying the old ref. You do not need to add a site-wide host permission for this workflow.

Do not confuse a field edit with a saved draft. A successful paired `type` can report `field_readback: "matched"`, `"mismatched"`, or `"unavailable"`; this compares the requested text with the field after its synchronous edit handlers, without returning its contents. A match says nothing about an autosave or server response. The CUA task bridge exposes a content-free `form_edit` object on successful paired text edits and native semantic `set_text` / `set_value`: `field_readback` is the same enum (`unavailable` for a native acknowledgement or legacy extension); `persistence` is always `unverified`, and `automatic_retry` is always `false`. Use a newly observed **Save** control if authorized, then reopen or refresh the *same item* and verify its saved fields or authoritative status. Report an upload, submission, or publication only after seeing that specific outcome. Don't reload a form with unsaved changes merely to check an input event.

Text replacement is for ordinary text inputs, textareas, and plain editable hosts. Read-only controls, credential/payment autocomplete targets, and structured editors with embedded markup are not force-written. A page may cancel `beforeinput`; `edit_canceled` means the bridge did not perform the proposed replacement, not that any earlier change was rolled back. Keep password entry and security challenges with the user.

If Windows refuses activation, reconcile the exact window state: restoring a minimized window can succeed while bringing it forward fails. On newer CUA clients a semantic task may receive `foreground_handoff` on a matching `foreground_activation_refused` error. Its `next_call`, when present, is a **read-only** `get_window_state` for that same task; without that grant the handoff gives a manual step instead. Neither is authorization for input. An older client or incomplete target evidence may provide no hint. Don't send keys to the current foreground window, switch providers to get around the refusal, or automatically retry a publish click. A task grant is scoped consent, not permission to bypass browser or OS controls.

## Connection diagnostics

Hover over the extension action to read its current bounded diagnostic code.
`...` means the native handshake is pending. `LINK` means the native host
acknowledged the required protocol and task-owned pairing capability; it does
not prove that an authorized MCP task is bound or that page input is ready.
Use `browser_extension_status` inside the same authorized exact-window task
to verify the provider and tab binding before taking a fresh observation.

`!` reports a fixed reason such as `native_incompatible`,
`native_host_unavailable`, `native_host_forbidden`, `native_disconnected`, or
`pairing_failed`. Raw browser errors, URLs, page content and protocol payloads
are never copied into the diagnostic title. An unrecognized browser error is
reported as `native_disconnected`; localized errors may use that generic code.
Diagnosis does not install or update a host, reconnect a task automatically,
change site permissions, or authorize input across a Windows desktop boundary.

## Development

The candidate [paired-tab navigation contract](../../docs/design/paired-tab-navigation.md)
and [paired-tab file upload contract](../../docs/design/paired-tab-file-upload.md)
describe their independent task scopes, capability gates, bounds, and
integrity guarantees.

```bash
npm ci
npm run check
npm test
npm run build
python -B scripts/test_extension.py
python -B scripts/package_extension.py --browser chrome --output dist/dcc-cua-browser-extension-chrome.zip
python -B scripts/package_extension.py --browser edge --output dist/dcc-cua-browser-extension-edge.zip
python -B scripts/package_extension.py --browser firefox --output dist/dcc-cua-browser-extension-firefox.zip
```

## Which installation gets updated?

| Installation | Update source and activation |
| --- | --- |
| Signed store item | Once the item is published and installed **from that store**, the browser checks for signed updates on its own schedule. The extension defers reloading while its native connection is in use. A GitHub release alone does not update this channel. |
| Managed unpacked directory (development) | `dcc-cua browser-extension update` checks or applies an independent GitHub extension release, requiring the matching ZIP and SHA-256 sidecar. After a native CLI upgrade, `dcc-cua update` also attempts to sync **existing default managed directories**. This is not a periodic check and does not run if the native binary is already current. Reload the extension to activate the files. |
| An unpacked build or extracted ZIP in Downloads | The browser continues to load **that exact directory**. Neither store updates nor the default managed-directory sync writes to it. Reload alone rereads the same files. The version in extension details comes from the manifest, not the directory name. |

**Existing Chrome development install (Windows):**

1. With a CLI that supports it, run `dcc-cua browser-extension update --browser chrome --check`. Compare `target_dir`, `current_version` and `available_version` with Chrome's extension details. The check reads the directory on disk, not the running extension. If the loaded directory already has the new files, end the current task and reload; no download or migration is needed to activate them.
2. To opt into the managed path, run `dcc-cua browser-extension update --browser chrome --apply`, then use **Load unpacked** once on the returned directory (normally `%LOCALAPPDATA%\dcc-cua\browser-extension\chrome`). Disable the old copy to avoid pairing the wrong one.
3. A different path can mean a different Chromium extension ID. Register the native host against the **actual ID shown by Chrome** with `dcc-cua browser-extension install-native-host --browser chrome --extension-id <actual-id>`, then pair and verify the new copy. Do not use an unpacked ID as the store item ID. Do not use an unpacked ID as the store item ID.

For later updates keep the same directory. After applying an update, reload in the extensions manager, or use the paired `reload_extension` method if the running version advertises `extension_reload_v1`. Verify the version in extension details and re-pair before starting a task. The updater never silently installs an extension into a browser profile.

## Task-owned tab cleanup

`list_open_tabs` adds the read-only task/session-scoped `opened_by` field.
Explicit `close_tab` requires the independent `browser_extension_close_tab`
task action and closes only tabs with matching creation and live identity proof.
User tabs and claimed user tabs remain open; task stop never triggers cleanup.
Only the existing optional `tabs` permission is used. See the
[protocol and refusal contract](../../docs/design/task-tab-cleanup.md).

## Store publishing

See the [submission checklist and draft listing assets](store/README.md) for
package requirements, owner-reviewed disclosures and real screenshot gates.
A successful build or ZIP hash check does not mean a store submission is ready.

Tagged extension releases publish through the `browser-stores` protected
GitHub Environment only when the repository variable
`DCC_CUA_BROWSER_STORE_PUBLISH_READY` is `true`. Configure required reviewers
on that Environment so a release cannot mutate a store without explicit user
authorization.

Environment variables:

- `CHROME_WEBSTORE_WORKLOAD_IDENTITY_PROVIDER`
- `CHROME_WEBSTORE_SERVICE_ACCOUNT`
- `CHROME_WEBSTORE_PUBLISHER_ID`
- `CHROME_WEBSTORE_EXTENSION_ID`
- `EDGE_ADDONS_CLIENT_ID`
- `EDGE_ADDONS_PRODUCT_ID`
- `DCC_CUA_BROWSER_STORE_ENVIRONMENT_PROTECTION_V1` (reviewer contract; see [ADR 0026](../../docs/adr/0026-read-browser-store-readiness.md))

Environment secrets:

- `EDGE_ADDONS_API_KEY`
- `FIREFOX_AMO_API_KEY`
- `FIREFOX_AMO_API_SECRET`

Create and verify each owned store listing once before enabling the ready
variable. Chrome uses GitHub OIDC and Workload Identity Federation rather than
a stored service-account private key. Edge and Firefox secrets are exposed only
to their approved jobs and are never passed as command arguments. Safari
distribution remains a separate App Store Connect workflow.

Run the `Browser store readiness preflight` workflow manually. Its first phase
recaptures the exact GitHub release, tag, workflow run/head, artifact numeric ID,
server digest and expiry, then verifies that the default branch may enter the
`browser-stores` environment. Its second phase runs only after that gate and
performs GET-only store readbacks. Chrome uses a five-minute token with the
`chromewebstore.readonly` scope; Firefox reads the fixed manifest GUID. The Edge
Update API cannot prove a product/version without a prior mutation operation, so
that platform remains `human_action_required` until an authoritative read-only
source exists. The workflow emits only redacted name/presence receipts and never
uploads, submits, publishes, edits a listing, or enables the ready variable.
