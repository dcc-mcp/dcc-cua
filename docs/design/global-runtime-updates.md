# Keeping the installed runtime current

The runtime, the DCC-MCP launcher, the browser extension and the Driver SDK have separate release versions. Consult the actual executable and a published bundle for its OS and CPU. A source tag may exist before all release assets are ready.

## Policy and triggers

The default policy is `ask`. Inspect it with `dcc-cua update policy show`. Use `dcc-cua update check` for a read-only release check, or `dcc-cua update apply` for an authorized manual update. The update check includes the current process version, the published version, eligibility and the most recent maintenance outcome.

An explicit `dcc-cua update policy set auto --yes` opts in to newer stable releases within the same major version. Change back with `dcc-cua update policy set ask`. `dcc-cua update policy set off`, `CI=1`, `DCC_CUA_NO_UPDATE_CHECK=1` or `DCC_MCP_DISABLE_UPDATE_CHECK=1` suppresses background work. Explicit checks and manual updates still work. A custom binary outside a managed directory cannot automatically replace itself.

Checks run in a detached child on MCP initialization, after successful task cleanup, at protocol host exit and after normal CLI commands. Nothing is installed on a timer while the machine is idle. A fresh policy opt-in or runtime change prompts a new check. Auto mode rechecks at the next eligible boundary after one hour. Failed installations back off 15 minutes. Busy installs defer until the next available task boundary. Ask mode caches positive lookups for 24 hours and unsuccessful lookups for one hour.

The worker uses the official latest-release redirect and verifies the platform archive and its SHA-256 sidecar exist. It never installs from a cached version string. It checks consent again under the installation lock, verifies the running file hash and requires the native companions and router skill. Active MCP tasks hold shared leases until cleanup. The updater uses an exclusive lock for replacement and rollback. A running process keeps its loaded code. Reconnect MCP clients after installation and reload any updated skills.

## Managed resources

An installation with a `.dcc-cua-install-receipt.json` receives the complete set of packaged resources under the supported component paths. The receipt is generated from staged files and is included in the rollback transaction. Changed or unowned local resources cause a refusal. An unrecognized or retired file is left untouched. A standalone binary updates the CLI, native companions and existing router copies without taking ownership of adjacent files.

Inspect all of the following locally.

```shell
python scripts/cua_global_check.py --online
dccmcp components status dcc-cua --output json
dccmcp components check-update dcc-cua --output json
```

The audit needs Python 3.11+ and psutil. It validates receipt paths and hashes, PATH duplicates, the actual MCP child, overrides and policy. A receipt is local evidence. For independent verification compare it to the official per-target manifest digest published with the GitHub release. If authorized to reconcile an incomplete installation use `dccmcp components ensure dcc-cua --version <published-version> --yes`. Back up edited local resources first.

## Compatibility with notice-only clients

For a client that persists the policy but lacks the worker installer, use
`python scripts/cua_global_check.py --maintain`. It performs one maintenance
pass. It checks explicit opt-in, the managed inventory, the active route and
the component manager's independent version before pinning the target. If
there is no newer stable same-major bundle, it takes no installation action.
The tool creates no background service. Existing release binaries keep their
original behavior until a release containing the new worker is installed.
