use serde::Serialize;
use serde_json::Value;
#[cfg(windows)]
use serde_json::json;

use crate::contracts::{ComputerUseError, ComputerUseErrorCode};
use crate::contracts::{ComputerUseResult, ComputerUseTargetScope};
use crate::sensitive_target_policy::validate_observed_application_identity;

fn finish_inventory(rows: Vec<Value>, failure: Option<String>) -> ComputerUseResult<Vec<Value>> {
    match failure {
        None => Ok(rows),
        Some(reason) => Err(ComputerUseError::new(
            ComputerUseErrorCode::TargetUnavailable,
            format!("window discovery is unknown, not application absence: {reason}"),
        )
        .with_details(crate::ComputerUseErrorDetails {
            window_inventory: Some(crate::ComputerUseWindowInventoryDiagnostic {
                complete: false,
                reason,
                partial_candidates: rows
                    .iter()
                    .filter_map(|row| {
                        Some(crate::ComputerUseWindowInventoryCandidate {
                            process_id: row["pid"].as_u64().and_then(|pid| pid.try_into().ok()),
                            window_handle: row["window_id"].as_u64()?,
                        })
                    })
                    .collect(),
            }),
            ..Default::default()
        })),
    }
}

/// Known Windows IME helper window class names created automatically per GUI thread.
const IME_HELPER_WINDOW_CLASSES: &[&str] = &["IME", "MSCTFIME UI"];

/// Known Windows IME helper window titles.
const IME_HELPER_WINDOW_TITLES: &[&str] = &["Default IME", "MSCTFIME UI"];

/// Returns `true` when a top-level window is an invisible/system IME helper
/// (`Default IME`, `MSCTFIME UI`) or a non-minimized zero-area (`<= 0` width or
/// height) ghost window that should be excluded from normal window listing.
pub(crate) fn is_ghost_window(
    class_name: Option<&str>,
    title: Option<&str>,
    visible: bool,
    minimized: bool,
    dimensions: Option<(i32, i32)>,
) -> bool {
    if class_name.is_some_and(|class| IME_HELPER_WINDOW_CLASSES.contains(&class)) {
        return true;
    }
    if !visible && title.is_some_and(|value| IME_HELPER_WINDOW_TITLES.contains(&value)) {
        return true;
    }
    if !minimized && dimensions.is_some_and(|(width, height)| width <= 0 || height <= 0) {
        return true;
    }
    false
}

/// Cross-platform inventory row check matching [`is_ghost_window`] for SDK or
/// post-filtered window lists. Rows with `metadata_complete == false` are
/// preserved so callers still observe discovery errors.
pub(crate) fn is_ghost_window_row(row: &Value) -> bool {
    if row["metadata_complete"] == false {
        return false;
    }
    let class_name = row["class_name"].as_str();
    let title = row["title"].as_str();
    let minimized = row["minimized"]
        .as_bool()
        .or_else(|| row["is_minimized"].as_bool())
        .unwrap_or(false);
    let visible = row["is_on_screen"].as_bool().unwrap_or(false);
    let dimensions = row["bounds"]
        .as_object()
        .and_then(bounds)
        .map(|[_, _, width, height]| (width, height))
        .or_else(|| {
            let array = row["bounds"].as_array()?;
            if array.len() == 4 {
                Some((bound(&array[2])?, bound(&array[3])?))
            } else {
                None
            }
        });
    is_ghost_window(class_name, title, visible, minimized, dimensions)
}

