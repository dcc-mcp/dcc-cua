# Optional companion feedback

CUA owns target authorization, native input fences and the default cursor.
Agent Buddy is an optional presentation service. A connected pipe alone is
insufficient to delegate presentation: session registration and the daemon PID
must be confirmed first.

When the service is absent or disconnects, active sessions restore the normal
CUA cursor and report `managed_by: dcc-cua`. A later confirmed connection can
take over the same session. Once an exact-window or browser task has its target
and authorization, the Host reuses a connected companion. When disconnected,
it looks for an installed `agent-buddy` or legacy `dcc-buddy` CLI beside the
Host executable, in the managed runtime bin directory, and on absolute PATH
entries, then runs its bounded `ensure` operation. It checks the shared endpoint
before resolving an executable, so an already running daemon can be reused
from a portable CUA installation. Buddy owns daemon election and keepalive across tasks. Either
`AGENT_BUDDY_DISABLE=1` or `DCC_BUDDY_DISABLE=1` selects native CUA feedback.
Missing or unavailable installations also use native feedback. Later snapshots
and actions only probe for reconnection. Task startup never installs software.

For interactive environments, provision the official Agent Buddy CLI and
daemon together, then run `agent-buddy ensure --json` at environment startup.
Use `running` and a valid daemon ping as readiness, and reuse the same endpoint
within the OS user session. The legacy `dcc-buddy ensure --json` remains
compatible with the v2 protocol. Parallel interactive sessions can select
distinct `AGENT_BUDDY_ENDPOINT` values.

The Host already links `agent-buddy-client` and `agent-buddy-protocol` 0.3 for
IPC, so normal event delivery requires no per-command Buddy process. The client
SDK's optional guardian startup still launches the installed daemon. Keep
rendering and supervision in that shared process so its lifetime is independent
of individual CUA tasks. Pre-warming the daemon moves its cold-start cost
outside the first task.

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
