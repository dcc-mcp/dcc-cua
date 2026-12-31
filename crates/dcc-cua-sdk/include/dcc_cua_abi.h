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
#define DCC_CUA_ABI_MINOR 2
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
 * Opaque in-process native capture & trajectory execution session (ABI v1.1+).
 */
typedef struct DccCuaSession DccCuaSession;

/**
 * Pixel payload format of `DccCuaFrame.data`.
 */
typedef uint32_t DccCuaFrameFormat;
#define DCC_CUA_FRAME_FORMAT_BGRA8 0u
#define DCC_CUA_FRAME_FORMAT_JPEG  1u

/**
 * Caller-owned captured frame returned by `dcc_cua_session_grab_frame_v1`.
 * Release with `dcc_cua_frame_free_v1`.
 */
typedef struct {
  uint32_t width;
  uint32_t height;
  int32_t bounds_x;
  int32_t bounds_y;
  int32_t bounds_w;
  int32_t bounds_h;
  uint32_t dpi;
  DccCuaFrameFormat format;
  uint64_t sequence;
  uint64_t capture_ms;
  bool reused_cached;
  DccCuaBuffer data;
} DccCuaFrame;

/**
 * Real-time pointer/gesture telemetry sample emitted synchronously during
 * `dcc_cua_session_execute_json_v1` so GPU overlays stay frame-locked.
 */
typedef struct {
  int32_t x;
  int32_t y;
  uint32_t phase;
  uint8_t button_down;
  uint64_t elapsed_ms;
} DccCuaTrajectoryEvent;

typedef void (*DccCuaTrajectoryCallbackV1)(void *context,
                                           const DccCuaTrajectoryEvent *event);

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

/* ---------------- Native In-Process Session API (ABI v1.1+) ---------------- */

/**
 * Enumerate visible top-level desktop windows in-process (`< 2 ms`, zero spawn).
 * Pass `0` for `filter_pid` or `filter_hwnd` to match all.
 */
DCC_CUA_API DccCuaStatus dcc_cua_list_windows_json_v1(uint32_t filter_pid,
                                                      uint64_t filter_hwnd,
                                                      DccCuaBuffer *out_json,
                                                      DccCuaBuffer *out_error);

/**
 * Bring the exact `(pid, hwnd)` top-level window to the foreground in-process.
 */
DCC_CUA_API DccCuaStatus dcc_cua_activate_window_v1(uint32_t pid,
                                                    uint64_t hwnd,
                                                    bool *out_foreground,
                                                    DccCuaBuffer *out_error);

/**
 * Open an in-process native capture & trajectory session bound to `(pid, hwnd)`.
 * `config_json` may be empty (NULL/0) or a UTF-8 JSON `NativeSessionConfig`.
 */
DCC_CUA_API DccCuaStatus dcc_cua_session_open_v1(uint32_t pid,
                                                 uint64_t hwnd,
                                                 const uint8_t *config_json,
                                                 size_t config_len,
                                                 DccCuaSession **out_session,
                                                 DccCuaBuffer *out_error);

/**
 * Close and free a native session handle. Repeated calls are harmless.
 */
DCC_CUA_API void dcc_cua_session_close_v1(DccCuaSession **session);

/**
 * Trust a companion overlay PID and/or HWND (e.g., GuideKit GPU overlay) so
 * Z-order occlusion checks never reject input underneath it.
 */
DCC_CUA_API DccCuaStatus dcc_cua_session_register_overlay_v1(
    DccCuaSession *session,
    uint32_t overlay_pid,
    uint64_t overlay_hwnd,
    DccCuaBuffer *out_error);

/**
 * Grab one frame directly from the persistent WGC pool.
 * Pass `jpeg_quality <= 0.0f` for raw BGRA8, or `(0.0f, 1.0f]` for hardware
 * SIMD WIC JPEG output. Release `out_frame` with `dcc_cua_frame_free_v1`.
 */
DCC_CUA_API DccCuaStatus dcc_cua_session_grab_frame_v1(DccCuaSession *session,
                                                       uint32_t timeout_ms,
                                                       float jpeg_quality,
                                                       DccCuaFrame *out_frame,
                                                       DccCuaBuffer *out_error);

/**
 * Free and zero a `DccCuaFrame` returned by `dcc_cua_session_grab_frame_v1`.
 */
DCC_CUA_API void dcc_cua_frame_free_v1(DccCuaFrame *frame);

/**
 * Execute one declarative `NativeAction` JSON payload with smooth trajectory
 * pacing and optional synchronous `callback` telemetry for GPU overlays.
 */
DCC_CUA_API DccCuaStatus dcc_cua_session_execute_json_v1(
    DccCuaSession *session,
    const uint8_t *action_json,
    size_t action_len,
    DccCuaTrajectoryCallbackV1 callback,
    void *context,
    DccCuaBuffer *out_result_json,
    DccCuaBuffer *out_error);