pub(crate) fn filter_inventory(
    query: &crate::ComputerUseWindowQuery,
    rows: Vec<Value>,
) -> ComputerUseResult<Vec<Value>> {
    let selective = query.app.is_some()
        || query.process_id.is_some()
        || query.window_handle.is_some()
        || query.window_title.is_some()
        || query.on_screen_only;
    if selective {
        let mut failures = Vec::new();
        for row in rows.iter().filter(|row| row["metadata_complete"] == false) {
            // Unknown fields remain unknown; a known conflicting selector alone
            // can exclude this candidate without fabricating identity evidence.
            let could_match = (row["app_name"].as_str().is_none() || query.matches_window_app(row))
                && query.process_id.is_none_or(|expected| {
                    row["pid"]
                        .as_u64()
                        .is_none_or(|pid| pid == u64::from(expected))
                })
                && query.window_handle.is_none_or(|expected| {
                    row["window_id"]
                        .as_u64()
                        .is_none_or(|handle| handle == expected)
                })
                && query.window_title.as_deref().is_none_or(|expected| {
                    row["title"].as_str().is_none_or(|title| title == expected)
                })
                && (!query.on_screen_only || row["is_on_screen"].as_bool() != Some(false));
            if could_match {
                let errors = row["metadata_errors"].as_array().map(|errors| {
                    errors
                        .iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join("; ")
                });
                failures.push(
                    errors
                        .filter(|errors| !errors.is_empty())
                        .unwrap_or_else(|| "native window metadata unresolved".into()),
                );
            }
        }
        if !failures.is_empty() {
            return finish_inventory(rows, Some(failures.join("; ")));
        }
    }
    Ok(rows
        .into_iter()
        .filter(|row| {
            !is_ghost_window_row(row)
                && query.matches_window(row)
                && (!query.on_screen_only || row["is_on_screen"] == true)
        })
        .collect())
}

#[cfg(test)]
mod tests;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct WindowTarget {
    pub(crate) pid: u32,
    pub(crate) window_id: u64,
    pub(crate) title: String,
    pub(crate) app_name: String,
    pub(crate) bounds: [i32; 4],
    #[serde(default)]
    pub(crate) is_on_screen: bool,
    #[serde(default)]
    pub(crate) is_minimized: bool,
    #[serde(default)]
    pub(crate) z_index: Option<i32>,
    #[serde(default)]
    pub(crate) is_foreground: bool,
}

impl WindowTarget {
    pub(crate) fn from_value(value: &Value) -> Option<Self> {
        if value["metadata_complete"] == false {
            return None;
        }
        Some(Self {
            pid: value["pid"].as_u64()?.try_into().ok()?,
            window_id: value["window_id"].as_u64()?,
            title: value["title"].as_str().unwrap_or_default().to_owned(),
            app_name: value["app_name"].as_str().unwrap_or_default().to_owned(),
            bounds: bounds(value["bounds"].as_object()?)?,
            is_on_screen: value["is_on_screen"].as_bool().unwrap_or(false),
            is_minimized: value["minimized"].as_bool().unwrap_or(false),
            z_index: value["z_index"]
                .as_i64()
                .and_then(|value| value.try_into().ok()),
            is_foreground: value["is_foreground"].as_bool().unwrap_or(false),
        })
    }
}

impl ComputerUseTargetScope {
    pub(crate) fn matches(&self, target: &WindowTarget) -> bool {
        self.process_id.is_none_or(|value| value == target.pid)
            && self
                .window_handle
                .is_none_or(|value| value == target.window_id)
            && self
                .window_title
                .as_deref()
                .is_none_or(|value| value == target.title)
    }
}

pub(crate) fn validate_target_policy(target: &WindowTarget) -> ComputerUseResult<()> {
    validate_observed_application_identity(&target.app_name)
}

pub(crate) fn validate_target_policy_with_authorization(
    target: &WindowTarget,
    session_id: &str,
    authorization: Option<&crate::NativeTaskAuthorization>,
) -> ComputerUseResult<()> {
    if let Some(authorization) = authorization {
        authorization.validate(session_id, target.pid, target.window_id)?;
        crate::sensitive_target_policy::validate_authorized_application_identity(&target.app_name)
    } else {
        validate_target_policy(target)
    }
}

