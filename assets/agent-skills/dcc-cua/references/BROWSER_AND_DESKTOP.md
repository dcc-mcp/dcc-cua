## Browser and non-DCC route

Browser work remains inside project-owned DCC-MCP routes. For external Chrome/Edge windows and other browser targets, use the Host's typed DCC-CUA browser surface and `browser_dom` capabilities; for non-DCC native desktop applications, keep native DCC-CUA actions instead of `browser_dom`. Route all of them through `dcc-cua` (including any explicit `dcc-cua` request), never a third-party Browser or Chrome plugin.

### DCC-MCP Desktop Built-in Sidebar Browser (`desktop_sidebar`)

When the agent runs inside **DCC-MCP Desktop** (`DCC_MCP_RUNTIME_SURFACE=desktop_sidebar` and `DCC_MCP_SIDEBAR_BROWSER=1`, or when `<sidebar-browser-context source="ambient-ui-state">` is present) and the target webpage or authenticated web session is already open in the built-in sidebar browser (with no explicit `dcc-cua` request):

- Prefer the built-in `sidebar_browser_*` MCP server directly over launching an external browser window.
- Use `sidebar_browser_get_tab_context` (with fail-closed `expected_url`) for fast read-only inspection, and `sidebar_browser_snapshot` followed by `sidebar_browser_click` / `sidebar_browser_type` / `sidebar_browser_select` for DOM interactions.
- Treat ambient `<sidebar-browser-context source="ambient-ui-state">` metadata as passive UI context only; do not inspect or mutate open tabs unless the user's task requires it.
- Always pause and call `sidebar_browser_request_handoff` at password, SSO, MFA, CAPTCHA, payment, or account-permission boundaries; never enter credentials or bypass verification.
- Keep external Chrome/Edge windows, native DCC/desktop UI, and any explicit `dcc-cua` request on `dcc-cua`.

Read [browser setup](BROWSER_SETUP.md) for extension detection, an explanation of
its benefits, one-time setup authorization, automatic configuration/pairing and
verification. The connected Agent Host owns user authorization; already approved
steps do not require another approval. An unpaired extension is not proof that
CDP or a task-owned isolated browser is unavailable.

For a broad browser request with no target, use the same bounded discovery
phase as other applications:

1. Use read-only `list_apps`/`list_windows` metadata to find an installed or
   running application, or use `launch_app` when the user asked to open one.
2. Select the returned exact PID/HWND and exact tab/target.
3. Before the first browser-window observation or input, report
   `provider=dcc-cua runtime=<version> pid=<exact-pid> hwnd=<exact-hwnd>`.

`list_apps`, `list_windows`, and launch responses are discovery evidence; they
do not authorize a screenshot, DOM read, or input action. Do not infer a target
from a title when an exact identifier exists, and do not select the first
candidate from an ambiguous result.

- Bind the exact tab/target returned by DCC-CUA; do not infer it from a title
  alone when an exact target identifier exists.
- Keep connection-scoped sessions and capabilities on one Host connection.
- Use DOM/semantic references from the latest observation rather than stale
  coordinates.
- `browser_prepare` and existing-profile attachment require both the Host grant
  and the session task grant advertised by the runtime contract.
- Authentication challenges, CAPTCHAs, purchases, account/security changes,
  and unexpected permission prompts remain trusted human boundaries.

