# Scheduling exact windows and reviewing decision history

## What happens across processes

Each cooperating Windows `mcp-server` or `task-jsonl` connection joins the same per-window admission gate when `start_task` declares a write-capable scope. The key uses the Windows logon session, exact PID and HWND. The queue is inside the runtime, so independent Codex processes do not have to share Python objects or a scheduler service. Owned workflows join after resolving a target. A browser launched without an existing window identity does not join an existing-window queue at launch.

* A conflicting request waits for up to 30 seconds before registering a grant. The kernel wakes it on release, owner cancellation, target exit, or a prior failure. No screenshot, accessibility query, input or model call is necessary while parked. A Windows worker thread owns the thread-affine mutex for the lifetime of the grant.
* A second writer on the **same connection** is rejected immediately. That connection could not otherwise process its own `stop_task`. Complete the first task, or use its existing authorized scope where appropriate.
* Read-only tasks and independent windows can overlap. An active foreground action still acquires the desktop input guard. Browser preparation, pairing and extension calls can mutate browser state and are conservatively scheduled as writers.
* Use `stop_task` promptly. Abrupt disconnect, an interrupted task, unconfirmed dispatch, a missing post-action readback or failed cleanup prevents automatic takeover by already parked peers. Abort on a queue error. Never re-send uncertain input.
* A new grant always requires its own live target check and fresh evidence. A successful handoff does **not** prove the user-visible business goal was met. Verify the expected application value before doing anything. Two coexisting windows on the same scene still need a shared project key in [PlanQueue](agent-plan-queue.md). Windows mutex admission makes no strict FIFO promise across processes.
* Version 2 checked scripts hold the same mutex across the complete checked program. Their existing queue limit is 15 seconds. Version 1 uses the same task admission route as MCP. Other platforms retain their per-Host behavior. Older clients, non-cooperating automation, other Windows sessions, arbitrary native calls and users retain their own input paths.

Inspect `start_task.structuredContent.window_queue` for `mode`, `waited` and `acquire_us`. This measures admission inside the process. The time from one caller requesting stop to the next receiving a grant includes native cleanup and subsequent setup. They are different measurements.

## Prefer local decisions

Use a short, fixed version 2 [checked script](agent-planned-steps.md) for known low-risk Windows UIA transitions. Use the [decision program](../../skills/cua-cli/references/decision-programs.md) when a fresh application observation determines the next batch. Select `decision_mode` in `start_task` only when advertised by the runtime.

| Diagnostic hint | When to send it |
| --- | --- |
| `program` | A real bounded program is choosing subsequent actions from live readbacks. |
| `single_step` | The operation is a single direct action. |
| `fallback_missing_recipe` | A repeated operation needs a program, but no applicable recipe is available. |
| `fallback_unsupported` | This surface cannot support the planned operation. |
| `fallback_ambiguous` | The program cannot safely select a unique target or next step. |
| `fallback_review` | An actual review boundary interrupts an otherwise programmable route. |

The hint is advisory. It carries no code, selectors, identity or grant. It never permits input or changes an authorization category. A declared program counts as observed only after the runtime sees a continuation across a readback, a final observation and a clean stop. A multi-step v2 program also needs matching planned and confirmed counts. A declared single step cannot conceal observed multi-action activity. Unlabeled repetitions and static batches remain visible. They cannot prove whether the Agent used an external loop, whether it considered code first, or whether it called a model between actions.

## Local review

```powershell
dccmcp cua -- history --days 7 --recent 8
dccmcp cua -- history --current --days 1
dccmcp cua -- history --session-tag $sessionTag --recent 20
dccmcp cua -- history --traffic benchmark --days 1 --recent 0
```

The commands inspect local records only. The default is user traffic over seven rolling days. Supported limits are 1–30 days and 0–100 recent entries. A session filter also matches direct children declaring that parent. `--current` relies on an inherited `DCC_MCP_AGENT_SESSION_ID` or `CODEX_THREAD_ID`. When the Host supplies neither value, use aggregate history. Set `DCC_CUA_TRAFFIC=benchmark` in a test process. Use `--traffic all` for an intentional combined report. Pass the same absolute `--diagnostics-dir` to both the client process and the report for an isolated store.

Interpret `code_first` together with `outcomes`, `by_route` and `partial`.

* Candidates have a multi-step v2 plan, explicit program or fallback declaration, or at least two observed actions. Requests stopped before admission are excluded. `classified_hit_rate` uses only classified candidates. `classification_coverage` shows how much is classified. `observed_share` is a conservative share across all candidates. A missing denominator produces null.
* `unclassified_with_readback_loop` identifies repeated calls with intermediate feedback and no proof of a program. `by_route` separates number of reads, mutations, continuations, errors and elapsed percentiles. Counts refer to RPC-level actions. A batch can contain multiple inputs. A clean stop confirms the task lifecycle only. Check application results separately.
* `complete_connections` aggregates protocol bytes, image counts and model usage only where the entire retained connection belongs in the filter. Missing Host usage is null. Protocol token estimates are not billed usage. The runtime does not inspect Codex transcripts. A Host can submit metered data via the existing `dcc_cua_record_model_usage` tool.
* Local stdio, terminal and script task history uses atomic snapshots under the connection directory's `decisions` child. The Windows default is `%LOCALAPPDATA%\dcc-cua\connections\decisions`. History excludes task IDs, input text, selectors, tokens, coordinates, URLs, screenshots and application titles. Session and parent tags are truncated SHA-256 digests for correlation. They serve only as pseudonymous lookup keys.
* Collection is best effort. Set `DCC_CUA_HISTORY=off` before launching a process to disable new decision history. At most 64 completed task rows are retained per connection. Retained files are pruned on subsequent writes, at most hourly, targeting 30 days and 4,096 files. Incomplete scans and discarded rows set `partial`. Treat this as a bounded diagnostic sample. A killed process may have no final record. Old runtimes cannot be reconstructed from connection counts. HTTP sessions without a local diagnostics registry do not publish local history.

For paired per-action measurements from a private benchmark snapshot, see
[Compare an existing anonymous ABBA benchmark](latency-benchmark.md#compare-an-existing-anonymous-abba-benchmark).