/// Enumerate native window metadata without starting capture, input, or cursor services.
/// Returns `None` when the platform needs the regular SDK inventory route.
pub fn native_inventory(
    process_id: Option<u32>,
    on_screen_only: bool,
) -> Option<ComputerUseResult<Vec<Value>>> {
    #[cfg(windows)]
    {
        Some(windows_inventory(process_id, on_screen_only))
    }
    #[cfg(not(windows))]
    {
        let _ = (process_id, on_screen_only);
        None
    }
}

/// Application effects are diagnostic only. Keep the complete inventory for
/// target discovery, authorization, occlusion evidence and dialog matching.
#[cfg(windows)]
pub(crate) fn application_effect_inventory() -> ComputerUseResult<Vec<crate::TopLevelWindowSnapshot>>
{
    let mut effects = Vec::new();
    collect_windows(None, true, Some(&mut effects))?;
    Ok(effects)
}

#[cfg(windows)]
#[derive(Clone, Copy, PartialEq, Eq)]
enum InventoryPurpose {
    Discovery,
    ApplicationEffects,
}

#[cfg(windows)]
impl InventoryPurpose {
    fn omit_presenter(self, pid: u32, class_name: Option<&str>) -> bool {
        // Querying an in-process title synchronously messages its presenter
        // thread. A cursor or execution frame is never an application effect.
        self == Self::ApplicationEffects
            && pid == std::process::id()
            && matches!(
                class_name,
                Some("DccCuaControlFrame" | "Cua.AgentCursorOverlay")
            )
    }
}

#[cfg(windows)]
struct WindowsInventoryContext<'a> {
    effects: Option<&'a mut Vec<crate::TopLevelWindowSnapshot>>,
    purpose: InventoryPurpose,
    process_id: Option<u32>,
    on_screen_only: bool,
    foreground: usize,
    z_index: i32,
    process_names: std::collections::HashMap<u32, Result<String, String>>,
    failures: Vec<String>,
    rows: Vec<Value>,
}

#[cfg(windows)]
struct PhysicalDpiScope {
    previous: windows_sys::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT,
}

#[cfg(windows)]
impl PhysicalDpiScope {
    fn enter() -> Option<Self> {
        use windows_sys::Win32::UI::HiDpi::{
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext,
        };

        let previous =
            unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        (!previous.is_null()).then_some(Self { previous })
    }
}

#[cfg(windows)]
impl Drop for PhysicalDpiScope {
    fn drop(&mut self) {
        use windows_sys::Win32::UI::HiDpi::SetThreadDpiAwarenessContext;

        let _ = unsafe { SetThreadDpiAwarenessContext(self.previous) };
    }
}

#[cfg(windows)]
fn windows_inventory(
    process_id: Option<u32>,
    on_screen_only: bool,
) -> ComputerUseResult<Vec<Value>> {
    collect_windows(process_id, on_screen_only, None)
}

#[cfg(windows)]
fn collect_windows(
    process_id: Option<u32>,
    on_screen_only: bool,
    effects: Option<&mut Vec<crate::TopLevelWindowSnapshot>>,
) -> ComputerUseResult<Vec<Value>> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{EnumWindows, GetForegroundWindow};

    if let Err(error) = crate::interactive_desktop::require_desktop_observation_available() {
        return finish_inventory(vec![], Some(error.message));
    }

    let _dpi_scope = PhysicalDpiScope::enter();
    let mut context = WindowsInventoryContext {
        purpose: if effects.is_some() {
            InventoryPurpose::ApplicationEffects
        } else {
            InventoryPurpose::Discovery
        },
        effects,
        process_id,
        on_screen_only,
        foreground: unsafe { GetForegroundWindow() } as usize,
        z_index: 0,
        process_names: std::collections::HashMap::new(),
        failures: Vec::new(),
        rows: Vec::new(),
    };
    let completed = unsafe {
        EnumWindows(
            Some(enum_window),
            (&raw mut context).cast::<core::ffi::c_void>() as isize,
        )
    };
    if completed == 0 {
        context
            .failures
            .push(format!("EnumWindows: {}", std::io::Error::last_os_error()));
    }
    let failure = (!context.failures.is_empty()).then(|| context.failures.join("; "));
    finish_inventory(context.rows, failure)
}

