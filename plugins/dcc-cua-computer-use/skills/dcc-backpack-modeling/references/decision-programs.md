# Decision-driven CUA programs

A planner can use ordinary Python to select the next finite batch from the application's observed state. The Agent Host runs the planning code. The existing DCC-CUA connection delivers the declared inputs to its bound window and keeps the agent indicator visible. A later decision can use the effect of the previous batch.

Import `Action`, `Batch`, `AskPlanner` and `run_program` from the installed skill's `scripts/checkpoint_plan.py`. Provide these application-specific callbacks.

| Callback | Contract |
| --- | --- |
| `readback(binding, actions)` | Read the exact process, window and document. Return a `Readback` containing the observed binding, one `Proof` for every requested action ID, and current JSON facts in `state`. Applied and not-applied proofs require evidence. An outstanding input or uncertain effect is reported as in-flight or unknown. |
| `decide(state, completed_batches)` | Use the observed shape, selection, mode or field values to produce a `Batch` of up to 64 named actions. Return `AskPlanner(reason)` at a visual or creative choice. Return `None` when the application evidence meets the task's completion condition. |
| `dispatch(binding, batch_id, actions)` | Translate the declared payloads into already granted calls on the attested DCC-CUA session. Verify their application effects and return a `Readback`. Limit this adapter to the commands required by the task. |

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
        "keys": ["SHIFT+D", "Z", "3", ".", "2", "5", "ENTER"],
    })
    return Batch("lift-selected-panels", (action,))

result = run_program("duplicate-panels", binding, ("viewport",), checkpoint_directory,
                     decide=decide, dispatch=guarded_dispatch, readback=inspect_scene)
```

In this example, the adapter verifies the source identities, expected copy identities and the world-space Z offset. Choose a new scoped directory for each task and document. A generated batch is saved before any of its input is delivered. On resume, the coordinator reconciles that batch with live application evidence before asking for the next decision. An uncertain effect stops the run. A confirmed prefix remains in the journal.

For concurrent agents, give each worker its own persistent connection and checkpoint directory. Workers can plan concurrently. Serialize foreground gestures on a shared input desktop. Separate input desktops can execute independently after the real display, PID, window and document bindings are verified. Keep a modal operation, its selection and its commit on the same worker. For text entry, bind the actual focused editor and verify committed Unicode text. A pending IME composition calls for a decision boundary.

The repository Blender checkpoint workflow runs two generated batches against a real application fixture on Windows, macOS and Linux. The first coordinator exits after two delivered edits. The next coordinator checks Blender's objects and input receipts, completes the pending edit and generates a final batch from the updated scene. Consult the workflow report's `checkpoint.program`, `dispatched`, `app_events` and `final` fields.
