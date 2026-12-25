# Low-latency window decisions

A fast command should not require a new connection, a model response and two
full screenshots for every field. Keep one authorized task per exact window.
The driver owns the stream, grant, history and input checks. A stateless
selector evaluates only the latest evidence and returns one next step.

## Read the smallest useful evidence

1. Stop on a target mismatch, revocation, interruption or an uncertain input.
   A partial voice transcript may suggest a read. It cannot authorize a click,
   fill a field or publish content.
2. For a saved browser destination, resolve the group and the exact URL in
   the paired window first. A different tab requires explicit pairing. A
   same-origin page, blank tab, pending navigation, or similar title cannot
   confirm the destination. The task lookup never creates a tab. After any
   separately authorized creation or navigation, check the live URL again.
3. Check authoritative application state or already verified post-action
   evidence. A field readback proves the field value only. For persistence,
   check the server's saved state on that item. Do not repeat a write when
   the acknowledgement is missing.
4. For a known control, check several names in one fresh observation. For a
   paired browser use a scoped DOM query where available. On Windows, prefer
   a document or chrome scope when the evidence fits. Do not re-scan the UI
   separately for the page, a button and the state of the same form.
5. Use live change notifications when pixels matter. Take one new verified
   snapshot for a visual decision. If the target is ambiguous, stop and
   request review. Never fall through a denial to a less restricted backend.

`scripts/cua_reactive.py` implements the local priority selector and bounded
read-only adapters for controls, paired tabs, and live visual waits.
Only a fresh, bound observation can supply element references. This module
neither retains tokens between ticks nor calls a model.

## Named controls

This is an optional projection on `dcc_cua_task_call`. Check the advertised
tool schema first. The response includes every exact match, the original
indices and tokens, the document header and a count of the unfiltered nodes
observed within the requested bounds. A missing match may also mean the
provider or node budget did not expose it.

The reactive reader stops if the process or window differs from the task.
It requests review when the unfiltered count reaches the requested node limit,
even if each requested name appears once. A second match could lie outside the
returned tree. Windows UIA also marks a snapshot as `truncated` if it reaches
the depth or node limit or cannot enumerate a subtree. This is conservative
even for a leaf at the limit. A failed popup lookup or more than 16 eligible
related popups also makes the snapshot incomplete. Deliberately excluded
windows stay out of scope. No extra UIA calls probe beyond the budget.
The Windows reader and checked plan require an explicit `truncated: false`
before trusting projected names. An older Windows Host without this evidence
cannot confirm the check. A complete read verifies only the requested
control predicates.

```json
{
  "task_id": "<current-task>",
  "method": "accessibility_snapshot",
  "params": {"scope": "all", "max_nodes": 700, "max_depth": 13},
  "control_names": ["Generator", "Node"],
  "compact_text": true
}
```

Use one to 32 nonblank, case-sensitive names of up to 256 Unicode characters.
The projection is incompatible with a delta. It acts on the MCP result after
the Host has retained the complete authorization tree. The Host neither skips
fresh collection nor discards policy fields. The short MCP text option is for
clients that read `structuredContent`. Never fall back to a broader action
when an older runtime lacks this option. A legacy read may filter locally.

## Wait for a visual change

Start an expressly granted live observation and take a normal exact-window
snapshot. Use the resulting live stream ID and frame sequence from that same
task. A client should use its own wall-clock deadline and stop promptly on
interruption. A bound on one wait is 500 ms.

```json
{
  "task_id": "<current-task>",
  "method": "live_observation_state",
  "params": {
    "wait_for_change": {"stream_id": 1, "after_sequence": 17, "timeout_ms": 250}
  }
}
```

| Outcome | Local response |
| --- | --- |
| `changed` | A newer frame has different dimensions or BGRA bytes. Fetch fresh evidence if the task needs it. |
| `resync` | The baseline was no longer available. Fetch one fresh observation. |
| `timeout` | No difference was observed. No completion claim. Check the deadline and a separate application signal. |
| Missing outcome, different stream, paused or interrupted | Stop. Do not issue input or trust an earlier token. |