#[cfg(windows)]
fn window_class_name(hwnd: windows_sys::Win32::Foundation::HWND) -> Option<String> {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetClassNameW;

    let mut buffer = [0_u16; 256];
    let copied = unsafe { GetClassNameW(hwnd, buffer.as_mut_ptr(), buffer.len() as i32) };
    if copied <= 0 {
        return None;
    }
    let len = (copied as usize).min(buffer.len());
    Some(String::from_utf16_lossy(&buffer[..len]))
}

#[cfg(windows)]
fn window_title(hwnd: windows_sys::Win32::Foundation::HWND) -> Result<String, String> {
    use windows_sys::Win32::Foundation::{GetLastError, SetLastError};
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowTextLengthW, GetWindowTextW};

    unsafe { SetLastError(0) };
    let length = unsafe { GetWindowTextLengthW(hwnd) }.max(0) as usize;
    if length == 0 && unsafe { GetLastError() } != 0 {
        return Err(format!(
            "GetWindowTextLengthW: {}",
            std::io::Error::last_os_error()
        ));
    }
    let mut buffer = vec![0_u16; length.saturating_add(1)];
    unsafe { SetLastError(0) };
    let copied = unsafe {
        GetWindowTextW(
            hwnd,
            buffer.as_mut_ptr(),
            buffer.len().try_into().unwrap_or(i32::MAX),
        )
    }
    .max(0) as usize;
    if copied == 0 && unsafe { GetLastError() } != 0 {
        return Err(format!(
            "GetWindowTextW: {}",
            std::io::Error::last_os_error()
        ));
    }
    buffer.truncate(copied.min(buffer.len()));
    Ok(String::from_utf16_lossy(&buffer))
}

#[cfg(windows)]
fn effect_title(hwnd: windows_sys::Win32::Foundation::HWND) -> Result<String, String> {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowTextW;
    let mut short = [0_u16; 512];
    // SAFETY: GetWindowTextW writes at most the supplied buffer length,
    // including the terminator. Fall back for long or exactly full titles.
    let copied = unsafe { GetWindowTextW(hwnd, short.as_mut_ptr(), short.len() as i32) };
    if copied < 0 || copied as usize >= short.len() - 1 {
        return window_title(hwnd);
    }
    // The diagnostic name is optional. The previous path also used an empty
    // string on lookup failure. No title is used for identity or authority.
    Ok(String::from_utf16_lossy(&short[..copied as usize]))
}

#[cfg(windows)]
fn process_name(pid: u32) -> Result<String, String> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    };

    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if process.is_null() {
        return Err(format!(
            "OpenProcess({pid}): {}",
            std::io::Error::last_os_error()
        ));
    }
    let mut buffer = vec![0_u16; 32_768];
    let mut length = buffer.len() as u32;
    let resolved =
        unsafe { QueryFullProcessImageNameW(process, 0, buffer.as_mut_ptr(), &mut length) != 0 };
    let error = (!resolved).then(std::io::Error::last_os_error);
    unsafe { CloseHandle(process) };
    if !resolved {
        return Err(format!(
            "QueryFullProcessImageNameW({pid}): {}",
            error.unwrap()
        ));
    }
    buffer.truncate(length as usize);
    let path = String::from_utf16_lossy(&buffer);
    std::path::Path::new(&path)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name: &String| !name.is_empty())
        .ok_or_else(|| format!("QueryFullProcessImageNameW({pid}): executable name unavailable"))
}

