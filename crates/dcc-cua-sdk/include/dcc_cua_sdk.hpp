/* SPDX-License-Identifier: MIT */
/* Modern C++17 RAII wrapper over the dcc-cua C ABI (v1.1+). */

#pragma once

#include "dcc_cua_abi.h"

#include <cstdint>
#include <functional>
#include <stdexcept>
#include <string>
#include <string_view>
#include <utility>
#include <vector>

namespace dcc_cua {

class Error : public std::runtime_error {
public:
  DccCuaStatus status;
  Error(DccCuaStatus st, std::string msg)
      : std::runtime_error(std::move(msg)), status(st) {}
};

class Buffer {
public:
  Buffer() noexcept = default;
  explicit Buffer(DccCuaBuffer raw) noexcept : raw_(raw) {}
  ~Buffer() noexcept { reset(); }

  Buffer(const Buffer &) = delete;
  Buffer &operator=(const Buffer &) = delete;

  Buffer(Buffer &&other) noexcept : raw_(other.raw_) {
    other.raw_ = {nullptr, 0, 0};
  }
  Buffer &operator=(Buffer &&other) noexcept {
    if (this != &other) {
      reset();
      raw_ = other.raw_;
      other.raw_ = {nullptr, 0, 0};
    }
    return *this;
  }

  void reset() noexcept { dcc_cua_buffer_free_v1(&raw_); }
  DccCuaBuffer *raw_ptr() noexcept { return &raw_; }

  std::string to_string() const {
    if (!raw_.data || raw_.len == 0) {
      return {};
    }
    return std::string(reinterpret_cast<const char *>(raw_.data), raw_.len);
  }

  std::vector<uint8_t> to_bytes() const {
    if (!raw_.data || raw_.len == 0) {
      return {};
    }
    return std::vector<uint8_t>(raw_.data, raw_.data + raw_.len);
  }

private:
  DccCuaBuffer raw_{nullptr, 0, 0};
};

class Frame {
public:
  Frame() noexcept = default;
  explicit Frame(DccCuaFrame raw) noexcept : raw_(raw) {}
  ~Frame() noexcept { reset(); }

  Frame(const Frame &) = delete;
  Frame &operator=(const Frame &) = delete;

  Frame(Frame &&other) noexcept : raw_(other.raw_) { other.raw_ = {}; }
  Frame &operator=(Frame &&other) noexcept {
    if (this != &other) {
      reset();
      raw_ = other.raw_;
      other.raw_ = {};
    }
    return *this;
  }

  void reset() noexcept { dcc_cua_frame_free_v1(&raw_); }
  DccCuaFrame *raw_ptr() noexcept { return &raw_; }

  uint32_t width() const noexcept { return raw_.width; }
  uint32_t height() const noexcept { return raw_.height; }
  int32_t x() const noexcept { return raw_.bounds_x; }
  int32_t y() const noexcept { return raw_.bounds_y; }
  uint32_t dpi() const noexcept { return raw_.dpi; }
  uint64_t sequence() const noexcept { return raw_.sequence; }
  uint64_t capture_ms() const noexcept { return raw_.capture_ms; }
  bool reused_cached() const noexcept { return raw_.reused_cached; }
  DccCuaFrameFormat format() const noexcept { return raw_.format; }
  const uint8_t *data() const noexcept { return raw_.data.data; }
  size_t size() const noexcept { return raw_.data.len; }

private:
  DccCuaFrame raw_{};
};

inline void check_status(DccCuaStatus status, Buffer &err) {
  if (status != DCC_CUA_STATUS_OK) {
    auto msg = err.to_string();
    throw Error(status, msg.empty() ? "dcc-cua SDK call failed" : std::move(msg));
  }
}

/// Enumerate visible top-level windows directly in-process (`< 2 ms`).
inline std::string list_windows_json(uint32_t filter_pid = 0,
                                     uint64_t filter_hwnd = 0) {
  Buffer out;
  Buffer err;
  auto st = dcc_cua_list_windows_json_v1(filter_pid, filter_hwnd, out.raw_ptr(),
                                         err.raw_ptr());
  check_status(st, err);
  return out.to_string();
}

/// Bring a top-level window to the foreground directly in-process.
inline bool activate_window(uint32_t pid, uint64_t hwnd) {
  bool fg = false;
  Buffer err;
  auto st = dcc_cua_activate_window_v1(pid, hwnd, &fg, err.raw_ptr());
  check_status(st, err);
  return fg;
}

/// Move-only RAII handle for an in-process native capture & trajectory session.
class Session {
public:
  using TrajectoryFn = std::function<void(const DccCuaTrajectoryEvent &)>;

  Session(uint32_t pid, uint64_t hwnd, std::string_view config_json = {}) {
    Buffer err;
    auto st = dcc_cua_session_open_v1(
        pid, hwnd,
        config_json.empty()
            ? nullptr
            : reinterpret_cast<const uint8_t *>(config_json.data()),
        config_json.size(), &raw_, err.raw_ptr());
    check_status(st, err);
  }

