//! Background-first execution routing, Win32 isolated desktop primitives,
//! virtual display/session capability discovery, and anti-idle display
//! keep-awake guards for Windows DCC-CUA workloads.
//!
//! Security boundary:
//! - Never bypasses the Windows Secure Desktop (`Winlogon`) or user-initiated
//!   screen locks (`Win+L`).
//! - Defaults to non-mouse-stealing background routes (`ExecutionBackgroundPolicy::BackgroundFirst`);
//!   foreground physical input requires explicit opt-in or an attached isolated
//!   interactive session (Hyper-V GPU-P / Windows Sandbox / isolated WTS session
//!   with its own `WinSta0\Default` and DWM compositor).

use serde::{Deserialize, Serialize};
use std::path::Path;
use windows_sys::Win32::{
    Foundation::GENERIC_ALL,
    Graphics::Gdi::{DISPLAY_DEVICEW, EnumDisplayDevicesW},
    System::{
        StationsAndDesktops::{CloseDesktop, CreateDesktopW, HDESK},
        Threading::GetCurrentProcessId,
    },
};

const DISPLAY_DEVICE_ACTIVE: u32 = 0x0000_0001;

// Kernel32 official power/session APIs (avoids adding new Cargo feature flags).
const ES_SYSTEM_REQUIRED: u32 = 0x0000_0001;
const ES_DISPLAY_REQUIRED: u32 = 0x0000_0002;
const ES_CONTINUOUS: u32 = 0x8000_0000;

unsafe extern "system" {
    fn SetThreadExecutionState(es_flags: u32) -> u32;
    fn ProcessIdToSessionId(dw_process_id: u32, p_session_id: *mut u32) -> i32;
}

/// Default execution policy governing whether CUA prefers non-mouse-stealing
/// background execution or explicit foreground control.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionBackgroundPolicy {
    /// Default: never steal the user's mouse or foreground focus unless no
    /// background/isolated route is possible and foreground is explicitly requested.
    #[default]
    BackgroundFirst,
    /// User explicitly requested visible foreground interaction on the physical desktop.
    ForegroundExplicit,
}

/// Concrete background/isolated execution route selected by the planner.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackgroundExecutionRoute {
    /// Typed in-process / semantic / browser-extension / background UIA channel.
    /// Zero mouse stealing; works even while host screen is locked.
    SemanticOrInProcessBackground,
    /// Dedicated isolated interactive Windows session (Hyper-V GPU-P VM,
    /// Windows Sandbox, or isolated WTS session with its own `WinSta0\Default`
    /// and DWM compositor). Supports full GPU DCCs (Blender/ZBrush/Maya/UE)
    /// + native WGC recording + zero host mouse stealing + survives host lock.
    IsolatedVirtualSession,
    /// Win32 isolated desktop (`CreateDesktopW`) inside `WinSta0` for non-GPU /
    /// standard Win32/UIA apps that do not require an active DWM GPU swapchain.
    HiddenWin32Desktop,
    /// Explicitly authorized foreground physical input on the user's desktop.
    ExplicitForeground,
}

/// User-facing status banner emitted while background execution is in progress.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackgroundExecutionNotice {
    pub route: BackgroundExecutionRoute,
    pub steals_user_pointer: bool,
    pub survives_host_screen_lock: bool,
    pub message_zh: String,
    pub message_en: String,
}

/// Live host capabilities relevant to isolated virtual desktop sessions.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VirtualSessionHostCapabilities {
    pub current_session_id: Option<u32>,
    pub win32_create_desktop_supported: bool,
    pub virtual_display_adapters: Vec<String>,
    pub rdp_client_available: bool,
    pub windows_sandbox_available: bool,
    pub hyperv_vmconnect_available: bool,
}

/// Workload requirements used to select the least-intrusive valid route.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackgroundRouteRequirements {
    pub policy: ExecutionBackgroundPolicy,
    /// True if the target exposes a typed/semantic/in-process background route
    /// (e.g. `dcc-mcp-*`, `in_process_qt`, background UIA patterns, browser CDP).
    pub supports_semantic_or_in_process: bool,
    /// True if the target requires hardware DWM/OpenGL/Vulkan/DirectX swapchain
    /// presentation + raw `SendInput` (e.g. Blender GHOST, ZBrush, Unreal).
    pub requires_gpu_raw_input: bool,
    /// True if an isolated interactive session endpoint (VM/Sandbox/WTS) is
    /// currently attached and ready for dispatch.
    pub isolated_virtual_session_attached: bool,
}