/// Discover `#32770` file dialogs owned by a bound browser window.
///
/// The dialog may run in a separate utility process, so matching uses the
/// owner HWND chain and window class rather than an exact PID. The returned
/// metadata names the filter automation id so callers can correlate it with
/// their own UIA snapshot to read the active file type before submitting a
/// path.
#[cfg(windows)]
pub fn windows_file_dialogs_for_owner(
    bound_window_id: u64,
) -> ComputerUseResult<Vec<serde_json::Value>> {
    let rows = windows_inventory(None, false)?;
    let mut dialogs = Vec::new();
    for row in rows {
        let Some(window_id) = row["window_id"].as_u64() else {
            continue;
        };
        let owners = windows_owner_chain(window_id);
        if crate::file_dialog::dialog_belongs_to_owner(&row, bound_window_id, &owners) {
            dialogs.push(crate::file_dialog::dialog_metadata(
                &row, None, // filter label is read from the UIA snapshot by the caller
            ));
        }
    }
    Ok(dialogs)
}

/// Collect the owner HWND chain of a window, stopping at the desktop root.
/// Used to associate an out-of-process `#32770` file dialog with its bound
/// browser window without requiring a matching PID.
#[cfg(windows)]
pub fn windows_owner_chain(window_id: u64) -> Vec<u64> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GW_OWNER, GetWindow, IsWindow};

    let mut current = window_id as *mut std::ffi::c_void;
    let mut owners = Vec::new();
    for _ in 0..16 {
        if current.is_null() || unsafe { IsWindow(current) } == 0 {
            break;
        }
        let owner = unsafe { GetWindow(current, GW_OWNER) };
        if owner.is_null() {
            break;
        }
        owners.push(owner as usize as u64);
        current = owner;
    }
    owners
}

