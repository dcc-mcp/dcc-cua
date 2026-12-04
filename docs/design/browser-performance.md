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

The CIM fallback has no independent deadline. Cancelling its owning request
now terminates the directly owned PowerShell child; this does not prove cleanup
of descendant processes or bound a request that is never cancelled. A safe
finite deadline also needs to propagate a distinct unavailable result through
endpoint discovery and process classification: the current callers can fall
back to a default profile directory or discard the query error. Endpoint
listener ownership remains checked, but a timeout must not be represented as
an exact command-line proof. Test the deadline, cancellation, exact child
cleanup, failure propagation and legitimate slow queries before enabling it.
Two local self-process CIM probes took 15–19 seconds, so a short deadline based
on the WMI worker's three-second wait would reject known working cases. Those
two samples do not justify a production timeout value.

Semantic snapshots preserve accessibility `invalid` state when the browser
reports it. A page that communicates validation only with CSS color can still
omit that signal; verify its visible error or another independent page state.

The preceding measurements used the earlier Driver 0.68 candidate. The port to
Driver 0.69.2 requires its own build, regression tests, and isolated browser
acceptance before these measurements can be attributed to that version.

Automatic replay after a session-refresh refusal is deliberately not provided
by the MCP bridge. The structured error can prove no input was sent, but the
subsequent refresh invalidates prior evidence. Public semantic snapshots expose
opaque snapshot-scoped refs, not a stable document and element identity for
matching across observations. URL and visible label alone cannot prove that a
new ref denotes the same control in the same document. A future recovery
contract needs a Driver-owned, non-forgeable same-document and same-node proof,
fresh authorization and foreground checks, and an interruption fence before
dispatch. Until then callers must obtain fresh evidence and decide explicitly;
they must never replay an unknown or possibly sent action.
