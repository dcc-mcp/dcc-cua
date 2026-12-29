# Optional companion feedback

CUA owns target authorization, native input fences and the default cursor.
DCC Buddy is an optional presentation service. A connected pipe alone is
insufficient to delegate presentation: session registration and the daemon PID
must be confirmed first.

The standalone `dcc-cua-host` crate builds without either companion library.
Build it with `--features companion` to expose the companion session API.
The shipping CLI selects this feature for existing consumers. Runtime selection
is still explicit. A native-only Host cannot satisfy a required companion cursor.

Standalone sessions use the native marker without probing companion pipes,
searching for an executable or launching a daemon. Choose a mode before
starting the Host.

| Operator configuration | Behavior |
| --- | --- |
| No selection, or `DCC_CUA_WINDOW_CURSOR=native` | Use native feedback. |
| An explicit endpoint alone | Attach to that endpoint only. An absent service stays absent. |
| `DCC_CUA_WINDOW_CURSOR=buddy` | Allow managed startup for authorized tasks. |
| Either disable flag set | Disable companion feedback, regardless of the selection. |

Managed startup searches beside the Host executable and in the managed
runtime bin directories. It does not use PATH or install software. The
dedicated companion cursor still requires a live, verified registration.
Keep the existing suppression, identity, endpoint and protocol checks.

For interactive environments, provision the official DCC Buddy CLI and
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
