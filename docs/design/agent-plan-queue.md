# Scheduling approved plans across Agents

An Agent Host can own a single [PlanQueue](../../scripts/cua_plan_queue.py) for all participating Agents. Enqueue a **recipe request** and any prerequisite futures. The dispatcher checks for eligible work on submission, completion, cancellation or the next queue deadline. A parked request has no worker, no model callback, no application authorization and no observation. Wait for the returned future or attach a short completion callback. Do not send repeated status prompts to a model.

## Which operations can overlap?

| Resource | Scheduling rule |
| --- | --- |
| Different exact windows with independent background actions | Run concurrently up to the worker limit. |
| Same PID and native window handle | Hold the window through all steps, verification and cleanup. |
| Related windows or the same scene in several applications | The Host supplies a common opaque `project` key. These jobs cannot overlap. Use a stable identifier for the actual shared document. |
| Foreground mouse, focus, keyboard and a contact group | Reserve the common desktop lane in addition to the exact window. |
| A parked prerequisite | Reserves no worker or input resource. A conflicting job ready earlier keeps its place. |

Within a queue, ready requests for conflicting resources run in submission order. Unrelated ready work can pass them. In one Windows session, [cooperating MCP writers, terminal clients and checked programs](cross-session-history.md) also use a named mutex per PID and HWND. The OS does not guarantee FIFO between processes. A terminated target, abandoned mutex or interrupted predecessor stops its waiting peers. An event wakes queued foreground owners to try the existing V1 desktop lock again. The event conveys no right to send input. Older processes or crashed owners may need a bounded recovery check.

The queue is opt-in. Manually launched programs, arbitrary scripts, other sessions and uncoordinated background callers can still interfere. Use one Host if Agents need shared project exclusion, ordering or dependencies. Keep write operations on one editable document under one project key even if multiple applications are open.

## Integration

Calls below use the [Host request fields](agent-planned-steps.md). The Host builds each request from its approved catalog, target binding, runtime digest, process birth time, reporting callback and revocation predicate. Each request describes a known route or an optional model choice. Give the Host one queue for its lifetime.

```python
from cua_plan_queue import PlanQueue

with PlanQueue(workers=4, capacity=64) as queue:
    select = queue.submit_plan(**approved_selection, project="demo-tree")
    inspect = queue.submit_plan(
        **approved_inspection, project="demo-tree", after=(select,), timeout=30
    )
    unrelated = queue.submit_plan(**approved_preview, project="other-scene")
    # The calling thread can do useful work here. Wait only for final outcomes.
    outcomes = [ticket.result() for ticket in (select, inspect, unrelated)]
```

For an async controller use `await asyncio.wrap_future(ticket)`. For event delivery, call `ticket.add_done_callback(post_completed_ticket)` with a small function that places the ticket in a Host-owned inbox. Never block the callback waiting on another ticket or run a model inside the dispatcher. A host may exit its inference turn while the coordinator remains alive. There is no external scheduler, durable pending input or automatic restart after a crash.

* A dependency succeeds only on a verified outcome. A stale binding, failure, cancelled ticket or timeout cannot authorize the next action. Do not reuse a previous task ID or native token.
* The queue deadline limits waiting time. Already submitted input remains under the native runtime's control. A local wait timeout does not prove that input failed. Never replay an uncertain action.
* Call `ticket.cancel()` before dispatch or `queue.interrupt()` to stop pending work. Forward user interruption to each in-flight native task via its own Host cancellation path. The callback must check its fresh activity predicate before dispatch.
* Unknown delivery and incomplete cleanup quarantine the affected resources for the life of the queue. Reconcile the application state and obtain fresh authority before a new operation. No failed work is resubmitted automatically.
* A caller implementing `submit` supplies its own trusted local function, verdict and fresh evidence. Models can only choose from IDs in `submit_plan`. Never evaluate text as a callable.

## Multi-contact gestures

[Contact, Frame and Gesture](../../scripts/cua_contact_plan.py) describe one bounded group of 1–10 contacts in normalized client coordinates. Every frame includes all active contacts. IDs cannot be reused. The last position update must agree with release. Invalid timing, missing releases and contacts that collapse to one pixel at the current size fail validation. Re-check target, geometry, visibility, permissions and the input backend immediately before use, and stop if the display changes.

`submit_gesture` reserves one foreground turn for the entire request. With no supported backend it returns `touch_unavailable` and sends no input. The existing Windows synthetic touch drag is a single-contact operation. This queue has no native multi-contact injection backend. A future trusted DCC-CUA backend would have to confirm every frame and release before another gesture could run. There is no fallback to multiple mouse clicks. See [Windows touch frame requirements](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-injecttouchinput).

## Measuring queue latency

Track scheduling, native lock waits, application round trips and model calls separately. A task resolved locally may still have a planning cost in its caller.