/**
 * Query whether human mouse/keyboard takeover or Escape interrupted this session.
 */
DCC_CUA_API DccCuaStatus dcc_cua_session_human_interrupted_v1(
    DccCuaSession *session,
    bool *out_interrupted,
    DccCuaBuffer *out_error);

/**
 * Clear the latched human-interrupted flag on `session`.
 */
DCC_CUA_API DccCuaStatus dcc_cua_session_reset_interrupt_v1(
    DccCuaSession *session,
    DccCuaBuffer *out_error);

/* ------- Installed Apps, Launch, Wait & GPU Capabilities (ABI v1.2+) ------- */

/**
 * Enumerate installed desktop applications in-process, returning the shared
 * warm cache (`< 1 ms`) when `use_warm_cache` is true and fresh, or scanning
 * directly and populating the cache (zero `dcc-cua.exe` spawn).
 */
DCC_CUA_API DccCuaStatus dcc_cua_list_installed_apps_json_v1(
    bool use_warm_cache,
    DccCuaBuffer *out_json,
    DccCuaBuffer *out_error);

/**
 * Launch an application directly in-process via platform APIs.
 * `request_json` is a UTF-8 JSON object (`path`, `launch_path`, `aumid`, or `name`).
 */
DCC_CUA_API DccCuaStatus dcc_cua_launch_app_json_v1(
    const uint8_t *request_json,
    size_t request_len,
    DccCuaBuffer *out_json,
    DccCuaBuffer *out_error);

/**
 * Wait in-process for a visible top-level window matching `query_json`
 * (`pid`, `process_name`, `title_contains`, `timeout_ms`).
 */
DCC_CUA_API DccCuaStatus dcc_cua_wait_for_window_json_v1(
    const uint8_t *query_json,
    size_t query_len,
    DccCuaBuffer *out_json,
    DccCuaBuffer *out_error);

/**
 * Inspect native GPU hardware encoders (Media Foundation NVENC/QSV/AMF),
 * WGC/WIC readiness, and shared warm-cache / resident-host status.
 */
DCC_CUA_API DccCuaStatus dcc_cua_runtime_capabilities_json_v1(
    DccCuaBuffer *out_json,
    DccCuaBuffer *out_error);

/**
 * Open a validated `http://` or `https://` URL in the user's default browser.
 * Returns `DCC_CUA_STATUS_INVALID_ARGUMENT` for invalid URL input and
 * `DCC_CUA_STATUS_RUNTIME_UNAVAILABLE` for unsupported-platform or shell launch
 * failures. Release `out_error` with `dcc_cua_buffer_free_v1`.
 */
DCC_CUA_API DccCuaStatus dcc_cua_open_url_v1(const uint8_t *url_ptr,
                                             size_t url_len,
                                             DccCuaBuffer *out_error);

/**
 * Snapshot compact interactive UI Automation controls (`#1..#N`) for
 * `(pid, hwnd)` with password/credential fields redacted.
 * Caller owns `out_json` and `out_error`; release both with
 * `dcc_cua_buffer_free_v1`.
 */
DCC_CUA_API DccCuaStatus dcc_cua_snapshot_ui_elements_json_v1(
    uint32_t pid,
    uint64_t hwnd,
    uint32_t max_nodes,
    uint32_t max_depth,
    DccCuaBuffer *out_json,
    DccCuaBuffer *out_error);

/**
 * Capture the primary monitor in-process as BGRA8 (`jpeg_quality <= 0.0f`) or
 * JPEG (`jpeg_quality > 0.0f`, clamped to `[0.1f, 1.0f]`).
 * Caller owns `out_frame` and `out_error`; release `out_frame` with
 * `dcc_cua_frame_free_v1` and `out_error` with `dcc_cua_buffer_free_v1`.
 */
DCC_CUA_API DccCuaStatus dcc_cua_capture_desktop_frame_v1(
    float jpeg_quality,
    DccCuaFrame *out_frame,
    DccCuaBuffer *out_error);

/**
 * Unhide and restore a running system-tray-hidden main window matching any
 * comma-separated executable stem in `names_ptr` (e.g. `"weixin,wechat"`).
 * Writes the woken `NativeWindowInfo` JSON (or `null`) to `out_json`.
 * Caller owns `out_json` and `out_error`; release both with
 * `dcc_cua_buffer_free_v1`.
 */
DCC_CUA_API DccCuaStatus dcc_cua_wake_tray_window_json_v1(
    const uint8_t *names_ptr,
    size_t names_len,
    DccCuaBuffer *out_json,
    DccCuaBuffer *out_error);

#ifdef __cplusplus
}  /* extern "C" */
#endif

#endif /* DCC_CUA_ABI_H */