The wait listens to the latest-frame channel. It holds one shared reference
for the baseline and does no extra work on the capture thread. Only an
active wait compares bytes. It does not force a refresh, encode PNG, create
a screenshot, or report a new observation ID. Intermediate frames can be
coalesced. A brief transition can therefore be missed. Use a persistent
application receipt or a semantic state check for critical changes. A moving
viewport can wake every frame. Avoid image polling when a control readback
will answer the question. The existing state call without parameters still
returns its full diagnostics.

### Pace a real-time media consumer

Hosts advertising `live_observation_frame_wake_v1` also accept
`"wake_on": "frame"` in `wait_for_change`. The default remains `change`.
Frame wake mode waits for a strictly newer source sequence, even when pixels
are identical. It skips the byte comparison and coalesces intermediate
frames. Region predicates are not accepted in this mode. For example:

```json
{"wait_for_change":{"stream_id":1,"after_sequence":17,"timeout_ms":250,"wake_on":"frame"}}
```

An outcome of `frame` contains `latest_sequence` and `frame_hint` with
`captured_at_ms`, `age_ms`, and `skipped_source_sequences`. These describe
the latest source publication at the time of the hint, not delivery time or
an encoded image. Use the measured age before spending work on a snapshot;
the snapshot still runs through its existing authorization and exact frame
publication checks and may be newer. A timeout has no `frame_hint`. A pause,
stop or stream replacement invalidates the old cursor; acquire a fresh
authorized observation rather than treating the hint as an input token.

### Keep software encoder input current

For an authorized, silent, exact-window video recording, set
`DCC_CUA_RECORDING_FRAME_POLICY=latest` in the recording Host environment
before starting it. Leave the variable unset or set it to `buffered` for
the default queue that absorbs short stalls. The Host rejects unknown
policies. The latest policy requires a recording lease and native window
evidence and rejects audio recording.

While OpenH264 is busy, the producer remembers only the pending sequence.
When the encoder finishes, the producer reads the current frame from the
existing live watch, even if the source has since gone idle. A pause
discards the pending sequence. Resume still requires a fresh frame and an
acknowledged segment boundary. An orderly stop drains the last eligible
frame through the existing encoder authorization check. A terminal source
error ends delivery. This policy can omit brief intermediate changes.

The active recording reports `frame_policy` and `pending_frames_replaced`.
The final manifest puts these under `capture_provenance.frame_delivery`.
The replacement count covers distinct pending frames seen and superseded
by this producer. `missing_source_sequences` already includes gaps caused
by replacements within a segment. Do not add the counts. A replacement
can occur with zero `queue_full_offers`.

Run `vx cargo test --locked -p dcc-cua-showcase --lib latest_frame:: -- --nocapture --test-threads=1`
to compare both policies over 100 synthetic bursts of eight frames each
and exercise the local encoder with a stalled consumer. The comparison
measures lag in source sequences. This option changes only recording
input. It creates no capture loop, actionable observation, external video
endpoint or GPU texture subscription.

## Use the live frame locally

Use `wait_for_change.region` to ignore irrelevant activity elsewhere in the
window. Rectangle coordinates are native source pixels. Set `source_width`
and `source_height` to the dimensions of the full validated frame. Width
and height must be positive and every pixel must lie inside that source.
A changed source size requires resynchronization. For example, a caller
watching a status panel in a 1440 × 900 frame can send the following request.

```json
{
  "method": "live_observation_state",
  "params": {
    "wait_for_change": {
      "stream_id": 1, "after_sequence": 17, "timeout_ms": 250,
      "region": {"source_width": 1440, "source_height": 900, "x": 16, "y": 60, "width": 260, "height": 52}
    }
  }
}
```

A client must check `region_checked` and handle a resync explicitly.
`observe_controls_on_change` can route a verified wake-up to a separate
authorized semantic read on the same PID, process birth, HWND and runtime
digest. Neither task inherits the grant, tokens or observations of the other.
When a window is already expected to change immediately after input, request
a verified post-action frame directly. Reserve long waits for asynchronous
changes. Never reissue a mutation because a frame was late or unchanged.

### Read uniform patches

