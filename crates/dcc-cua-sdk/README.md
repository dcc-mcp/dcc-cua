# `dcc-cua-sdk`

Thin in-process C ABI shared library (`dcc_cua_sdk.dll` / `libdcc_cua_sdk.so` / `libdcc_cua_sdk.dylib`) and versioned C header (`include/dcc_cua_abi.h`) for embedding `dcc-cua` in non-Rust hosts (C/C++, Python, Electron N-API, AuroraView) while preserving process-isolated privileged/native Host boundaries.

## C ABI v1.1.0 Surface

- **Version negotiation**: `dcc_cua_abi_version_v1`, `dcc_cua_abi_is_compatible_v1` (accepts `major == 1 && minor <= 1`; rejects higher minor or different major versions).
- **Runtime & metadata**: `dcc_cua_create_v1`, `dcc_cua_destroy_v1`, `dcc_cua_is_available_v1`, `dcc_cua_metadata_json_v1`, `dcc_cua_feature_manifest_json_v1`, `dcc_cua_buffer_free_v1`.
- **Profiles**: `dcc_cua_list_profiles_json_v1`, `dcc_cua_match_profile_json_v1`.
- **Async operations & shutdown**: `dcc_cua_invoke_async_v1`, `dcc_cua_operation_cancel_v1`, `dcc_cua_operation_release_v1`, `dcc_cua_shutdown_v1`.

### Authorized Session Methods (`dcc_cua_invoke_async_v1`)

Built directly on `dcc-cua-client` (`HostClient` / `LogicalTaskSession`) and `dcc-cua-protocol` without reimplementing the Host protocol:

| Method | Purpose |
| --- | --- |
| `session_open` | Connect to a local Host IPC endpoint (named pipe / Unix socket), negotiate protocol version and required capabilities fail-closed, optionally verify `expected_process_id`, and open a grant-scoped `LogicalTaskSession` with exact PID/HWND target identity. |
| `session_info` | Return read-only non-secret session metadata (`session_id`, `task_grant_id`, `connection_id`, `target`, `capabilities`, `isolation`). Never exposes `window_capability`. |
| `session_request` | Send a scoped request through `LogicalTaskSession` (automatically binding `session_id`, `task_grant_id`, and `window_capability`, rejecting conflicting credentials). Returns structured receipt with `latency_ms`. |
| `session_interrupt` | Cooperatively interrupt an in-flight session request (e.g. human takeover or abort) and fail closed by dropping the interrupted connection. |
| `session_close` | Send `stop_session` and release the session handle cleanly. |

Additional fail-closed status codes in v1.1.0:

- `DCC_CUA_STATUS_UNAUTHORIZED` (`8`): missing/invalid grant or authorization rejection.
- `DCC_CUA_STATUS_CAPABILITY_UNAVAILABLE` (`9`): required capability or protocol version not supported by the Host.
- `DCC_CUA_STATUS_PROTOCOL_ERROR` (`10`): local Host transport/protocol failure or timeout.

## Isolation Boundaries

- The client DLL never executes arbitrary elevated commands or embeds privileged UIAccess workers.
- Local IPC endpoints only (named pipes on Windows, Unix domain sockets on Unix); network URLs are rejected by `dcc-cua-client`.
- `dcc-cua.exe` and `dcc-cua-uia.exe` remain independently installed executables.

## Out-of-tree CMake Consumer

See [`examples/cmake-consumer/`](examples/cmake-consumer/) and [`cmake/dcc-cua-sdkConfig.cmake`](cmake/dcc-cua-sdkConfig.cmake) for linking a C/C++ project via `find_package(dcc-cua-sdk 1.0 REQUIRED CONFIG)` and `DccCua::sdk`.
