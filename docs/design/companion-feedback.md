# Optional companion feedback

CUA owns target authorization, native input fences and the default cursor.
Agent Buddy is an optional presentation service. A connected pipe alone is
insufficient to delegate presentation: session registration and the daemon PID
must be confirmed first.

When the service is absent or disconnects, active sessions restore the normal
CUA cursor and report `managed_by: dcc-cua`. A later confirmed connection can
take over the same session. Missing-service probes are bounded and throttled;
they do not install or launch a companion implicitly.

On Windows, discovery checks the Agent Buddy v2 pipe, then the older DCC Buddy
v2 pipe. `AGENT_BUDDY_ENDPOINT` takes precedence over `DCC_BUDDY_ENDPOINT`;
an explicit endpoint never falls through to an unrelated daemon. Both use the
published v2 wire protocol.

Pixels-only session status reads the live native window and reports the Host
lifecycle. It never asks an unstarted accessibility session for its state.

Explicit process launches publish a named connecting state before a window
exists, then publish the observed PID while waiting for a window. Command
lines and executable paths are not included. Stop and connection cleanup also
end these launch sessions.

Companion overlays yield during pixel capture and physical input, and restore
afterward. This does not bypass occlusion, desktop or foreground checks. A
failed yield still goes through the native fence and cannot authorize input.

The companion owns scan, recognition and click animation. Original capture
pixels remain independent of presentation effects. Existing target identity,
Escape and action-scoped authorization continue to apply.