/// Deterministic routing result from `plan_background_first_route`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackgroundRouteDecision {
    pub allowed: bool,
    pub route: Option<BackgroundExecutionRoute>,
    pub notice: Option<BackgroundExecutionNotice>,
    pub requires_user_confirmation_for_foreground: bool,
    pub guidance: Option<String>,
}

/// Plan the least-intrusive execution route enforcing **Background-First** by
/// default: never steal the user's mouse or foreground focus unless the user
/// explicitly requests foreground mode.
#[must_use]
pub fn plan_background_first_route(req: BackgroundRouteRequirements) -> BackgroundRouteDecision {
    if req.policy == ExecutionBackgroundPolicy::ForegroundExplicit {
        return BackgroundRouteDecision {
            allowed: true,
            route: Some(BackgroundExecutionRoute::ExplicitForeground),
            notice: Some(BackgroundExecutionNotice {
                route: BackgroundExecutionRoute::ExplicitForeground,
                steals_user_pointer: true,
                survives_host_screen_lock: false,
                message_zh: "已按你的显式要求在前台窗口执行操作，期间请暂勿移动键鼠（按 Esc 可随时中断）。".into(),
                message_en: "Executing in the foreground as explicitly requested; avoid moving the mouse or keyboard (press Esc to stop).".into(),
            }),
            requires_user_confirmation_for_foreground: false,
            guidance: None,
        };
    }

    // 1. Prefer zero-pointer semantic / in-process / background UIA channels.
    if req.supports_semantic_or_in_process {
        return BackgroundRouteDecision {
            allowed: true,
            route: Some(BackgroundExecutionRoute::SemanticOrInProcessBackground),
            notice: Some(BackgroundExecutionNotice {
                route: BackgroundExecutionRoute::SemanticOrInProcessBackground,
                steals_user_pointer: false,
                survives_host_screen_lock: true,
                message_zh: "正在后台为你操作中，不占用你的鼠标和键盘，请稍等…".into(),
                message_en: "Operating in the background without using your mouse or keyboard; please wait...".into(),
            }),
            requires_user_confirmation_for_foreground: false,
            guidance: None,
        };
    }

    // 2. For GPU raw-input DCCs (Blender/ZBrush/etc.), route into an attached
    // isolated interactive virtual session (independent WinSta0\Default + DWM).
    if req.isolated_virtual_session_attached {
        return BackgroundRouteDecision {
            allowed: true,
            route: Some(BackgroundExecutionRoute::IsolatedVirtualSession),
            notice: Some(BackgroundExecutionNotice {
                route: BackgroundExecutionRoute::IsolatedVirtualSession,
                steals_user_pointer: false,
                survives_host_screen_lock: true,
                message_zh: "正在后台独立虚拟桌面会话中为你操作，不占用本机键鼠，请稍等…".into(),
                message_en: "Operating inside an isolated virtual desktop session without taking your host mouse or keyboard; please wait...".into(),
            }),
            requires_user_confirmation_for_foreground: false,
            guidance: None,
        };
    }

    // 3. Non-GPU standard Win32/UIA apps can run on a hidden Win32 desktop.
    if !req.requires_gpu_raw_input {
        return BackgroundRouteDecision {
            allowed: true,
            route: Some(BackgroundExecutionRoute::HiddenWin32Desktop),
            notice: Some(BackgroundExecutionNotice {
                route: BackgroundExecutionRoute::HiddenWin32Desktop,
                steals_user_pointer: false,
                survives_host_screen_lock: false,
                message_zh: "正在后台隐藏隔离桌面中为你操作，不占用你的键鼠，请稍等…".into(),
                message_en: "Operating on a hidden isolated desktop without using your mouse or keyboard; please wait...".into(),
            }),
            requires_user_confirmation_for_foreground: false,
            guidance: None,
        };
    }

    // 4. GPU raw-input DCC without an attached isolated virtual session must
    // NOT silently steal the user's mouse in BackgroundFirst mode.
    BackgroundRouteDecision {
        allowed: false,
        route: None,
        notice: None,
        requires_user_confirmation_for_foreground: true,
        guidance: Some(
            "Target requires hardware DWM swapchain composition and raw input, which hidden Win32 desktops (CreateDesktopW) do not composite. Attach an isolated interactive virtual session (Hyper-V GPU-P / Windows Sandbox / isolated WTS session) for zero-mouse-stealing background execution, or explicitly opt into ForegroundExplicit mode."
                .into(),
        ),
    }
}

