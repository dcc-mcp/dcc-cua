# Paired-tab file upload (`dom_set_input_files_v1`)

## Overview

When operating on an already-logged-in browser tab via the paired `dcc-cua`
browser extension (such as YouTube Studio, GitHub, Figma, or X — where CDP is
unavailable and a native OS file picker cannot be automated safely), callers can
attach local files to an observed `<input type="file">` control — including
visually hidden file inputs (`display: none`, `opacity: 0`, `0×0`, `hidden`)
that modern web uploaders place behind custom upload buttons.

This capability adds **no browser permissions** (`activeTab`, `nativeMessaging`,
`scripting`, `storage` remain unchanged) and preserves the strict trusted-human
boundary on password/credential fields (`input[type="password"]` remains
`sensitive: true` and `trusted_human_required`).

## Authorization and request

Use one persistent MCP connection and an existing exact native browser target.
The task must grant `browser_extension_call`, its exact `allowed_browser_origins`
entry, and this independent exact-origin action scope:

```json
{
  "action": "browser_extension_set_input_files",
  "input_kind": "browser",
  "secret_input": false,
  "authorization_category": "external_effect",
  "browser_origin": "https://studio.youtube.com"
}
```

A `click`, `type`, `browser_extension_navigate`, observation-only, credential,
or another-origin grant never authorizes file upload.

Take a fresh task-owned extension snapshot (`method: "snapshot"`). Enabled
`<input type="file">` controls appear with:

- `role`: `"file_input"`
- `actions`: `["set_input_files"]`
- `visibility`: `"in_viewport"`, `"offscreen"`, or `"hidden_file_input"`
- `states.sensitive`: `false`
- `states.file_input`: `true`
- `states.multiple`: `true | false`

Then call `browser_extension_call`:

```json
{
  "task_id": "RETURNED_TASK_ID",
  "method": "browser_extension_call",
  "params": {
    "provider_id": "RETURNED_PROVIDER_ID",
    "expected_origin": "https://studio.youtube.com",
    "method": "set_input_files",
    "params": {
      "snapshot_id": "LATEST_SNAPSHOT_ID",
      "ref": "p1:12",
      "files": ["/absolute/path/to/showcase.mp4"]
    },
    "timeout_ms": 30000
  }
}
```

## Bounds, chunking, and TOCTOU integrity

1. **Path & size validation in Host**: 1..32 files, each an absolute path
   without `..`, resolving directly via `symlink_metadata` to an existing
   regular file (no symlinks or directories), at most 128 MiB per file and
   256 MiB total. The Host hashes each file in a blocking worker and binds
   only `file_count`, `total_bytes`, and `files_sha256` (never raw file content
   or full local paths) into the action-confirmation record.
2. **Capability gate**: The paired extension must advertise
   `dom_set_input_files_v1`. Older extensions fail closed with
   `set_input_files_unsupported` before reading any file.
3. **Chunked Native Messaging streaming**: Because Chrome, Edge, and Firefox
   enforce a 1 MiB host-to-extension Native Messaging message limit, the native
   relay streams each authorized file in 512 KiB raw chunks (`upload_chunk`,
   max 699,052 base64 chars per frame) under the Host-owned deadline.
4. **End-to-end SHA-256 verification**: The relay re-hashes every streamed byte
   and refuses to send the final `set_input_files` commit if the file changed
   on disk (`upload_digest_mismatch`). In secure contexts, the content script
   verifies `crypto.subtle.digest("SHA-256", ...)` again before assigning
   `element.files = dataTransfer.files`, dispatching `input` and `change`,
   consuming the snapshot one-shot, and freeing staged memory.