  ~Session() noexcept { close(); }

  Session(const Session &) = delete;
  Session &operator=(const Session &) = delete;

  Session(Session &&other) noexcept : raw_(other.raw_) { other.raw_ = nullptr; }
  Session &operator=(Session &&other) noexcept {
    if (this != &other) {
      close();
      raw_ = other.raw_;
      other.raw_ = nullptr;
    }
    return *this;
  }

  void close() noexcept {
    if (in_execute_ > 0) {
      close_pending_ = true;
      return;
    }
    dcc_cua_session_close_v1(&raw_);
  }

  void register_overlay(uint32_t overlay_pid, uint64_t overlay_hwnd = 0) {
    Buffer err;
    auto st = dcc_cua_session_register_overlay_v1(raw_, overlay_pid,
                                                  overlay_hwnd, err.raw_ptr());
    check_status(st, err);
  }

  Frame grab_frame_bgra(uint32_t timeout_ms = 120) {
    Frame frame;
    Buffer err;
    auto st = dcc_cua_session_grab_frame_v1(raw_, timeout_ms, 0.0f,
                                            frame.raw_ptr(), err.raw_ptr());
    check_status(st, err);
    return frame;
  }

  Frame grab_frame_jpeg(float quality = 0.78f, uint32_t timeout_ms = 120) {
    Frame frame;
    Buffer err;
    auto st = dcc_cua_session_grab_frame_v1(raw_, timeout_ms, quality,
                                            frame.raw_ptr(), err.raw_ptr());
    check_status(st, err);
    return frame;
  }

  std::string execute_json(std::string_view action_json,
                           TrajectoryFn on_event = {}) {
    Buffer out;
    Buffer err;
    CallbackState state{&on_event, nullptr};
    auto cb = on_event ? &trampoline : nullptr;
    void *ctx = on_event ? static_cast<void *>(&state) : nullptr;
    struct ExecuteScope {
      Session *self;
      ~ExecuteScope() noexcept {
        if (--self->in_execute_ == 0 && self->close_pending_) {
          self->close_pending_ = false;
          dcc_cua_session_close_v1(&self->raw_);
        }
      }
    };
    ++in_execute_;
    ExecuteScope scope{this};
    auto st = dcc_cua_session_execute_json_v1(
        raw_, reinterpret_cast<const uint8_t *>(action_json.data()),
        action_json.size(), cb, ctx, out.raw_ptr(), err.raw_ptr());
    if (state.exception) {
      std::rethrow_exception(state.exception);
    }
    check_status(st, err);
    return out.to_string();
  }

  bool human_interrupted() const {
    bool flag = false;
    Buffer err;
    auto st = dcc_cua_session_human_interrupted_v1(raw_, &flag, err.raw_ptr());
    check_status(st, err);
    return flag;
  }

  void reset_human_interrupt() {
    Buffer err;
    auto st = dcc_cua_session_reset_interrupt_v1(raw_, err.raw_ptr());
    check_status(st, err);
  }

private:
  struct CallbackState {
    TrajectoryFn *fn = nullptr;
    std::exception_ptr exception;
  };

  static void trampoline(void *ctx, const DccCuaTrajectoryEvent *ev) noexcept {
    if (!ctx || !ev) {
      return;
    }
    auto *state = static_cast<CallbackState *>(ctx);
    try {
      (*state->fn)(*ev);
    } catch (...) {
      if (!state->exception) {
        state->exception = std::current_exception();
      }
    }
  }

  DccCuaSession *raw_ = nullptr;
  int in_execute_ = 0;
  bool close_pending_ = false;
};

inline std::string list_installed_apps_json(bool use_warm_cache = true) {
  Buffer out;
  Buffer err;
  auto st = dcc_cua_list_installed_apps_json_v1(use_warm_cache, out.raw_ptr(), err.raw_ptr());
  check_status(st, err);
  return out.to_string();
}

inline std::string launch_app_json(const std::string &request_json) {
  Buffer out;
  Buffer err;
  auto st = dcc_cua_launch_app_json_v1(
      reinterpret_cast<const uint8_t *>(request_json.data()),
      request_json.size(),
      out.raw_ptr(),
      err.raw_ptr());
  check_status(st, err);
  return out.to_string();
}

inline std::string wait_for_window_json(const std::string &query_json) {
  Buffer out;
  Buffer err;
  auto st = dcc_cua_wait_for_window_json_v1(
      reinterpret_cast<const uint8_t *>(query_json.data()),
      query_json.size(),
      out.raw_ptr(),
      err.raw_ptr());
  check_status(st, err);
  return out.to_string();
}

inline std::string runtime_capabilities_json() {
  Buffer out;
  Buffer err;
  auto st = dcc_cua_runtime_capabilities_json_v1(out.raw_ptr(), err.raw_ptr());
  check_status(st, err);
  return out.to_string();
}

} // namespace dcc_cua
