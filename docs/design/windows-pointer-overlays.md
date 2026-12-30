# Windows pointer delivery under overlays

Issue [#590](https://github.com/dcc-mcp/dcc-cua/issues/590) describes an
NVIDIA Overlay covering a visible control. The decision is per physical point
and per mutation. No vendor, title or executable gets blanket permission.

## Decision

1. Require a fresh authorized exact-window pixel observation. Refuse any
   redacted point or drag path before native dispatch. Keep full-visibility
   checks for keyboard input and all existing capture exclusions.
2. When a higher root overlaps the requested point, use the original complete
   Z-order traversal. Fail on missing geometry, changed ownership or identity,
   failed DWM proof, hidden target, sibling popup or an ambiguous hit.
3. Check every root above the target that covers the point. Require a foreign,
   visible, layered, mouse-transparent, nonactivating or disabled topmost
   window with unrestricted display affinity. Check the
   [layer attributes](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-getlayeredwindowattributes).
   Whole-window alpha zero is the ordinary passive case. Disabled topmost
   windows can also qualify for input with a successful zero-flags, zero-byte
   read (#654). The separate comparison below applies only to pointer input.
   Reject failed reads, color keys, active capture, menu and move/size states.
4. Check foreground, focus and capture ownership against the bound target.
   Recheck the physical hit and require the same target HWND, same-process
   child or a verified WebView2 browser child under that root.
   The final native identity and interruption guards
   still run before each mutation. Background threads can retain a thread-local
   active window even when the foreground queue belongs to another process.

[Win32 layered windows](https://learn.microsoft.com/en-us/windows/win32/winmsg/window-features#layered-windows)
describe mouse pass-through. [WindowFromPoint](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-windowfrompoint)
can skip disabled windows, so the hit alone is insufficient. Use
[GUITHREADINFO](https://learn.microsoft.com/en-us/windows/win32/api/winuser/ns-winuser-guithreadinfo)
to distinguish active capture from an inactive thread's focus record.

## Nonredirected visuals and WebView2

In [#726](https://github.com/dcc-mcp/dcc-cua/issues/726) the foreground
control was a WebView2 child. SkyDive had both an interactive strip and a
screen-sized layer. A nonredirected composition window can use a global
opacity multiplier of 255 even when the visual tree paints only a small area.
The multiplier alone cannot establish what is visible underneath.

Only an enabled, topmost, layered, mouse-transparent, nonactivating
`WS_EX_NOREDIRECTIONBITMAP` window with unrestricted affinity and exactly
`LWA_ALPHA` at 255 can request the additional comparison. A bounded worker
compares a fresh exact-HWND WGC frame against a [layer-inclusive desktop
read](https://learn.microsoft.com/en-us/windows/win32/api/wingdi/nf-wingdi-bitblt)
inside the grant. Each 33×33 physical neighborhood must have opaque,
nonuniform target content and identical RGB. Only the union of these
neighborhoods participates in the covering-stack check and GDI destination
clip. A panel outside a bent path cannot block the comparison simply because
it is inside the bounding box. Existing observation redactions between drag
samples still apply. The scratch rectangle must
fit inside the target and at most 2,097,152 pixels. Unknown geometry,
screen-edge clipping, changed window stacks and mismatched pixels fail
closed. The worker returns no image. The comparison is specific to one
preflight or mutation. Only the D3D device can be reused between checks.
Fast motion or a featureless surface can still cause refusal.

For pointer input through an overlay, an out-of-process hit must be a visible
native child of the exact foreground HWND, owned by a direct WebView2
browser child process of the bound application. Check the live process
handle, creation order, image, authentication ID, session, HWND, class and
thread. Pin that recipient for the gesture. Other embedded processes and
detached windows remain ineligible. This does not expand keyboard, UIA,
screen recording or screenshot permissions.

Run the opt-in test on an interactive Windows desktop with a passive
nonredirected layer over the fixture. It exercises the single-point proof,
13-point and 201-point drag routes, the final point and the appearance of
an interactive cover.
It sends no input and leaves other applications alone.

~~~powershell
cargo test --locked -p dcc-cua-platform-windows live_composited_overlay_point_and_drag_preflight -- --ignored --test-threads=1
~~~

## Exact-window snapshots

The same-executable desktop route can succeed with nearly every pixel black.
For a non-strict snapshot without related popups and with a proven transparent
root, try an exact HWND WGC frame. Recheck the overlapping roots in Z order
across that frame. Mask all remaining intersections independently, including
small controls below transparent roots and frame margins outside the DWM bounds.
Discard a changed proof. An unavailable WGC source retains the original desktop
masks. Desktop readback, keyboard visibility and live recording keep their own
checks. A StageCut HWND recording supplies no input authority.

Look for `exact_window_wgc_passive_overlay`, `window_content` and the physical
`redacted_rectangles`. The desktop may still report `root_overlap`. A masked
pixel is refused before dispatch. A newly obstructed point at the native
boundary reports the failed recipient, layer or focus check. Prefer an
authorized observed control when available and verify the resulting state.

## Reproduce with an isolated test window

Compile the two test programs into one fresh directory from the repository root.

~~~powershell
$compiler = "$env:WINDIR/Microsoft.NET/Framework64/v4.0.30319/csc.exe"
$source = (Resolve-Path scripts/fixtures/windows_pointer_overlay.cs).Path
& $compiler /nologo /target:winexe /out:OverlayProbe.exe /r:System.Windows.Forms.dll /r:System.Drawing.dll $source
& $compiler /nologo /target:winexe /define:PATCH /out:DccPointerPatch.exe /r:System.Windows.Forms.dll /r:System.Drawing.dll $source
~~~

Launch OverlayProbe.exe via DCC-CUA and bind its exact PID/HWND. Report the
binding before observation or input. Use one foreground pixels-only task
with a click scope, fresh images before each action, and a readback after it.
Check the overlay process and rectangle before and after each probe. A patch
is temporary and switching modes replaces the process. Do not count results
across a replacement, timeout, or change of foreground.

| Condition | Expected observation |
| --- | --- |
| No overlay | Clicking Target increments the counter once. |
| Pass through | The live test patch covers Target. A click increments the counter once. |
| Interactive | The patch receives the hit test. DCC-CUA refuses before dispatch and the counter stays unchanged. |
| Same executable via launch argument `sibling` | A transparent patch can use the fenced WGC route. Any still-redacted point remains unavailable. |
| Add launch argument `tinted` | Pass through creates a mouse-transparent patch with 22% opacity. Refuse the covered point. |

Choose Finish to release both fixture windows. The target also expires after 15 minutes.
This harness tests the Windows
mechanism. A specific vendor overlay may have different flags or capture
behavior. Never confirm application success from the delivery receipt alone.