Where exact colors suffice, check that the task schema advertises
`pixel_probes`. First locate the target in a full live frame. Then request
up to 64 patch centers and a radius of 0–3 image pixels. The CLI validates
the host attachment, dimensions, live provenance and opaque RGB values
before returning samples. Only the original authorized image is processed.

```json
{
  "method": "snapshot",
  "params": {"activate_before": false},
  "response_projection": "structured_only",
  "pixel_probes": {"width": 1440, "height": 900, "radius": 2, "points": [[24, 72], [40, 72]]}
}
```

The same output options work on `execute_action` with `capture_after: true`.
The caller must validate the normal task context and post-action status,
then match the observation ID, stream, sequence, dimensions and native
identity. Each sample is one RGB triple or null for mixed or transparent
pixels. A missing result, unavailable projection or null patch requires
fresh evidence. Do not infer an action outcome or authorize input from
only a patch. This reduces MCP transfer. Internal capture and PNG encoding
still occur.

## Windows cold starts

The UIA worker prefers a complete system PowerShell 7 desktop installation
and falls back to Windows PowerShell when 7 is absent. The runtime setting
`DCC_CUA_UIA_SHELL=auto|windows|pwsh` accepts fixed choices only. Use
`windows` for a compatibility check. A forced but unavailable host fails
before dispatch. The worker never retries input through another shell.

On Windows build machines with a stable .NET SDK and framework references,
Cargo compiles the UIA helper once and embeds it in the executable. No helper
DLL is searched for on the runtime machine. `DCC_CUA_PRECOMPILE_UIA` accepts
`auto` (default), `required` (require this build path), or `off` (compile the
same source in the worker). Cross builds without the local SDK keep the source
path. Compare first control read, controller startup and steady-state dispatch
separately.

## Plan and execution boundaries

[Agent planning and verified steps](agent-planned-steps.md) explains how
to select a model in the calling application, use a single checked script,
and measure actual application receipts with no inference in the input loop.
Each standalone Windows snapshot keeps the normal validation and publication
captures. A session may park one bare Direct3D 11 device for the same PID
and window. Each capture creates a fresh item and subscription and closes
it before returning the device. No window frame or selection evidence is
reused. Duplicate scanlines can use the lossless PNG Up filter, without
changing a single decoded sample.

## Check performance

Use `dcc_cua_metrics` on the same connection. Count
`observations.accessibility_reads_total`, `browser_semantic_reads_total`,
`browser_pixel_requests_total`, and `standalone_snapshots_total` separately.
Measure emitted native images using `transport.output_native_images_total`.
DCC Buddy shows Search when reading controls and Capture for pixel requests.
A Capture can fail or return only a structured response. The number of visual
effects is not an image count. The internal producer rate is not a token rate.

Compare cold start, steady state, first verified action, task duration and
error rates separately. Keep protocol bytes and tokenizer estimates distinct
from actual model usage reported by the agent host.

## References

- [Skydive](https://openai.com/index/meet-skydive/) describes overlapping
  live observation and actions. It does not specify a video transport.
- [Freefall local commands](https://github.com/walidboulanouar/freefall/blob/98e1c3279f3461b33b78219e845ab64a439cf6e6/src/freefall/instant.py)
  and [change gating](https://github.com/walidboulanouar/freefall/blob/98e1c3279f3461b33b78219e845ab64a439cf6e6/src/freefall/live/agent.py)
  illustrate local matching and activity-aware frame selection.

### One z-order observation per native check

For Windows physical input the full visibility result and the pointer's
redacted regions come from the same traversal of top-level windows. No
regions survive the check. The native path still reads the current target
bounds, hit window, process and full final native state and stops on an
incomplete traversal. A new mutation requires a new check. The post-action
diagnostic inventory gathers visible rows directly into typed snapshots.
Discovery, authorization and dialog lookup still use the complete inventory.

In the same session the desktop input guard wakes on a separate release
event. Every waiter still has to obtain the existing ownership handle.
Legacy peers and abnormal terminations use bounded backoff. See
[Agent scheduling](agent-plan-queue.md) for cooperative resource ownership.
