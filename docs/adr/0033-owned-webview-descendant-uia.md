# ADR 0033: Owned WebView Descendant UIA Actions

## Status

Accepted

## Context

Tauri and other WebView2-based desktop applications expose Web content through
a renderer process that owns native child windows inside the selected
top-level window. Windows UI Automation correctly reports those controls as
descendants during observation, but the action guard rejected every ancestor
whose process ID differed from the selected root process. That made the
observed model menus and tool cards impossible to click through the semantic
route. A blanket cross-process exception would also admit detached windows,
unrelated embedded processes, and unowned overlays.

## Decision

The Windows UIA backend keeps a single exact PID/HWND authorization scope. A
foreign-process descendant is admitted for background semantic actions only
when all of the following are proven at action time:

- the UIA walk from the target reaches the exact scoped root;
- the process image is `msedgewebview2.exe`;
- the nearest native WebView ancestor has a visible child HWND whose native
  process ID matches the target renderer and whose native root is the selected
  top-level HWND;
- the target element and the native WebView ancestor each report on-screen
  status and finite bounds with positive dimensions;
- the observed renderer process ID and native HWND still match the element
  fence from the current observation.

The existing password, authentication, sensitive-target, and bounded-walk
guards continue to apply. Raw coordinate input, detached or reparented
windows, arbitrary renderer processes, overlays, and unverifiable geometry
remain refused.

## Consequences

### Snapshot and dispatch ownership

The same ownership rule applies before publishing a snapshot. An exact
PID/HWND lookup must still match the granted process creation time and
window thread. The live root and refreshed cache must agree on PID, HWND,
runtime identity and control type. A document can start a projection only
after its raw parent chain reaches that root.

For a WebView2 branch, the native child HWND and the renderer's live process
ancestry must both lead to the grant. The bounded parent walk checks birth
order, WebView2 image names, user and session. An HWND-less virtual control
inherits its nearest verified native ancestor on the same branch. Proofs are
cached by PID and HWND for one request and sampled again before publication
or dispatch. A provider that cannot establish a required relationship
cannot supply content or receive input.

The worker skips unverified branches and marks the result truncated. A
changed root, an unverified document-only request without an eligible
document, or changed ownership during the walk invalidates the result.
Only emitted nodes contribute focus, selection and document metadata.
Chrome-only views omit document metadata. A changed scope, filtered tree
or owner generation cannot supply an incremental token rebind.

An owned dialog is checked against the host. A standard menu needs live
GUI-thread proof. For Qt, the menu owner can be a child panel on that
thread when its native root is the granted HWND and the ownerless popup is
unique. Similar titles, overlapping rectangles and matching process names
are insufficient.

- WebView2 controls hosted by the explicitly selected window can be operated
  through fresh semantic UIA references without raw input or foreground
  activation.
- A stale observation cannot authorize an action after a renderer process or
  native HWND changes.
- No PID-wide or desktop-wide cross-process permission is introduced.

## Validation

PowerShell worker fixtures cover the verified WebView2 case, an unrelated
process, a detached HWND, an offscreen element, invalid bounds, and changed
process/HWND fences. A direct local-runtime validation against the official
WebView2 harness bound the exact top-level PID/HWND, observed the renderer
control in the fresh semantic tree, clicked `Increment` in background delivery
mode, and verified the DOM counter changed from `counter=0` to `counter=1`.

An attempted automated `dcc-cua-e2e` GUI test was not retained because the
Host-level `accessibility_snapshot` used by that harness truncates the WebView2
tree at 185 nodes before reaching `btn-increment`, so the target cannot be
selected there. The direct validation used the same runtime and UIA backend
with a 300-node semantic snapshot and completed successfully. Do not treat the
automated harness limitation as evidence that the action guard failed.
