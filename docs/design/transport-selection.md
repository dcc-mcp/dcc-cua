# DCC-CUA transport and live observation contract

## Public entry points

Agents should use one public entry point for a stateful desktop task.

| Entry point | Role | Lifetime | Intended consumer |
| --- | --- | --- | --- |
| \`dcc-cua mcp-server\` | Standard MCP stdio bridge | One connection from \`start_task\` to \`stop_task\` | Agents, DCC Buddy and DCC SkyDriver |
| \`dcc-cua task-jsonl\` | Terminal task service with the same task contract | One process from \`start_task\` to \`stop_task\` | Benchmarks, terminal workers and diagnostics |
| \`dcc-cua snapshot\`, \`act\`, \`list\`, \`doctor\` | One-shot diagnostics | One command | Operators and CI probes |

\`task-jsonl\` is not a second automation model. It uses the same bounded task authorization and task methods as \`mcp-server\`, with terminal framing \`{id,name,arguments}\`. It remains available for deterministic scripts and benchmark runners. Agent configuration and Skills should advertise \`mcp-server\`.

One-shot \`act\` must establish and consume its observation in the same command. Opaque observation IDs are scoped to a connection. A later one-shot process cannot renew an observation from an earlier process.

## Live observation by platform

| Platform | Source | Exact-window status |
| --- | --- | --- |
| Windows | Windows Graphics Capture with native publication evidence | Supported |
| macOS | Exact CGWindowID capture through the native window backend | Supported |
| Linux X11 | Dedicated X11 producer using \`GetImage\`, retained PID/XID, focus, bounds, occlusion and generation checks | Supported |
| Linux Wayland | No exact-window producer in this contract | Unavailable |

The Linux X11 producer runs independently from observation requests. It publishes monotonically increasing frame sequences. A published frame carries the exact target identity, focus, native bounds, capture generation and backend. Actions reject stale or unbound frames. Stopping the stream waits for the producer to acknowledge shutdown.

\`DCC-CUA\` supplies observation, authorization, input delivery and evidence. The model planner belongs to the caller. A live stream does not grant input authority and does not bypass the task grant.

## Benchmark policy

Every benchmark records the entry point, runtime version, target PID/HWND, container or VM identity, reference digest, model digest, frame sequence, input receipt, post-action evidence and cleanup receipt. A command acknowledgement without an application state change is a failed step.

The public pure-CUA route sends only the allowed native input action and provides screenshots or live frames to the model. Blender MCP, Python console, shell commands, add-ons and prebuilt scene scripts belong to separate benchmarks.
