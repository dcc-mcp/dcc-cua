# Plan once, execute with fresh receipts

Use a local recipe when the controller knows the next step. The caller can ask an Agent Host for a decision when the intent is uncertain. The Host may use a different model for each invocation. A model response selects a permitted recipe. It has no window authority, provider credentials or access to the native executor.

The examples are opt-in. No provider SDK or model key is required by DCC-CUA. The CLI does not contact an inference service. The model IDs in [policy.json](../../examples/agent-plan/policy.json) are examples for a Host that advertises those models.

## Routing contract

| Decision | Who acts next |
| --- | --- |
| The goal maps to a known approved recipe | Use `known="inspect_modes"` locally. No model invocation. |
| Several permitted recipes fit the current intent | The configured Host calls its allowed model once. A per-call `model=` takes precedence over the default. |
| The model needs another observation | Return `observe`. The caller chooses whether to request fresh evidence. |
| The model is uncertain | Return `review` by default. A second model needs both `on_uncertain` and a budget of two calls. |
| Wrong target, interruption, ambiguous control, invalid response, denied or unknown input | Stop. Do not escalate or replay a mutation. |

The Host limits the catalog to actions already authorized for this goal. Do not include real publish, payment, deletion or other sensitive actions in a navigation recipe. Existing Host confirmations still apply. Keep model credentials in the provider client. Only pass a short approved brief and public descriptions to a delegate. Local window selectors, document URLs, file paths and screenshots are excluded from the request. The Host owns which information may leave the process.

## Programmatic use

With `scripts` on the module search path, the Host can use this pattern. It supplies `clients`, a registry of trusted, already authenticated model clients. A client must return the actual provider and model resolved by the Host, a correlation ID and a single JSON answer. The Host must enforce provider timeouts before returning. Do not fall back to another provider on transport errors.

```python
from cua_agent_plan import Policy, Reply
from cua_plan_host import Runtime, plan_and_run

def delegate(q):
    result = clients[q["provider"]].choose(
        model=q["model"],
        effort=q["effort"],
        instruction=q["instruction"],
        brief=q["brief"],
        choices=q["choices"],
    )
    return Reply(result.provider, result.model, q["request_id"], result.text,
                 result.input_tokens, result.cached_input_tokens, result.output_tokens)

result = plan_and_run(
    Policy.load(settings), allowed_recipes, approved_brief,
    runtime=Runtime(binary_path, expected_sha256, expected_version),
    binding=trusted_binding, expected_birth=target_process_start,
    report_binding=report_target_to_user, is_active=task_still_active,
    invoke=delegate, model="gpt-6.1-terra",
)
```

The callbacks and the approved goal come from the embedding application. A Host with no configured provider can use the same entry point with `known="inspect_modes"` and omit `invoke` and `model`. The Python helper requires Python 3.11+ and psutil for process identity checks. The host calls the installed DCC-MCP CLI and checks the chosen runtime digest before forwarding. Keep the CLI location and executable trusted. A successful model decision is distinct from an observed application outcome.

## Split request and binding

To integrate an Agent Host that already manages subagents, run the following from the repository root. These commands do not perform input.

```powershell
$policy = "examples/agent-plan/policy.json"
$catalog = "examples/agent-plan/catalog.json"
python scripts/cua_agent_plan.py request --policy $policy --catalog $catalog --brief "Complete four local receipts" --model gpt-6.1-terra
```

Let the host route that exact request. The example response text is `{"select":"review"}`. The Host stores it under `response` in a reply envelope containing the actual `provider`, `model` and original `request_id`. The identifier binds the brief and catalog by digest. It is not a signature or grant. If the catalog changes, discard the reply. Do not accept a complete provider envelope created by the model.

```powershell
python scripts/cua_agent_plan.py bind --policy $policy --catalog $catalog --brief "Complete four local receipts" --model gpt-6.1-terra --reply reply.json --binding current-binding.json > checked-plan.json
dccmcp cua -- task-script --check --json-file checked-plan.json
```

Use UTF-8 without a BOM for the script file or send its UTF-8 bytes to `--json-file -`. After the Host reports the provider, current runtime, PID and HWND, and the exact target and authorization are verified, one `dccmcp cua -- task-script --json-file checked-plan.json` executes the approved route. For noninteractive launch prefer the Python helper with its pre-dispatch process and digest checks. Never persist or reuse live element tokens.

## Version 2

The binding supplies `target`, `anchor`, `max_nodes` and `max_depth`. The interpreter validates the entire plan before opening an interactive session. Version 1 macros remain separate. Version 2 currently covers Windows UI Automation background navigation only. It accepts no code, paths to scripts, expressions, model fields, screen coordinates or precomputed tokens.

```json
{
  "version": 2,
  "target": {
    "runtime": "1.30.1",
    "process_id": 123,
    "window_handle": 456,
    "application_label": "Review workflow"
  },
  "anchor": {"name": "Target 4", "role": "Text"},
  "max_nodes": 512,
  "max_depth": 12,
  "steps": [{
    "control": {"name": "Advance", "role": "Button"},
    "before": [{"name":"Receipt 0","role":"Text"}],
    "after": [{"name":"Receipt 1","role":"Text"}],
    "wait_ms": 750
  }]
}
```

