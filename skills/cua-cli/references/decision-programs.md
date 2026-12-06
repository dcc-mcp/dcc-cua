# Decision-driven CUA programs

Use this interface by default when a workflow needs repeated read-decide-act
cycles, spans multiple exact targets or documents, or coordinates several
application routes. The user does not need to request planning code. A planner
can use ordinary Python to select the next finite batch from the application's
observed state. The Agent Host runs the planning code. The existing DCC-CUA
connection delivers the declared inputs to its bound window, keeps the Host
execution frame active, and emits status/interaction telemetry to
`dcc-buddy-daemon` when running (`< 2 ns` no-op when absent). A later decision
can use the effect of the previous batch.

## Default routing

Route directly through an owning DCC-MCP tool or an explicit application gesture
adapter when that route proves the intended effect. Use DCC-CUA decision
programs for the remaining UI behavior. The default applies to DCC windows,
browser DOM and form workflows, and independent background controls.

Before considering a launch, reuse any still-live target recorded in the local
task journal. Compare its instance/process launch identity, PID/HWND and document
against current discovery. Renew the lease or open a newly authorized task for
that same live window, then require a fresh readback. An existing exact window
remains eligible when the runtime session registry reports zero matching
sessions. Do not treat registry zero as proof that the window is gone and do
not launch a replacement unless the requested task explicitly authorizes that
separate decision.

Record whether the runtime attached to an external existing target or created a
runtime-owned instance. For a launch, disclose the selector actually used and
retain the returned instance identity and PID/HWND. A native journal and
checkpoint may carry this identity across task connections, but task IDs and
observation IDs cannot cross connections. Reconnect with a fresh authorization
and observation against the same live process and document.

Workers may plan in parallel when each has a separate PID/HWND or browser tab
binding, persistent connection, checkpoint, and application state. Serialize
every UI step that consumes the same live document, native keyboard, pointer,
focus, active tab, selection, modal chain, or application-global transaction.
This includes background controls that can mutate shared document state. Keep
browser form entry and submit on one worker when focus or field dependencies are
shared. Keep a native gesture and its commit on one worker. Explicit isolation
is a separate decision that must bind a distinct document and verify that no
shared focus or transaction remains. If concurrency readiness is ambiguous,
serialize that focus domain.

Persist each decision and its evidence before dispatch. After delivery, require
a fresh application readback for every action. Resume only the same checkpoint
after revalidating the exact binding and settled proofs. An unknown or in-flight
input blocks replay.

`run_program` accepts at most 64 generated batches, with at most 64 named actions
per batch. A request for a 65th batch raises `ProgramBatchBudgetExhausted`, a
`CheckpointBlocked` subclass. Catch only that exception and propagate every other
blocked proof. Confirm the last verified checkpoint, then start a new program
with a new program ID and a new checkpoint directory. Carry all prior program
IDs and verified completed batch IDs in the fresh readback facts seen by
`decide`, or merge them into `completed_batches` with a wrapper. The new program
must not replay actions whose effects are already verified.

A form submission or navigation that replaces the document ends the current
program. Verify the submission result, bind the new document ID, and start a new
program with a new checkpoint identity. Every `dispatch` and `readback` in a
program must retain its original binding, so the replaced document cannot
continue the old program.

Import `Action`, `Batch`, `AskPlanner`, `ProgramBatchBudgetExhausted` and
`run_program` from the installed skill's `scripts/checkpoint_plan.py`. Provide
these application-specific callbacks.

| Callback | Contract |
| --- | --- |
| `readback(binding, actions)` | Read the exact process, window and document. Return a `Readback` containing the observed binding, one `Proof` for every requested action ID, and current JSON facts in `state`. Applied and not-applied proofs require evidence. Report queued or otherwise outstanding input as in-flight or unknown. Report not-applied only after delivery has settled and application evidence confirms no effect. |
| `decide(state, completed_batches)` | Use the observed shape, selection, mode or field values to produce a `Batch` of up to 64 named actions. Return `AskPlanner(reason)` at a visual or creative choice. Return `None` when the application evidence meets the task's completion condition. |
| `dispatch(binding, batch_id, actions)` | Translate the declared payloads into already granted calls on the attested DCC-CUA session. Revalidate each action's stable target or selection identity immediately before delivery and refuse if it changed. Process, window and document checks alone are insufficient. Verify their application effects and return a `Readback`. Limit this adapter to the commands required by the task. |
| Optional `state_after(decision_state, applied_actions)` | Predict the decision facts after the application has already applied these actions. The applied subset can span lanes, and retry order is checked independently for each lane. Preserve the expected selection, document mode and other prerequisites unless the verified edits themselves change them. Use stable facts that the adapter can independently read back. |

