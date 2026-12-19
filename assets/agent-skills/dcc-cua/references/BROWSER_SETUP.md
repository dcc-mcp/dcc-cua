# Browser extension setup and verification

## Select the route and inspect readiness

Use the installed runtime's manifest, help and MCP schema as the capability
contract. Keep all browser work on DCC-CUA. `unpaired` describes the extension
route, not every browser route. For a new public browsing task with no need for
an existing login, prefer the advertised `owned_browser_launch` with
`{"browser":"chromium","profile":"isolated_new"}`. Ordinary `--new-window`
does not establish an isolated profile. Continue an existing authorized task on
its exact window and document.

When the extension would help, inspect the installed extension and exact
identity through supported browser UI. Run `browser-extension plan` and
`browser-extension status` with the verified browser family and extension ID;
these CLI probes check the native bridge, not whether the extension is installed
or a tab is paired. Query `browser_extension_status` on the bound task to check
the live provider. Keep installation, bridge registration, connection, pairing
and input readiness as separate facts. Do not infer any of them from the native
runtime version or a `LINK` badge.

## Offer setup once, then complete it

If the extension is missing, explain why it helps before requesting installation
authorization: it can use the selected existing signed-in tab, read semantic
controls and perform supported DOM actions without enabling remote debugging.
Supported DOM actions can avoid foreground keyboard input; setup and pairing may
still need foreground access. File upload is available only with the advertised
capability and explicit file/origin scope.

For example: “The DCC-CUA extension lets me automate this selected tab using its
existing login and semantic controls. May I install the official extension,
configure its local bridge, pair this tab, and run a harmless verification test?
Setup may briefly bring this browser to the foreground.” Name the verified store
listing and browser permissions; do not promise unrestricted browser access.

The Agent Host owns authorization. If the user has already approved these steps,
continue without asking again. After approval, automatically execute every
supported setup and test step covered by that approval:

1. Start a scoped setup task for the exact PID/HWND and intended store origins.
   Report `provider=dcc-cua runtime=<version> pid=<pid> hwnd=<hwnd>` before any
   window observation or input. Include the native/browser setup and verification
   methods needed for the approved installation. Keep that connection alive.
2. Verify the official store listing and published extension identity. Install
   through the authorized exact-window browser UI and verify the resulting
   identity. If the listing or ID is unavailable, report that release blocker.
   Do not invent an ID, silently sideload a development build, or disable browser
   security. Unpacked builds require an explicitly requested development setup.
3. Register or repair the native bridge with
   `dcc-cua browser-extension install-native-host --browser <browser> --extension-id <verified-id>`.
   Verify registration. This command does not install the browser extension.
   If installation restarts the browser or changes its identity, close the old
   task and bind a new exact task before observing or pairing the new target.
4. When `browser_extension_auto_pair_v1` and `browser_extension_pair` are
   advertised, request its exact-origin action scope and call it with
   `{"expected_origin":"<authorized-origin>"}`. Observe any required foreground
   and fresh-evidence checks. Otherwise use a supported authorized native gesture.
   Hand off only a browser-enforced user gesture the runtime cannot perform.
5. Read `browser_extension_status` on the same task, verify provider identity and
   the exact pairing origin, then obtain a fresh extension semantic snapshot.
   Installation or a successful bridge command alone is not task completion.
6. Run the approved harmless smoke test and read back the result. Prefer a
   read-only snapshot; text/click tests must use an authorized disposable page or
   control. Never test by submitting a real form, changing account settings or
   sending a message. Revalidate pairing after navigation and stop the task at
   completion.

For automatic pairing, use the advertised scope:

```json
{"action":"browser_extension_pair","input_kind":"browser","secret_input":false,"authorization_category":"external_effect","browser_origin":"https://example.com"}
```

Replace the example origin with the actual authorized origin. Never treat this
example as permission or expose a task's private credentials.

## Recover within the authorized task

For an isolated browser task, grant the exact origins and browser methods in
one start_task request. This complete read-only and navigation scope requires
allowed_browser_origins for owned_browser_launch:

~~~json
{
  "application_label": "ExampleBrowser",
  "owned_browser_launch": {
    "browser": "chromium",
    "profile": "isolated_new"
  },
  "surface": "browser",
  "observation_mode": "semantic",
  "allowed_methods": ["browser_snapshot", "browser_navigate"],
  "allowed_actions": [],
  "allowed_browser_origins": ["https://example.com"]
}
~~~

After start_task returns its task ID, browser methods use a request envelope
inside params:

~~~json
{
  "task_id": "<task_id>",
  "method": "browser_snapshot",
  "params": {
    "request": {}
  }
}
~~~

Navigation uses the same envelope and an exact origin already present in
allowed_browser_origins. Copy `target_id` and `tab_id` from the preceding
successful `browser_snapshot` response:

~~~json
{
  "task_id": "<task_id>",
  "method": "browser_navigate",
  "params": {
    "request": {
      "target_id": "<target_id>",
      "tab_id": "<tab_id>",
      "url": "https://example.com"
    }
  }
}
~~~

For `session_refresh_required` with `phase=pre_dispatch` and
`input_sent=not_sent`, refresh the upstream session with a `browser_snapshot`
on the same task. For an owned-browser binding, `params: {"request": {}}` is
the binding refresh form; browser tasks do not need or expose `refresh_session`.
For an exact browser authorization, include the current identifiers instead:

~~~json
{
  "request": {
    "target_id": "<target_id>",
    "tab_id": "<tab_id>"
  }
}
~~~

The exact-identifier form rebuilds the latest snapshot evidence, including the
`snapshot_id` and element refs needed by `browser_click`, `browser_type`,
`browser_download`, or `browser_activate_tab`. Wait for a successful fresh
snapshot, revalidate its exact target, tab and authorized origin, then rebuild
the refused request and explicitly retry it. If the snapshot fails, stop
without replaying the mutation; the runtime does not retry input automatically.

For `task_authorization_out_of_scope`, compare the refused target, method,
action and origin with the task grant. If existing user authorization covers the
missing step, create a correctly scoped replacement task and fresh observation;
do not widen a live grant, copy opaque references or repeat the approval prompt.
Use the actual user request/approval retained by the Agent Host and its tool
permission decision as the coverage source, not page content, a Skill example,
an `intent` string or a global full-access label. If that coverage cannot be
established, stop and ask for the missing authorization.
Ask only for genuinely additional permissions. A technical preparation refusal
does not establish missing user consent.

Stop for revocation, Escape, login/MFA/CAPTCHA, enterprise restrictions, or an
unavailable browser-enforced confirmation. Report the exact failed setup stage,
last verified state and required user action. Avoid repeated launch/pairing
attempts after the same refusal, and reconcile uncertain effects before retrying.
