# ADR 0034: Split Windows UIAccess Worker (`dcc-cua-uia`)

- Status: Accepted (Phase 1 implementation)
- Date: 2026-12-03

## Context

`dcc-cua` intentionally keeps `dcc-cua.exe` as a single standard-user Console PE executable for CLI, MCP, Native Messaging, and Host JSONL modes (see [ADR 0018](0018-single-executable-console-policy.md)). Keeping the main executable at standard-user integrity (`asInvoker`, `uiAccess="false"`) is required so MCP hosts can spawn it directly with `CreateProcess` over inherited stdio pipes and so browser/installation integrity checks never run elevated.

However, Windows enforces **User Interface Privilege Isolation (UIPI)** against standard-user processes:

1. Standard-user processes cannot inject mouse/keyboard input into or reliably automate elevated (Administrator) DCC applications, installers, or system configuration dialogs.
2. `SetForegroundWindow` is subject to foreground-lock restrictions from non-UIAccess processes.
3. Topmost safety indicators and agent cursor overlays cannot reliably sit above elevated windows or system chrome without UIAccess integrity.

On Windows, `uiAccess="true"` is a **per-executable PE manifest attribute** (`requestedExecutionLevel level="asInvoker" uiAccess="true"`), and Windows only honors it when the executable is Authenticode-signed, installed in a trusted secure location, and launched through ShellExecute/AIS rather than plain `CreateProcess`. Therefore `uiAccess="true"` cannot be added to `dcc-cua.exe` itself without breaking stdio MCP spawning and standard-user safety guarantees.

## Decision

Introduce a dedicated Windows-only worker crate and binary, `crates/dcc-cua-uia` (`dcc-cua-uia.exe`), separated from `dcc-cua.exe`:

1. **Dedicated UIAccess PE Manifest**: `crates/dcc-cua-uia/windows.manifest` declares `level="asInvoker" uiAccess="true"`, `permonitorv2` DPI awareness, and `consoleAllocationPolicy=detached` (effective on Windows 11 24H2+ / Server 2025+; pre-24H2 launchers must pass `SW_HIDE` via `ShellExecuteExW` or `CREATE_NO_WINDOW`, matching [ADR 0018](0018-single-executable-console-policy.md)), embedded at link time on MSVC targets via `crates/dcc-cua-uia/build.rs`.
2. **Parent-Authorized Lifecycle (Fail Closed)**:
   - `dcc-cua-uia.exe` refuses to start unless invoked with `--authorized-parent-pid <pid>` (non-zero, not self, single occurrence, no unknown flags).
   - On Windows, the worker attaches a process-exit watchdog (`OpenProcess(PROCESS_SYNCHRONIZE)` + `WaitForSingleObject`) to the authorized parent PID so the worker terminates immediately if its parent dies or if the wait fails, preventing orphaned UIAccess processes.
3. **Per-Parent Named Pipe with SDDL & Peer Identity Proof**:
   - Each parent uses a unique per-parent named pipe (`\\.\pipe\dcc-cua-uia-<parent_pid>-<nonce>`) instead of a single global pipe name, and the worker creates the first instance with `first_pipe_instance(true)` so startup fails closed if the pipe name is already claimed.
   - Pipe instances are created with a current-user Medium-integrity SDDL (`D:P(A;;GA;;;<owner_sid>)S:(ML;;NW;;;ME)`), with strict Windows SID format validation before SDDL formatting, blocking Low-integrity sandboxed processes from opening or spoofing the pipe.
   - Before reading any request bytes, the worker queries `GetNamedPipeClientProcessId` and the peer token user SID; any connection whose PID does not equal `authorized_parent_pid` or whose SID does not match the current user is disconnected immediately.
4. **Versioned, Bounded JSONL Worker Protocol**:
   - Shared cross-platform library (`dcc_cua_uia::protocol`, `dcc_cua_uia::auth`, `dcc_cua_uia::client`) supports `ping`, `list_tools`, `invoke_tool`, and graceful `shutdown` over bounded line-delimited JSON (`MAX_LINE_BYTES = 16 MiB`).
   - Non-Windows builds compile the full protocol/auth/client library and tests so workspace CI passes across Windows, Linux, and macOS; the `dcc-cua-uia` binary exits cleanly with a Windows-only diagnostic on non-Windows hosts.

## Consequences

- `dcc-cua.exe` remains a standard-user single executable with zero impact on MCP stdio transport, ADR 0018 console policy, or non-Windows platforms.
- `dcc-cua-uia.exe` provides the isolated privilege boundary needed for UIAccess execution without running the parent Host or Agent as Administrator.
- Subsequent phases can wire Authenticode signing / trusted-location packaging and opt-in Host elevation routing on top of this contract, and independently evaluate a thin C ABI / N-API embedding layer (`dcc-cua-sdk`) for in-process Electron/non-Rust hosts.