For a duplication task, a planner can express both the numeric operation and the point where it needs another observation.

```python
from checkpoint_plan import Action, AskPlanner, Batch, run_program

def decide(state, completed):
    if state["copies_at_target"] == 4:
        return None
    if completed or state["selected_meshes"] != state["expected_selection"]:
        return AskPlanner("Inspect the four selected source panels")
    if state["mode"] != "OBJECT" or state["orientation"] != "GLOBAL":
        return AskPlanner("Inspect the viewport mode and transform orientation")
    action = Action("panels.lift", "viewport", {
        "action": "key_sequence", "input_kind": "raw_input",
        "intent": "ordinary_edit", "delivery_mode": "foreground",
        "expected_selection": list(state["selected_meshes"]),
        "keys": ["SHIFT+D", "Z", "3", ".", "2", "5", "ENTER"],
    })
    return Batch("lift-selected-panels", (action,))

result = run_program("duplicate-panels", binding, ("viewport",), checkpoint_directory,
                     decide=decide, dispatch=guarded_dispatch, readback=inspect_scene)
```

In this example, `guarded_dispatch` reads the current selection immediately before sending the keys and compares it with `expected_selection`; an unchanged selection is allowed, while a changed selection is refused. The adapter also verifies the source identities, expected copy identities and the world-space Z offset. Choose a new scoped directory for each task and document. The coordinator saves each batch and the facts that justified it before input. It compares those facts with a fresh readback before input and again immediately before each dispatch. On resume, it atomically journals the applied proofs as `verified` and the remaining actions as `in_flight` before dispatch, so an interrupted mixed batch is complete on disk. When settled effects no longer match the frozen state, it persists those proofs before blocking. It verifies the applied effects and compares the projected state before sending the remaining actions. Applied actions do not need to form a prefix of the whole batch; retry order is checked separately per lane. Without a projection the original decision facts must still match. After delivery it reads the effects of the whole batch, including previously applied actions. A contradictory readback for a verified action stops the run without replaying that action. An uncertain effect or an unexplained state change stops the run.

For concurrent agents, give each worker its own persistent connection and
checkpoint directory. Workers can plan concurrently. Serialize foreground
gestures on a shared input desktop. Separate input desktops can execute
independently after the real display, PID, window and document bindings are
verified. For browser work, bind the exact tab and document. For background
controls, preserve the Host's focus and scheduling guarantees. Keep a modal
operation, its selection and its commit on the same worker. For text entry, bind
the actual focused editor and verify committed Unicode text. A pending IME
composition calls for a decision boundary.

The repository Blender checkpoint workflow runs two generated batches against a real application fixture on Windows, macOS and Linux. The first coordinator exits after two delivered edits. The next coordinator checks Blender's objects and input receipts, completes the pending edit and generates a final batch from the updated scene. Consult the workflow report's `checkpoint.program`, `dispatched`, `app_events` and `final` fields.

## Two-timescale observation context (SASH)

For long visual DCC or browser workflows, bound the active model context with `SashObservationContext` from `scripts/sash_context.py` instead of accumulating every intermediate screenshot:

- **Episodic milestones (sliding window, default 15)**: store verified batch summaries, verified application facts, and one optional anchor frame per milestone.
- **Recent observations (sawtooth window, default 8)**: retain fine-grained observation-action steps for the active sub-task.
- **Sawtooth flush**: pass `sash_context` and `milestone_id` to `window_sequence(...)` (or call `commit_milestone(...)` after a verified batch). Promoting a verified milestone flushes prior recent observations from active context while keeping archived files on disk.
- **Fail-closed preservation**: if an action or verification fails, `mark_blocked(...)` preserves every recent observation so recovery and diagnosis never lose evidence. Always consume `post_snapshot` from `execute_action(..., capture_after=True)` rather than issuing a duplicate `snapshot`.