#[cfg(windows)]
unsafe extern "system" fn enum_window(
    hwnd: windows_sys::Win32::Foundation::HWND,
    context: isize,
) -> i32 {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GW_OWNER, GetWindow, GetWindowRect, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
    };

    let context = unsafe { &mut *(context as *mut WindowsInventoryContext<'_>) };
    // This path is for post-action diagnostics only. Do not discard hidden
    // windows from discovery, owner-chain checks or authorization evidence.
    let effect = context.purpose == InventoryPurpose::ApplicationEffects;
    if effect && unsafe { IsWindowVisible(hwnd) } == 0 {
        return 1;
    }
    let z_index = context.z_index;
    context.z_index = context.z_index.saturating_add(1);
    let mut pid = 0_u32;
    let thread = unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    if thread == 0 || pid == 0 {
        if effect {
            // Effect snapshots require both parts of the identity. Discovery
            // still reports the partial row and metadata error below.
            return 1;
        }
        let error = format!(
            "GetWindowThreadProcessId: {}",
            std::io::Error::last_os_error()
        );
        context.rows.push(
            json!({"window_id":hwnd as usize as u64,"pid":Value::Null,"metadata_complete":false,"metadata_errors":[error],"backend":"windows-native-window-inventory"}),
        );
        return 1;
    }
    if context.process_id.is_some_and(|expected| expected != pid) {
        return 1;
    }
    let minimized = unsafe { IsIconic(hwnd) } != 0;
    let visible = unsafe { IsWindowVisible(hwnd) } != 0;
    let mut rect = RECT::default();
    let rect_ok = unsafe { GetWindowRect(hwnd, &mut rect) } != 0;
    let rect_error =
        (!rect_ok).then(|| format!("GetWindowRect: {}", std::io::Error::last_os_error()));
    let width = rect.right.saturating_sub(rect.left);
    let height = rect.bottom.saturating_sub(rect.top);
    let on_screen = visible && !minimized && width > 0 && height > 0;
    if context.on_screen_only && rect_ok && !on_screen {
        return 1;
    }
    let dimensions = rect_ok.then_some((width, height));
    let class_name = window_class_name(hwnd);
    if (effect
        && class_name.as_deref() == Some("DCC.Buddy.Overlay.v1")
        && crate::with_current_task_trusted_buddy_overlay_pid(|| {
            dcc_cua_platform_windows::verified_buddy_presenter(hwnd as usize as u64)
        }))
        || context.purpose.omit_presenter(pid, class_name.as_deref())
        || is_ghost_window(class_name.as_deref(), None, visible, minimized, dimensions)
    {
        return 1;
    }
    let title = if effect {
        effect_title(hwnd)
    } else {
        window_title(hwnd)
    };
    if is_ghost_window(
        class_name.as_deref(),
        title.as_deref().ok(),
        visible,
        minimized,
        dimensions,
    ) {
        return 1;
    }
    let app_name = context
        .process_names
        .entry(pid)
        .or_insert_with(|| process_name(pid))
        .clone();
    if let Some(effects) = context.effects.as_deref_mut() {
        if !visible || minimized {
            return 1;
        }
        effects.push(crate::TopLevelWindowSnapshot {
            pid,
            hwnd: hwnd as usize as u64,
            title: title.unwrap_or_default(),
            app_name: app_name.unwrap_or_default(),
            is_foreground: hwnd as usize == context.foreground,
        });
        return 1;
    }
    let owner_handle = unsafe { GetWindow(hwnd, GW_OWNER) };
    let errors: Vec<String> = [
        rect_error,
        title.as_ref().err().cloned(),
        app_name.as_ref().err().cloned(),
    ]
    .into_iter()
    .flatten()
    .collect();
    let dpi = unsafe { windows_sys::Win32::UI::HiDpi::GetDpiForWindow(hwnd) };
    let dpi_value = (dpi > 0).then_some(dpi);
    let dpi_scale = crate::observation_bounds::dpi_scale_from_dpi(dpi);
    context.rows.push(json!({
        "pid": pid,
        "window_id": hwnd as usize as u64,
        "class_name": class_name,
        "owner_window_id": (owner_handle.is_null()).then_some(0_u64).or_else(|| {
            let handle = owner_handle as usize as u64;
            (handle != 0).then_some(handle)
        }),
        "title": title.ok(),
        "app_name": app_name.ok(),
        "bounds": rect_ok.then(|| json!({"x":rect.left, "y":rect.top, "width":width, "height":height})),
        "bounds_coordinate_space": crate::observation_bounds::PHYSICAL_DESKTOP_COORDINATE_SPACE,
        "dpi": dpi_value,
        "dpi_scale": dpi_scale,
        "metadata_complete": errors.is_empty(),
        "metadata_errors": errors,
        "is_on_screen": (rect_ok || !visible || minimized).then_some(on_screen),
        "minimized": minimized,
        "z_index": z_index,
        "is_foreground": hwnd as usize == context.foreground,
        "backend": "windows-native-window-inventory",
    }));
    1
}

fn bounds(value: &serde_json::Map<String, Value>) -> Option<[i32; 4]> {
    Some([
        bound(&value["x"])?,
        bound(&value["y"])?,
        bound(&value["width"])?,
        bound(&value["height"])?,
    ])
}

fn bound(value: &Value) -> Option<i32> {
    let value = value.as_f64()?;
    (value.is_finite() && value >= i32::MIN as f64 && value <= i32::MAX as f64)
        .then(|| value.round() as i32)
}

/// Resolve an explicitly supplied native window without asking CUA to enumerate
/// every desktop window. This keeps exact-target operations usable when a UIA
/// provider is slow or blocked by another application.
#[cfg(windows)]
pub(crate) fn resolve_exact(
    scope: &ComputerUseTargetScope,
) -> ComputerUseResult<Option<WindowTarget>> {
    let Some(window_id) = scope.window_handle else {
        return Ok(None);
    };
    resolve_windows_target(scope, window_id)
}

#[cfg(windows)]
fn resolve_windows_target(
    scope: &ComputerUseTargetScope,
    window_id: u64,
) -> ComputerUseResult<Option<WindowTarget>> {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowRect, IsIconic, IsWindowVisible,
    };

    let _dpi_scope = PhysicalDpiScope::enter();
    let hwnd = window_id as *mut std::ffi::c_void;
    let pid = windows_window_process_id(window_id)?;
    if scope.process_id.is_some_and(|expected| expected != pid) {
        return Err(ComputerUseError::new(
            ComputerUseErrorCode::TargetUnavailable,
            "native window process identity changed",
        ));
    }

    let title = window_title(hwnd).map_err(|message| {
        ComputerUseError::new(ComputerUseErrorCode::TargetUnavailable, message)
    })?;
    if scope
        .window_title
        .as_deref()
        .is_some_and(|expected| expected != title)
    {
        return Err(ComputerUseError::new(
            ComputerUseErrorCode::TargetUnavailable,
            "native window title identity changed",
        ));
    }

    let mut rect = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut rect) } == 0 {
        return Err(ComputerUseError::new(
            ComputerUseErrorCode::TargetUnavailable,
            format!("GetWindowRect: {}", std::io::Error::last_os_error()),
        ));
    }
    let width = rect.right - rect.left;
    let height = rect.bottom - rect.top;
    if width <= 0 || height <= 0 {
        return Err(ComputerUseError::new(
            ComputerUseErrorCode::MissingWindow,
            "native window has empty bounds",
        ));
    }

    let minimized = unsafe { IsIconic(hwnd) } != 0;
    let visible = unsafe { IsWindowVisible(hwnd) } != 0;
    let foreground = unsafe { GetForegroundWindow() } == hwnd;
    Ok(Some(WindowTarget {
        pid,
        window_id,
        title,
        app_name: process_name(pid).map_err(|message| {
            ComputerUseError::new(ComputerUseErrorCode::TargetUnavailable, message)
        })?,
        bounds: [rect.left, rect.top, width, height],
        is_on_screen: visible && !minimized,
        is_minimized: minimized,
        z_index: None,
        is_foreground: foreground,
    }))
}

