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
3. Check every root above the target that covers the point. Each must be a
   foreign, visible, enabled layered window with transparent mouse handling,
   no activation, unrestricted display affinity and a successful
   [whole-window opacity read](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-getlayeredwindowattributes)
   with only `LWA_ALPHA` and alpha zero. Reject per-pixel or color-key
   uncertainty, nonzero opacity, active capture, menu or move/size states.
4. Check foreground, focus and capture ownership against the bound target.
   Recheck the physical hit and require the same target HWND or same-process
   child under that root. The final native identity and interruption guards
   still run before each mutation. Background threads can retain a thread-local
   active window even when the foreground queue belongs to another process.

[Win32 layered windows](https://learn.microsoft.com/en-us/windows/win32/winmsg/window-features#layered-windows)
describe mouse pass-through. [WindowFromPoint](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-windowfrompoint)
can skip disabled windows, so the hit alone is insufficient. Use
[GUITHREADINFO](https://learn.microsoft.com/en-us/windows/win32/api/winuser/ns-winuser-guithreadinfo)
to distinguish active capture from an inactive thread's focus record.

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