/// Probe this Windows host for virtual display adapters, current session ID,
/// and available isolated-session providers.
#[must_use]
pub fn probe_virtual_session_capabilities() -> VirtualSessionHostCapabilities {
    let mut session_id = 0_u32;
    let current_session_id = unsafe {
        (ProcessIdToSessionId(GetCurrentProcessId(), &mut session_id) != 0).then_some(session_id)
    };
    let virtual_display_adapters = enumerate_virtual_display_adapters();
    let system_root = std::env::var_os("SystemRoot")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(r"C:\Windows"));
    let sys32 = system_root.join("System32");
    VirtualSessionHostCapabilities {
        current_session_id,
        win32_create_desktop_supported: true,
        virtual_display_adapters,
        rdp_client_available: Path::new(&sys32.join("mstsc.exe")).exists(),
        windows_sandbox_available: Path::new(&sys32.join("WindowsSandbox.exe")).exists(),
        hyperv_vmconnect_available: Path::new(&sys32.join("vmconnect.exe")).exists(),
    }
}

fn enumerate_virtual_display_adapters() -> Vec<String> {
    let mut found = Vec::new();
    for dev_num in 0..64_u32 {
        let mut device: DISPLAY_DEVICEW = unsafe { std::mem::zeroed() };
        device.cb = std::mem::size_of::<DISPLAY_DEVICEW>() as u32;
        if unsafe { EnumDisplayDevicesW(std::ptr::null(), dev_num, &mut device, 0) } == 0 {
            break;
        }
        let desc_len = device
            .DeviceString
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(device.DeviceString.len());
        let desc = String::from_utf16_lossy(&device.DeviceString[..desc_len]);
        let lower = desc.to_ascii_lowercase();
        let is_virtual = lower.contains("virtual")
            || lower.contains("idd")
            || lower.contains("parsec")
            || lower.contains("indirect")
            || lower.contains("remote display");
        if is_virtual && !found.contains(&desc) {
            let active_tag = if device.StateFlags & DISPLAY_DEVICE_ACTIVE != 0 {
                " [active]"
            } else {
                ""
            };
            found.push(format!("{desc}{active_tag}"));
        }
    }
    found
}

/// RAII handle for an isolated Win32 desktop (`WinSta0\<name>`) created via
/// `CreateDesktopW`. Useful for isolating non-GPU / UIA / message-driven
/// helper windows without disturbing the user's `WinSta0\Default` desktop.
pub struct IsolatedWin32Desktop {
    name: String,
    handle: HDESK,
}

impl IsolatedWin32Desktop {
    /// Create a uniquely named isolated Win32 desktop inside `WinSta0`.
    pub fn create(prefix: &str) -> std::io::Result<Self> {
        let sanitized: String = prefix
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
            .take(32)
            .collect();
        let base = if sanitized.is_empty() {
            "DccCuaBg"
        } else {
            &sanitized
        };
        let name = format!("{base}_{}", uuid::Uuid::new_v4().simple());
        let mut wide: Vec<u16> = name.encode_utf16().collect();
        wide.push(0);
        let handle = unsafe {
            CreateDesktopW(
                wide.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                0,
                GENERIC_ALL,
                std::ptr::null(),
            )
        };
        if handle.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        Ok(Self { name, handle })
    }

    /// Desktop object name suitable for `STARTUPINFOW.lpDesktop` (`WinSta0\<name>`).
    #[must_use]
    pub fn qualified_desktop_name(&self) -> String {
        format!(r"WinSta0\{}", self.name)
    }

    #[must_use]
    pub fn raw_handle(&self) -> HDESK {
        self.handle
    }
}

impl Drop for IsolatedWin32Desktop {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            unsafe {
                CloseDesktop(self.handle);
            }
            self.handle = std::ptr::null_mut();
        }
    }
}

