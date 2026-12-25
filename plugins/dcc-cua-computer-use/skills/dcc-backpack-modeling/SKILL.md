---
name: dcc-backpack-modeling
description: Rebuild the three-backpack showcase as editable Blender, Maya or 3ds Max geometry. Use for native UI modeling plans, verified workflow profile indexes, scripted reproduction, hard-surface technique comparisons and topology or UV audits.
license: MIT
metadata:
  dcc-mcp:
    dcc: multi
    layer: workflow
    version: "1.3.0"
---

# Rebuild the three backpacks

For hand-built modeling, use the [native UI batching and profile workflow](references/native-ui.md).
When later edits depend on the current scene, use the [decision-driven program interface](references/decision-programs.md).
For a scripted or batch reproduction, select the user's DCC and use the [native commands and verification steps](references/rebuild.md).
For editable repetition and continuous seams, use the
[hard-surface comparison](references/hard-surface.md). Test each rule on
the same asset before carrying it into a production recipe.
For topology and UV release checks, use the
[Maya topology and UV audit](references/topology-uv.md) with its bundled
triangulated mesh verifier.
Resolve the scripts relative to this installed skill. Use a fresh output path and
an empty modeling document. A new batch process lets the artist keep their
current document open. For CLI/runtime and shared Skill installation, follow the
canonical [dcc-cua install guide](https://github.com/dcc-mcp/dcc-cua#install-and-enable-the-official-cli)
and [dcc-mcp-agent-plugins install guide](https://github.com/dcc-mcp/dcc-mcp-agent-plugins#install).

The Blender showcase assembles groups of procedural parts. The Maya and 3ds
Max recipes build the three shells and their details through native modeling
stages. Keep the deterministic steps inside the DCC. Read back the expected
objects and reopen the saved scene before reporting completion.

For application UI use scoped project dcc-cua through the DCC-MCP
`ui-control` route. Report `provider=dcc-cua runtime=<version> pid=<PID> hwnd=<HWND>`
for the authorized target before the first observation or input. If the route
or any binding is missing, stop UI work and report the gap. Never switch to a
generic browser or desktop controller. Record real demonstrations with
StageCut on the same target. Keep raw footage, timestamps and matching
readback separate from illustrative overlays or replay. Record the shortcut delivery, application
acceptance, first visible change and final scene verification separately.
When acceptance is unknown, inspect the same document before sending another
command. A batch run measures native scene execution. Use the raw capture frames to measure visible updates.

For native UI modeling, keep one task connection open through the plan.
Agents use `dcc-cua mcp-server`; terminal scripts use `dcc-cua task-jsonl`.
Both run `start_task`, then `dcc_cua_task_call` for `snapshot` and
`execute_action`, and finish with `stop_task` on their original connection.
Batch known gestures and verify the application effect at stage boundaries.
On runtimes advertising
`response_projection`, use `structured_only` alongside `method` for steps
verified from application state. Return `full` when judging silhouettes,
bevels, or shading. A capture on either route must match the bound window.

For each backpack and the assembled scene follow the full orbit review
in `dcc-model-quality`. Render a complete 360° movie first, decode and
compare each 30° view against the reference and previous version, then fix,
export, reopen, re-render and repeat. Keep both passes and the source hashes.