#[cfg(windows)]
pub(crate) fn windows_window_process_id(window_id: u64) -> ComputerUseResult<u32> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowThreadProcessId, IsWindow};

    let hwnd = window_id as *mut std::ffi::c_void;
    if hwnd.is_null() || unsafe { IsWindow(hwnd) } == 0 {
        return Err(ComputerUseError::new(
            ComputerUseErrorCode::MissingWindow,
            format!("native window {window_id} is no longer valid"),
        ));
    }
    let mut process_id = 0_u32;
    unsafe { GetWindowThreadProcessId(hwnd, &mut process_id) };
    if process_id == 0 {
        return Err(ComputerUseError::new(
            ComputerUseErrorCode::MissingWindow,
            format!("native window {window_id} has no owning process"),
        ));
    }
    Ok(process_id)
}

/// Detect a visible same-process owned window that has taken foreground input
/// from the exact granted HWND (for example a native or Qt modal file dialog).
///
/// This is intentionally detection-only. Following the returned HWND without
/// a new exact-window grant would silently widen the action scope.
#[cfg(windows)]
pub(crate) fn windows_foreground_owned_takeover(
    target: &WindowTarget,
) -> ComputerUseResult<Option<WindowTarget>> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GW_OWNER, GetForegroundWindow, GetWindow, GetWindowThreadProcessId,
    };

    let foreground = unsafe { GetForegroundWindow() };
    let target_hwnd = target.window_id as *mut std::ffi::c_void;
    if foreground.is_null() || foreground == target_hwnd {
        return Ok(None);
    }

    let mut foreground_pid = 0_u32;
    unsafe { GetWindowThreadProcessId(foreground, &mut foreground_pid) };
    if foreground_pid != target.pid {
        return Ok(None);
    }

    let mut owner = foreground;
    let mut owned_by_target = false;
    for _ in 0..16 {
        owner = unsafe { GetWindow(owner, GW_OWNER) };
        if owner.is_null() {
            break;
        }
        if owner == target_hwnd {
            owned_by_target = true;
            break;
        }
    }
    if !owned_by_target {
        return Ok(None);
    }

    resolve_windows_target(
        &ComputerUseTargetScope {
            process_id: Some(target.pid),
            window_handle: Some(foreground as usize as u64),
            window_title: None,
        },
        foreground as usize as u64,
    )
}
