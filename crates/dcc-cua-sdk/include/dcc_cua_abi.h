/* SPDX-License-Identifier: MIT */

#ifndef DCC_CUA_ABI_H
#define DCC_CUA_ABI_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#if defined(_WIN32)
#if defined(DCC_CUA_ABI_BUILD)
#define DCC_CUA_API __declspec(dllexport)
#else
#define DCC_CUA_API __declspec(dllimport)
#endif
#else
#define DCC_CUA_API __attribute__((visibility("default")))
#endif

#define DCC_CUA_ABI_MAJOR 1
#define DCC_CUA_ABI_MINOR 1
#define DCC_CUA_ABI_PATCH 0

/**
 * Stable status codes returned across the dcc-cua C ABI.
 */
enum DccCuaStatus
#if defined(__cplusplus) || __STDC_VERSION__ >= 202311L
  : int32_t
#endif
{
  DCC_CUA_STATUS_OK = 0,
  DCC_CUA_STATUS_INVALID_ARGUMENT = 1,
  DCC_CUA_STATUS_NULL_POINTER = 2,
  DCC_CUA_STATUS_RUNTIME_UNAVAILABLE = 3,
  DCC_CUA_STATUS_SHUTDOWN = 4,
  DCC_CUA_STATUS_CANCELLED = 5,
  DCC_CUA_STATUS_INTERNAL = 6,
  DCC_CUA_STATUS_PANIC = 7,
  DCC_CUA_STATUS_UNAUTHORIZED = 8,
  DCC_CUA_STATUS_CAPABILITY_UNAVAILABLE = 9,
  DCC_CUA_STATUS_PROTOCOL_ERROR = 10,
};
#ifndef __cplusplus
#if __STDC_VERSION__ >= 202311L
typedef enum DccCuaStatus DccCuaStatus;
#else
typedef int32_t DccCuaStatus;
#endif
#endif

/**
 * Opaque in-process dcc-cua SDK runtime handle.
 */
typedef struct DccCuaHandle DccCuaHandle;

/**
 * Opaque token for one asynchronous operation.
 */
typedef struct DccCuaOperation DccCuaOperation;

/**
 * Semantic version of the dcc-cua C ABI.
 */
typedef struct {
  uint32_t struct_size;
  uint16_t major;
  uint16_t minor;
  uint16_t patch;
  uint16_t reserved;
} DccCuaAbiVersion;

/**
 * Caller-owned UTF-8 byte buffer returned by the ABI.
 * Release with `dcc_cua_buffer_free_v1`; freeing an empty buffer is harmless.
 */
typedef struct {
  uint8_t *data;
  size_t len;
  size_t capacity;
} DccCuaBuffer;

/**
 * Completion callback for asynchronous operations. Invoked at most once.
 * Result and error buffers are caller-owned and must be freed via
 * `dcc_cua_buffer_free_v1`.
 */
typedef void (*DccCuaCompletionV1)(void *context,
                                   DccCuaStatus status,
                                   DccCuaBuffer result,
                                   DccCuaBuffer error);

#ifdef __cplusplus
extern "C" {
#endif

/**
 * Read the runtime ABI version into `out_version`.
 */
DCC_CUA_API DccCuaStatus dcc_cua_abi_version_v1(DccCuaAbiVersion *out_version);

/**
 * Return whether this runtime supports a caller compiled for `major.minor`.
 */
DCC_CUA_API bool dcc_cua_abi_is_compatible_v1(uint16_t major, uint16_t minor);

/**
 * Free and zero a buffer returned by this ABI. Repeated calls are harmless.
 */
DCC_CUA_API void dcc_cua_buffer_free_v1(DccCuaBuffer *buffer);

/**
 * Create an in-process SDK handle. `options_json` may be empty (NULL/0) or a
 * UTF-8 JSON object accepting optional `profile_store_root` and
 * `parent_executable`. Unknown fields fail closed.
 */
DCC_CUA_API DccCuaStatus dcc_cua_create_v1(const uint8_t *options_json,
                                           size_t options_len,
                                           DccCuaHandle **out_handle,
                                           DccCuaBuffer *out_error);

/**
 * Destroy and clear a handle. Repeated calls are harmless.
 */
DCC_CUA_API void dcc_cua_destroy_v1(DccCuaHandle **handle);

/**
 * Return whether the handle still accepts operations.
 */
DCC_CUA_API DccCuaStatus dcc_cua_is_available_v1(DccCuaHandle *handle,
                                                 bool *out_available,
                                                 DccCuaBuffer *out_error);

/**
 * Return runtime metadata (versions, platform, profile count, Windows UIAccess
 * worker readiness) as caller-owned UTF-8 JSON.
 */
DCC_CUA_API DccCuaStatus dcc_cua_metadata_json_v1(DccCuaHandle *handle,
                                                  DccCuaBuffer *out_json,
                                                  DccCuaBuffer *out_error);

/**
 * Return the versioned SDK feature manifest, host protocol version, supported
 * methods, and process-isolation boundaries as caller-owned UTF-8 JSON.
 */
DCC_CUA_API DccCuaStatus dcc_cua_feature_manifest_json_v1(DccCuaHandle *handle,
                                                          DccCuaBuffer *out_json,
                                                          DccCuaBuffer *out_error);

/**
 * Return all ready built-in and installed semantic profiles as caller-owned
 * UTF-8 JSON.
 */
DCC_CUA_API DccCuaStatus dcc_cua_list_profiles_json_v1(DccCuaHandle *handle,
                                                       DccCuaBuffer *out_json,
                                                       DccCuaBuffer *out_error);

/**
 * Deterministically match a window (`application_name`, `window_title`,
 * optional `window_version`) against the in-process profile catalog.
 */
DCC_CUA_API DccCuaStatus dcc_cua_match_profile_json_v1(DccCuaHandle *handle,
                                                       const uint8_t *request_json,
                                                       size_t request_len,
                                                       DccCuaBuffer *out_json,
                                                       DccCuaBuffer *out_error);

/**
 * Invoke a supported SDK method asynchronously (`metadata`, `feature_manifest`,
 * `list_profiles`, `match_profile`, `uia_readiness`, `uipi_routing`,
 * `session_open`, `session_info`, `session_request`, `session_interrupt`,
 * `session_close`). Release `out_operation` with `dcc_cua_operation_release_v1`.
 */
DCC_CUA_API DccCuaStatus dcc_cua_invoke_async_v1(DccCuaHandle *handle,
                                                 const uint8_t *method,
                                                 size_t method_len,
                                                 const uint8_t *params_json,
                                                 size_t params_len,
                                                 DccCuaCompletionV1 callback,
                                                 void *context,
                                                 DccCuaOperation **out_operation,
                                                 DccCuaBuffer *out_error);

/**
 * Stop admission on `handle`, drain all accepted in-flight invocations, and
 * notify `callback` once all accepted invocations have finished.
 */
DCC_CUA_API DccCuaStatus dcc_cua_shutdown_v1(DccCuaHandle *handle,
                                             DccCuaCompletionV1 callback,
                                             void *context,
                                             DccCuaOperation **out_operation,
                                             DccCuaBuffer *out_error);

/**
 * Request cooperative cancellation of an asynchronous operation.
 */
DCC_CUA_API void dcc_cua_operation_cancel_v1(DccCuaOperation *operation);

/**
 * Release and clear an operation token. Repeated calls are harmless.
 */
DCC_CUA_API void dcc_cua_operation_release_v1(DccCuaOperation **operation);

#ifdef __cplusplus
}  /* extern "C" */
#endif

#endif /* DCC_CUA_ABI_H */
