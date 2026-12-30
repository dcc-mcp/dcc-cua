# ADR 0035: Thin In-Process C ABI SDK (`dcc-cua-sdk`)

- Status: Accepted (Phase 3 implementation)
- Date: 2026-12-03

## Context

`dcc-cua` provides Rust workspace crates for Rust hosts and a standalone `dcc-cua` CLI/MCP/Host JSONL executable for process-isolated consumers. However, non-Rust desktop hosts—such as Electron (N-API), AuroraView, Python (`ctypes`/`cffi`), and C++ studio launchers—currently must spawn a child process and speak JSONL over stdio/named pipes even for read-only metadata, profile discovery/matching, and UIAccess readiness checks.

Upstream `cua-driver` separates a thin C ABI shared library (`cua_driver_sdk.dll` + `cua_driver_abi.h`) so language bindings (such as a small `.node` N-API addon) can embed the runtime in-process and evolve independently of host ABI upgrades.

## Decision

Introduce `crates/dcc-cua-sdk`, built as both `rlib` and `cdylib` (`dcc_cua_sdk.dll` / `libdcc_cua_sdk.so` / `libdcc_cua_sdk.dylib`), with a versioned C header at `crates/dcc-cua-sdk/include/dcc_cua_abi.h`:

1. **Stable C ABI v1.0.0**:
   - Exposes `dcc_cua_abi_version_v1` and `dcc_cua_abi_is_compatible_v1` so hosts can fail closed on ABI mismatch.
   - Uses explicit caller-owned byte buffers (`DccCuaBuffer`) released via `dcc_cua_buffer_free_v1` (idempotent, null-safe).
   - Uses opaque handles (`DccCuaHandle`, `DccCuaOperation`) with explicit destroy/release entry points.
2. **Panic Containment & Fail-Closed Validation**:
   - Every `extern "C"` entry point runs inside `std::panic::catch_unwind` and translates panics to `DCC_CUA_STATUS_PANIC` so a panic can never unwind across FFI.
   - JSON options passed to `dcc_cua_create_v1` and request payloads reject unknown fields (`#[serde(deny_unknown_fields)]`).
   - Null pointers, invalid UTF-8, and post-shutdown calls fail closed with structured status codes and JSON error payloads.
3. **In-Process Capabilities & Extensible Async Surface**:
   - Synchronous in-process APIs for `metadata`, `list_profiles`, and `match_profile` backed directly by `dcc-cua-profiles` and `dcc-cua-uia` readiness probing (zero subprocess overhead).
   - Asynchronous callback API (`dcc_cua_invoke_async_v1` + `dcc_cua_operation_cancel_v1` + `dcc_cua_operation_release_v1` + `dcc_cua_shutdown_v1`) running on a handle-owned Tokio runtime, providing a stable foundation for future thin N-API / Python bindings and live Host session calls without breaking ABI compatibility.

## Consequences

- Non-Rust desktop hosts can load `dcc_cua_sdk` in-process via a thin C/N-API/ctypes wrapper while keeping `dcc-cua.exe` and `dcc-cua-uia.exe` untouched.
- Existing Rust workspace crates, CLI/MCP contracts, and release archive policies remain unaffected; distribution of `dcc_cua_sdk` in SKU archives can be enabled explicitly in a follow-up once downstream Electron/Python consumers adopt it.

## Amendment: Authorized Session Client & CMake Template (v1.1.0)

`dcc-cua-sdk` ABI v1.1.0 extends the existing `dcc_cua_invoke_async_v1` surface with authorized session client methods (`session_open`, `session_info`, `session_request`, `session_interrupt`, `session_close`) backed directly by `dcc-cua-client` (`HostClient` / `LogicalTaskSession`) and `dcc-cua-protocol`, plus `dcc_cua_feature_manifest_json_v1` and fail-closed status codes (`UNAUTHORIZED`, `CAPABILITY_UNAVAILABLE`, `PROTOCOL_ERROR`).

- Compatibility rule: `dcc_cua_abi_is_compatible_v1(major, minor)` accepts `major == 1 && minor <= 1` and fails closed otherwise.
- Security boundary: local IPC endpoints only, no privileged execution in the client DLL, `window_capability` is never returned in JSON receipts, and interrupted/timed-out sessions fail closed by dropping the underlying Host connection.
- Native consumer packaging: `crates/dcc-cua-sdk/cmake/` provides `dcc-cua-sdkConfig.cmake` and `dcc-cua-sdkConfigVersion.cmake` exporting `DccCua::sdk`, validated by the out-of-tree C11 example at `crates/dcc-cua-sdk/examples/cmake-consumer/`.