The example IDs are placeholders. Supply a fresh binding for each invocation. Use a unique document anchor. When the provider exposes a document URL, the caller must pin it in `target.document_url`. When the snapshot also provides `root.document_url_sha256`, copy that value to `target.document_url_sha256` alongside the displayed URL. Both must match on every read. The digest covers query and fragment changes without putting those values in the plan. Older plans pinned to the complete URL can still verify it. A missing initial URL permits one read-only warm-up. A different URL immediately fails. Conditions match exact names and roles with optional exact `automation_id`, `class_name` and `checked` values. Ambiguous matches never authorize a click. For example, [the SpeedTree recipe](../../examples/agent-plan/speedtree.json) distinguishes the toolbar controls from the properties dock. Verify these identifiers on the actual installed build.

The plan has 1–64 clicks. Each has 1–6 preconditions and 1–6 postconditions. An already-present postcondition stops the plan before input. `wait_ms` defaults to zero and caps additional observation scheduling at ten seconds. A first read is always mandatory. Up to 12 additional reads are possible for a late receipt. Slow reads reduce the remaining budget. A new read does not replay the action. The prior step's verified read supplies the next step's action reference within the same task. Never run a whole plan again to recover a delayed or missing response.

Read `steps_confirmed`, `actions_requested`, `unconfirmed_action`, `failed_step`, `reason` and `cleanup_complete` in the receipt. A failed run exits nonzero and returns one JSON outcome. `--check` checks the file and declared runtime only. Actual matching, grants, workspace readiness and final effects can be checked only during execution. Track model latency and usage in the Agent Host separately from script and application timings.

## Verified preferences across sessions

Use a single storage backend per scope. By default the Host reads and writes no plan memory. Enable only low-risk choices the current user has approved for reuse.

```python
from cua_plan_memory import Memory

scope = dict(
    profile="operator-1", workspace="tree-lab", intent="review-modes",
    application_version="modeler-10.2", locale="en-US",
    allowed=("inspect_modes",), ttl_seconds=86400,
)
preference = Memory(**scope)
# Supply memory=preference to plan_and_run or PlanQueue.submit_plan.
```

For a Host already running DCC-MCP Core, supply the authorized coordinator instead. Its provider retains ownership, expiry, persistence policy and availability. Only use a provider the user has enabled for this data.

```python
from cua_core_memory import CoreMemory

preference = CoreMemory(**scope, coordinator=scoped_coordinator, owner=authenticated_user_id)
```

The Core adapter stores a versioned selection digest in a dedicated owner scope. The CLI alternative uses DCC-CUA's L3 semantic memory format in a separate `verified-plans.json`. The CLI also verifies a proof of the recipe, application, document and checks before accepting a hit. Restrict the private folder to the active owner, using mode 0700 on Unix. Digests are equality hints and may permit guessing low-entropy labels. They are not secrets, signatures or approvals.

The preferences cover the profile, OS, architecture, workspace, intent, locale, application version, trusted catalog, allowed IDs, model policy, brief, runtime digest, anchor and observation limits. They omit PID, HWND, screenshots, input history and coordinates. Explicit `known` or `model` takes precedence. A hit skips selection only. The native executor re-reads current UIA nodes, enforces unique labels, roles, the document and current workspace, and uses new element tokens. A moved window can therefore work. A missing, ambiguous, offscreen or hidden target stops the plan. Display changes that invalidate a live grant require a new binding.

Store a choice only after complete confirmation and cleanup. Entries expire after a fixed lifetime of up to 30 days. Reuse does not renew the lifetime. A conflicting workspace or stale control invalidates that preference. A storage failure after confirmed input is reported separately and never replays input. An unavailable lookup fails before planning. Use `preference.forget(runtime)` for a scoped explicit delete. To inspect CLI-only preferences, run the commands below. A custom private store needs the same absolute `--memory-file` for all calls.

```powershell
dccmcp cua -- memory plan-list
dccmcp cua -- memory plan-query --procedure-id $scopeDigest
dccmcp cua -- memory plan-forget --procedure-id $scopeDigest
```

`cuemesh_reference` accepts only the four fields `clientId`, `contextId`, `recordId`, and `kind`. This inert reference does not connect to a service, recall another user's history, or execute code. Resolve it only through an approved CueMesh client under the existing account. Older aliases can help a user find a recipe for review. Never import historical inputs or grants.

For multiple Agents see [event-driven scheduling](agent-plan-queue.md).

## Managed installation

Use `Runtime.installed()` for the co-installed CLI and DCC-MCP forwarder when the Host wants to test the default local route. It verifies the managed receipt and digest, rejects a preselected override, and checks the launcher again before execution. Explicitly constructed runtime objects continue to support side-by-side comparisons.

For a multi-step task, see [batch planning](agent-batch-handoff.md).
