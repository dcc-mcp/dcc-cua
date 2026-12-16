# One plan for a long, predictable task

Choose the largest **reviewed deterministic stretch** of the current task.
Keep the planner outside the input lane. For long tasks, add local checks and reserve model calls for decisions.

## Which execution path to use

1. Use a trusted application API or existing local recipe when it uniquely
   satisfies the authorized goal. For a real DCC use the scope-bound DCC-MCP
   tool for scene operations. Reserve UI automation for the required UI work.
2. If a checked choice is already in the configured plan memory, resolve it
   against today's catalog. Rebind and check the live target. No inference is
   needed on a hit.
3. For an ambiguous path, send public names and the current decision to the
   explicitly configured planner once. An ordered choice must match an entire
   preapproved path. Several independent proposals can be validated and joined
   before a single grant. Do not ask a worker for each click.
4. Stop at missing information, an unpredictable branch, a changed workspace,
   a new approval, an external commitment, or the 64-step native limit. Return
   a compact checkpoint and replan only the unexecuted work. A timeout or
   unconfirmed send is a hard stop. Never assume rollback or replay an action.

Version 2 currently executes semantic Windows controls. It does not grant
permission to publish, issue shell commands, drive an unrelated foreground
window, or send touch input. A complex job can contain several checked batches,
read-only queries, and application-specific scripts separated by human reviews.

## Local manifest

The Host owns the scope alias, parts and candidate paths in
[batch.json](../../examples/agent-plan/batch.json). A scope represents one
workspace, document, target role, authorization class and policy revision.
Change it whenever any of those boundaries changes. Mark only low-risk parts
as batchable after review. Paths are explicit, ordered and capped at 32.
A branch is not a cross product of the choices at each milestone.

```powershell
python scripts/cua_batch_plan.py examples/agent-plan/batch.json
python scripts/cua_batch_plan.py examples/agent-plan/batch.json --proposal examples/agent-plan/proposal.json --binding <current-binding.json>
```

The first command returns only public descriptions and ID vectors. The second
writes one local plan to stdout, without observing or acting. Supply a private
current binding in the form used by [the Host](agent-planned-steps.md). Use
the native `--check` option for offline validation. Do not send the bound
result to a planner. Never execute Python or shell fragments supplied in a
provider reply. Keep selector text and private documents out of logs.

## Embed in a Host

```python
from cua_agent_plan import load_file
from cua_batch_plan import from_manifest, run_batch
from cua_plan_host import Runtime

batch = from_manifest(load_file(reviewed_manifest))
result = run_batch(
    policy, batch, public_goal,
    runtime=Runtime.installed(),
    binding=current_binding, expected_birth=current_process_birth,
    report_binding=announce, is_active=still_authorized,
    memory=scoped_memory, invoke=approved_provider,
)
```

The batch wrapper checks eligible memory first, then resolves a sole approved
path locally. Approve the batch specifically for this request before calling it.
Multiple paths require a current preference, explicit choice or callback.
An explicit model override takes precedence. Read `selection_source` together
with `decision`, `calls`, `memory_hit` and the checked receipt. A selected plan
may still fail. Use the lower-level `plan_and_run` without local resolution
for cache-only runs.

The provider returns a `cua_agent_plan.Reply` containing its measured usage and
request identity. The model supplies only a JSON choice, a request to observe
or a request for review. If the Host already knows the exact safe path, pass
`known=batch.resolve(approved_choice)` instead of invoking a model. For a
cache-only lane use that lower-level function and leave the callback unset. An unresolvable choice must not
fall through to a guessed default. Use `submit_plan` on the
[Host queue](agent-plan-queue.md) for shared resources and dependencies.

All step checks and path joins are validated before launch. A step's output
predicates must exactly supply the next input predicates, independent of their
order. Each transition needs a distinct observable state. The native executor
checks the actual anchor, target, control, before state, after state, and
cleanup. It can reuse a just-observed postcondition as the next precondition.
A previous task's handle, authorization or screenshot is never an input.

## Online workers

Use `scripts/cua_planner_pool.py` with a trusted Host SDK adapter.

- Reserve a `Scope` partitioned by owner, workspace, workflow, policy revision,
  provider, exact model and effort. The instructions are also hashed. The
  adapter must supply public state only. This library does not redact arbitrary
  dictionaries for the Host.
- If `request.worker` is empty, spawn an isolated new worker without sharing the
  parent transcript. Otherwise send only `request.message` to that active
  worker. Never reopen archived or closed workers to simulate affinity.
- Bind once with the new worker ID or with its acknowledged submission ID.
  Confirm the completed turn, measured model, effort, last-call usage and
  cumulative counters via the SDK. A reused worker's cumulative increment
  must equal the last call. A matching stream of text alone is insufficient.
- For timeouts or failure call `cancel`. Close every ID returned by `drain`
  through the SDK, including on shutdown. Keep a Host-side cleanup guard for
  newly created workers that could not be bound. Do not hold the write lease
  during inference. Idle expiration is checked at pool operations.
- An SDK without these guarantees can use local scripts and verified cache
  entries. Keep its workers isolated. Do not invent missing usage or reuse
  a worker across owners. The pool is per Host process. DCC-CUA's native
  per-window queue still arbitrates between processes.

## Measurement

Measure each worker's dispatch-to-response time, model duration, independent
preflight, script/receipt time and audit. Report concurrency separately.
Never add overlapping worker latencies to claim wall-clock savings.

Model input includes cached input. Total tokens equal input plus output.
Reasoning is contained in output. Report uncached input, plan-memory hits
and online-worker reuse separately. A local hit may eliminate a planner
request but does not establish any billing rate for the coordinator.
