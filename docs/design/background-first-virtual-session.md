# Background-First Execution & Isolated Virtual Desktop Sessions (Windows)

## Core Product Principle

**Default = Zero Mouse Stealing (`ExecutionBackgroundPolicy::BackgroundFirst`)**:
- Never steal the user's physical pointer or foreground window focus by default.
- Always surface a clear non-blocking status banner (e.g. `"正在后台独立虚拟桌面会话中为你操作，不占用本机键鼠，请稍等…"`).
- Only touch the user's physical foreground desktop when the user explicitly opts into `ExecutionBackgroundPolicy::ForegroundExplicit` (e.g., for a live on-screen demo or explicit foreground handoff).

## Empirical Windows Kernel & GPU Findings

Verified live against Blender 5.1.1 (OpenGL/Vulkan GHOST) on Windows 11 + NVIDIA GeForce RTX 5080:

| Execution Surface | Zero Mouse Steal? | Survives Host `Win+L` Lock? | GPU Swapchain (Blender/ZBrush/UE)? | Raw `SendInput` + WGC 60fps? |
|---|---|---|---|---|
| **1. Semantic / In-Process (`dcc-mcp-*`, `in_process_qt`, Background UIA, Browser Extension)** | Yes | Yes | N/A (API/IPC) | N/A |
| **2. Isolated Interactive Virtual Session (Hyper-V GPU-P / Windows Sandbox / Isolated WTS Session)** | **Yes** | **Yes** | **Yes (own DWM + GPU slice)** | **Yes (own `WinSta0\Default`)** |
| **3. Hidden Win32 Desktop (`CreateDesktopW` in `WinSta0`)** | Yes | No (`Winlogon` suspends `WinSta0`) | **No** (no active DWM compositor → blank client surface) | No (`SendInput` targets active input desktop only) |
| **4. Background `PostMessageW` + `PrintWindow` on `WinSta0\Default`** | Yes | No | Capture works (`PW_RENDERFULLCONTENT`), but GHOST Raw Input (`WM_INPUT` + `GetKeyState`) ignores background `WM_KEYDOWN` | Partial (works for standard Win32/Qt, not GHOST/RawInput) |
| **5. Explicit Foreground (`ForegroundExplicit`) + `DisplayKeepAwakeGuard`** | No (explicit user opt-in) | Prevents idle timeout only; respects `Win+L` | Yes | Yes |

## Route Priority (`plan_background_first_route`)

1. **`SemanticOrInProcessBackground`** whenever the target supports semantic/in-process background execution.
2. **`IsolatedVirtualSession`** when an isolated interactive session endpoint is attached (required for full-GPU raw-input DCCs without stealing the user's mouse).
3. **`HiddenWin32Desktop`** (`IsolatedWin32Desktop` via `CreateDesktopW`) for non-GPU standard Win32/UIA workloads.
4. **Fail-Closed Refusal (`requires_user_confirmation_for_foreground = true`)** for GPU raw-input DCCs when no isolated virtual session is attached under `BackgroundFirst`, preventing silent mouse stealing.
5. **`ExplicitForeground`** only when explicitly requested by the user, optionally paired with `DisplayKeepAwakeGuard` (`SetThreadExecutionState`) to prevent unintended idle screensaver locks without ever bypassing `Win+L` or `Winlogon`.
