# Exact window pixels and foreground input on Linux X11

To run foreground input on an independent display, see the
[private X11 workflow](private-x11-workflow.md). StageCut runs as a
separate window recorder inside that session.

The Linux route accepts `snapshot --pid PID --window-id XID --pixels-only`.
It is deliberately limited to an authenticated local Unix X11 display without a
compositor, a viewable unobscured rectangular window, and 24-bit TrueColor pixels.
The one-shot snapshot is read-only. A connected Agent Host can separately grant
`execute_action` with foreground `raw_input` scopes for `move`, `click`,
`drag` and `key_sequence` on a retained session. Click and drag use the
unmodified primary button. Each pointer sample and chord requires the same focused, unobscured
window, a live lease and a visible exterior execution frame. Escape checks run
throughout the sequence. Each pointer sample checks the destination before and after
moving the cursor. A drag stays on the bound client window for its entire
path. Applications must accept exact-window X11 events.
Keyboard focus may be on the bound top-level or a viewable descendant within
32 ancestry links, with every descendant owned by the same X11 client.
Each guarded action selects the eligible receiver focused when the action
starts. The screenshot binds the top-level pixel surface. A switch between
eligible children before action start is accepted. The action subscribes to
the selected receiver's lifecycle under the same server fence that reads focus,
retains that exact receiver, and revalidates it under every chord's fence.
Keys are delivered to that receiver. A focus change during the action,
receiver destruction and XID reuse, sibling, foreign-client child, or over-depth
ancestry refuses further delivery. When a held gesture is interrupted, the
runtime attempts a balancing pointer release only after acquiring the server
fence and verifying the original top-level survives. This best-effort release
can fail if the original receiver is unreachable.
The pinned focus must survive through post-delivery validation and cleanup.
A click that changes focus on release can return an uncertain-completion error
after delivery, requiring a fresh observation before any further action.
Capture compares the resolved eligible XID before and after encoding and retries
one changed frame before rejecting an unstable capture. The published
`focus_window` is zero when neither the bound window nor an eligible descendant
has focus. Focus moving between unrelated windows therefore leaves both resolved
samples at zero and does not itself trigger a retry.

Input-state checks use the core X11 logical keyboard and button state.
The button mask covers buttons 1 through 5. Synchronous device grabs can delay
logical state updates relative to physical input. Multi-master keyboard focus
tracking and extended button state require device-specific XInput2 support.
An active asynchronous keyboard grab can receive an entire Escape tap between
polls while focus stays fixed and the queried key state has returned to released.
That tap can be missed by this core-X11 route.
The pre-warp button check is best effort because a button can be pressed before
the subsequent WarpPointer request. A failed landing check is reported as an
attempted move and requires a fresh observation.
Activation, live capture, capture preparation and recording are unavailable
on this route. Wayland/XWayland, remote X11, shaped windows,
composited desktops and other pixel formats fail closed. These limits are also
advertised in the platform manifest; protocol method names are not capabilities.

The one-shot CLI selects a dedicated native SDK runtime with desktop preparation
and cursor rendering disabled, without installing a cursor theme. Its DCC-facing
tool inventory is empty, so accidental semantic or input dispatch is refused.
The pinned Try CUA Driver registers the optional `parse_visual_regions` entry in
the underlying SDK registry. DCC filters that entry from pixels-only inventory,
and the unavailable perception client refuses calls without a DCC capture
binding.
The SDK's independent `CUA_WAYLAND_NEST` startup opt-in is rejected before runtime
construction. Embedders that need the same startup behavior can use
`ComputerUseDriver::create_read_only_pixels()` in a dedicated process. Because
the pinned SDK retains a process-global cursor template, dcc-cua refuses to mix
read-only and general runtimes in either order, even after shutdown. Do not
construct a separate raw SDK runtime in that process. An already-running general Host
may have initialized its normal desktop services before a pixels-only task.

The pinned upstream Linux backend already offers X11 capture, but its persistent
MIT-SHM/XGetImage cache and ImageMagick fallback do not expose the per-session
window lifecycle, before/after publication proof or bounded transport needed
here. This narrow adapter uses the same already-resolved x11rb dependency for a
fresh GetImage on the retained exact-target connection; it does not duplicate
upstream accessibility or input APIs. Broader upstream backend reuse should wait
for equivalent evidence/deadline contracts rather than weakening these gates.

A retained X11 connection subscribes to the selected window's lifecycle before
reading its PID metadata. `/proc` start time and executable bind the process;
destruction or owner-property changes revoke the window even if its XID and PID
are immediately reused. Geometry, viewability, ancestor clipping and stacking are
checked before and after a fresh GetImage and PNG encoding. Layout events during
capture discard the frame. Any failed capture requires a new explicit session.
Native transport reads/writes share a three-second deadline; nonblocking local
connect fails immediately if unavailable. Stop drains an in-flight read before
releasing the connection. There is no implicit reconnect or retargeting.

X11 itself trusts its local same-user clients. `_NET_WM_PID` is client-provided
metadata, not a kernel security boundary; this route is not suitable for an
untrusted/malicious X server or peer client. OCR, dialog semantics, destructive
button authorization, and cross-application isolation are not provided here.

## Verification

Linux CI compiles the pull-request head and exercises native windows in Xvfb.

- The core session test verifies a fresh second frame, no SDK/provider/input
  calls, refusal after destroy/recreate with the same PID/XID, and cancellation
  while a private Xvfb server stalls, followed by bounded stop without publication.
- A native shape test admits a full-screen sibling whose X11 bounding shape
  is empty or wholly outside the target. One overlapping pixel refuses capture.
  Shape changes remain part of the publication fence.
- The real read-only SDK constructor exposes an empty DCC-facing tool inventory;
  constructor configuration and CLI isolation tests cover disabled preparation
  and absence of theme/configuration writes. The optional SDK perception entry
  remains unavailable without a DCC capture binding.
- The release CLI test verifies actual red and blue PNG pixels, exact selection
  between two windows with one PID, and rejection of wrong PID, activation,
  Wayland, remote DISPLAY, occlusion, hidden and closed targets. Failed commands
  must not create an output image.

The Blender workflow runs on a separate Xvfb display with Openbox. One click
sets the viewport context. A modeling batch and a rigging batch reuse the
preceding action's observation. The fixture checks mesh geometry, bone
parentage, animation keys and interpolation through Blender's scene data.
The pointer script checks the viewport's free motion, primary press and
release, and intermediate motion while the primary button is held.