/// Scoped RAII guard calling Windows official `SetThreadExecutionState` to
/// prevent idle screensaver / display timeout during a long authorized task.
///
/// Never bypasses user-initiated `Win+L` lock or Secure Desktop (`Winlogon`);
/// automatically releases the keep-awake request on drop.
pub struct DisplayKeepAwakeGuard {
    active: bool,
}

impl DisplayKeepAwakeGuard {
    #[must_use]
    pub fn acquire() -> Self {
        let prev = unsafe {
            SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED)
        };
        Self { active: prev != 0 }
    }

    #[must_use]
    pub const fn is_active(&self) -> bool {
        self.active
    }
}

impl Drop for DisplayKeepAwakeGuard {
    fn drop(&mut self) {
        if self.active {
            unsafe {
                SetThreadExecutionState(ES_CONTINUOUS);
            }
            self.active = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn background_first_prefers_semantic_and_never_steals_pointer() {
        let decision = plan_background_first_route(BackgroundRouteRequirements {
            policy: ExecutionBackgroundPolicy::BackgroundFirst,
            supports_semantic_or_in_process: true,
            requires_gpu_raw_input: true,
            isolated_virtual_session_attached: false,
        });
        assert!(decision.allowed);
        assert_eq!(
            decision.route,
            Some(BackgroundExecutionRoute::SemanticOrInProcessBackground)
        );
        let notice = decision.notice.unwrap();
        assert!(!notice.steals_user_pointer);
        assert!(notice.survives_host_screen_lock);
        assert!(notice.message_zh.contains("后台"));
    }

    #[test]
    fn background_first_routes_gpu_dcc_to_isolated_virtual_session_when_attached() {
        let decision = plan_background_first_route(BackgroundRouteRequirements {
            policy: ExecutionBackgroundPolicy::BackgroundFirst,
            supports_semantic_or_in_process: false,
            requires_gpu_raw_input: true,
            isolated_virtual_session_attached: true,
        });
        assert!(decision.allowed);
        assert_eq!(
            decision.route,
            Some(BackgroundExecutionRoute::IsolatedVirtualSession)
        );
        let notice = decision.notice.unwrap();
        assert!(!notice.steals_user_pointer);
        assert!(notice.survives_host_screen_lock);
    }

    #[test]
    fn background_first_refuses_silent_foreground_steal_for_gpu_dcc_without_virtual_session() {
        let decision = plan_background_first_route(BackgroundRouteRequirements {
            policy: ExecutionBackgroundPolicy::BackgroundFirst,
            supports_semantic_or_in_process: false,
            requires_gpu_raw_input: true,
            isolated_virtual_session_attached: false,
        });
        assert!(!decision.allowed);
        assert_eq!(decision.route, None);
        assert!(decision.requires_user_confirmation_for_foreground);
        assert!(
            decision
                .guidance
                .as_deref()
                .unwrap()
                .contains("CreateDesktopW")
        );
    }

    #[test]
    fn foreground_explicit_is_allowed_with_clear_pointer_notice() {
        let decision = plan_background_first_route(BackgroundRouteRequirements {
            policy: ExecutionBackgroundPolicy::ForegroundExplicit,
            supports_semantic_or_in_process: false,
            requires_gpu_raw_input: true,
            isolated_virtual_session_attached: false,
        });
        assert!(decision.allowed);
        assert_eq!(
            decision.route,
            Some(BackgroundExecutionRoute::ExplicitForeground)
        );
        let notice = decision.notice.unwrap();
        assert!(notice.steals_user_pointer);
        assert!(!notice.survives_host_screen_lock);
    }

    #[test]
    fn isolated_win32_desktop_creates_and_cleans_up_cleanly() {
        let desk =
            IsolatedWin32Desktop::create("DccCuaUnit").expect("CreateDesktopW should succeed");
        assert!(
            desk.qualified_desktop_name()
                .starts_with(r"WinSta0\DccCuaUnit_")
        );
        assert!(!desk.raw_handle().is_null());
        drop(desk);
    }

    #[test]
    fn display_keep_awake_guard_acquires_and_restores() {
        let guard = DisplayKeepAwakeGuard::acquire();
        assert!(guard.is_active());
        drop(guard);
    }

    #[test]
    fn host_capability_probe_reports_session_and_win32_support() {
        let caps = probe_virtual_session_capabilities();
        assert!(caps.win32_create_desktop_supported);
        assert!(caps.current_session_id.is_some());
    }
}
