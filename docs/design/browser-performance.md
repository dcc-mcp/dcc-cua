# Browser task performance

`dcc_cua_metrics` and `dcc-cua://connection/metrics` report aggregate timings
for the current MCP connection. `tool_calls.latency_by_method` separates task
start and stop from the task-call wrapper; `task_methods` separates closed Host
methods such as browser binding (`browser_bind`), tab snapshot
(`browser_snapshot`), navigation, activation, click and type. Each entry
contains a count, total and maximum milliseconds, and a fixed
histogram. Its seven upper bounds are published once as
`task_method_latency_bucket_upper_bounds_ms`; the eighth bucket is overflow.
These are wrapper elapsed times, including Host work, not a decomposition of
CDP, renderer, model or page-server time. The histogram supports only bounded
percentile estimates, not exact percentiles. The metrics exist only while that
MCP connection remains alive; they do not recover past direct-call sessions.

No target names, origin, URL, page contents, input text, IDs or individual
samples are recorded. Unknown caller-provided task method names share one
`other` bucket. `include_metrics` remains opt-in for action responses.

For a controlled comparison, use the same exact-window task, test fixture,
browser build, tab count and operation order for both runtimes. Record cold
startup separately from warm bind, snapshot, activate, input and post-action
verification. Keep a fresh observation and independent destination-state
readback after changes. Report successful and refused/unknown attempts
separately, the sample count and distribution, and any interleaved user work.
Never shorten a safety deadline, retry an uncertain write, or reuse a stale
snapshot just to improve a timing result.

The Driver optimization reads bounds once per unique CDP window in each
`window_candidates` proof. It still asks every page for its window and repeats
the entire proof on the next operation; errors and ambiguous bindings fail
closed. The deterministic Driver test
`window_bounds_latency_fixture_reports_bounded_round_trips` uses five tabs in
one window and simulates 20 ms per bounds reply. Five bind runs on the test
host measured a median of 154 ms before and 30 ms after, with bounds calls
falling from 25 to 5. This is a controlled mock-CDP result, not a claim about
any particular real website or human-visible workflow.

On Windows, the Driver queries the existing `Win32_Process.CommandLine` WMI
property directly before falling back to the original PowerShell/CIM path.
The query is scoped to the exact PID, is never cached, and uses a bounded
worker and wait; failure, timeout or a saturated worker leaves the original
read-only CIM fallback in place. It does not modify process-wide COM security.
In a five-tab, two-runtime isolated Chromium comparison on one Windows host,
five successive bind samples had median 2,112 ms before and 889 ms after;
semantic snapshot medians were 41 and 30 ms. These are small sequential samples
under a single machine load, not production percentiles. A separate five-run
own-process command-line comparison measured a 2,345 ms PowerShell/CIM median
and a 990 ms direct-WMI median while checking identical returned arguments.
Inputs, clicks and destination results are still separately verified; no
uncertain action is replayed automatically.

Semantic snapshots preserve accessibility `invalid` state when the browser
reports it. A page that communicates validation only with CSS color can still
omit that signal; verify its visible error or another independent page state.

## Release-candidate acceptance and authorization

An isolated Windows Chromium test of the pinned release build confirmed native
minimize and restore, exact activation of a previously hidden tab, preservation
of its existing form value and accessibility `invalid` state, entry of a test
value, and a click. A fresh page snapshot and a separate local server readback
confirmed the result. The input and click receipts themselves reported
`unverifiable`, so they were not treated as proof of effect or replayed.

One navigation returned `foreground_tab_activation_unverified` after dispatch;
a fresh binding and server readback confirmed that the requested page loaded.
The pinned SDK provided a minimal navigation receipt, so the adapter cannot
infer foreground tab activation from successful window activation. This is a
conservative compatibility response, not evidence of a navigation failure.
An explicit tab activation with a fresh tab snapshot later confirmed the exact
tab and its visibility. Consumers should observe rather than replay an
uncertain navigation.

The MCP task route reports `confirmation_required=false` and
`native_action_popups=false`: the Agent Host owns the user authorization and
a matching active task lease covers its specified target, origins and actions.
The 30-second upstream session refresh is a separate evidence freshness fence,
not a request for another user confirmation. In the acceptance test it refused
activation before dispatch with `action_attempted=false` and `input_sent=not_sent`;
after a fresh exact-tab snapshot, the requested activation succeeded. Automatic
recovery must require those typed pre-dispatch guarantees and fresh evidence;
unknown completion must never be replayed.

Escape while an indicator is active and a Host-wide stop share a process-local
interrupt generation. The in-flight error does not distinguish those causes;
foreground refusal and authorization revocation have separate error paths. A
prior interrupted snapshot has insufficient evidence to identify its trigger,
and must not be classified as a false alarm. The current route does not expose
a documented switch to disable the stop or target/authorization fences. A longer
bounded task TTL can reduce lease renewal, but does not disable the independent
session freshness check or change the granted scope.
