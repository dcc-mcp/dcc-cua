//! A Qt class and tool-window styles only identify candidates. Even a single
//! pixel must stay in the occlusion map unless Windows proves it cannot paint.
use super::{
    ExactWindowPixelInstanceEvidence, RootGeometrySample, exact_window_instance_evidence,
    physical_root_bounds, read_root_geometry_sample, rect_edges,
};
use windows::Win32::{
    Foundation::{HWND, RECT},
    Graphics::Gdi::{GDI_REGION_TYPE, GetWindowRgnBox, NULLREGION},
    UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetClassNameW, GetForegroundWindow, GetLayeredWindowAttributes,
        GetWindowDisplayAffinity, GetWindowLongPtrW, GetWindowThreadProcessId, LWA_ALPHA, WDA_NONE,
        WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    },
};

fn is_qt_tool(class: &str, style: u32) -> bool {
    const REQUIRED: u32 = WS_EX_TOOLWINDOW.0 | WS_EX_TOPMOST.0;
    let Some(version) = class
        .strip_prefix("Qt")
        .and_then(|name| name.strip_suffix("QWindowToolSaveBits"))
    else {
        return false;
    };
    style & REQUIRED == REQUIRED
        && version.len() <= 5
        && version.starts_with(['5', '6'])
        && version.bytes().all(|byte| byte.is_ascii_digit())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EmptySurface {
    EmptyRegion,
    ZeroAlpha,
}

fn empty_surface(
    region: GDI_REGION_TYPE,
    style: u32,
    read_layer: impl FnOnce() -> Option<(u32, u8, u32)>,
) -> Option<EmptySurface> {
    // A missing region or a failed query returns ERROR, not NULLREGION.
    if region == NULLREGION {
        return Some(EmptySurface::EmptyRegion);
    }
    if style & WS_EX_LAYERED.0 == 0 {
        return None;
    }
    let (flags, alpha, affinity) = read_layer()?;
    (flags == LWA_ALPHA.0 && alpha == 0 && affinity == WDA_NONE.0)
        .then_some(EmptySurface::ZeroAlpha)
}

fn read_layer(window: HWND) -> Option<(u32, u8, u32)> {
    let (mut alpha, mut flags, mut affinity) = (u8::MAX, Default::default(), u32::MAX);
    unsafe {
        GetLayeredWindowAttributes(window, None, Some(&mut alpha), Some(&mut flags)).ok()?;
        GetWindowDisplayAffinity(window, &mut affinity).ok()?;
    }
    Some((flags.0, alpha, affinity))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Sample {
    target_pid: u32,
    target: ExactWindowPixelInstanceEvidence,
    root: RootGeometrySample,
    style: u32,
    surface: EmptySurface,
}

fn read_sample(window: HWND, target: u64) -> Option<Sample> {
    // Reject other processes before inspecting any class or surface metadata.
    let target_hwnd = HWND(target as usize as *mut _);
    let (mut target_pid, mut pid) = (0, 0);
    let thread = unsafe { GetWindowThreadProcessId(target_hwnd, Some(&mut target_pid)) };
    if thread == 0
        || target_pid == 0
        || unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) } != thread
        || pid != target_pid
    {
        return None;
    }
    let mut class = [0_u16; 64];
    let len = usize::try_from(unsafe { GetClassNameW(window, &mut class) }).ok()?;
    if len == 0 || len >= class.len() - 1 {
        return None;
    }
    let style = unsafe { GetWindowLongPtrW(window, GWL_EXSTYLE) } as u32;
    if !is_qt_tool(&String::from_utf16(&class[..len]).ok()?, style) {
        return None;
    }
    let foreground = unsafe { GetForegroundWindow() };
    if foreground.0.is_null() || foreground == window {
        return None;
    }
    let region = unsafe { GetWindowRgnBox(window, &mut RECT::default()) };
    let surface = empty_surface(region, style, || read_layer(window))?;
    Some(Sample {
        target_pid,
        target: exact_window_instance_evidence(target_pid, target).ok()?,
        root: read_root_geometry_sample(window)?,
        style,
        surface,
    })
}

pub(super) fn verified_empty(window: HWND, target: u64, physical: RECT) -> bool {
    stable_empty(window.0 as usize as u64, target, physical, || {
        read_sample(window, target)
    })
}

fn stable_empty(
    handle: u64,
    target: u64,
    physical: RECT,
    mut sample: impl FnMut() -> Option<Sample>,
) -> bool {
    if target == 0
        || handle == 0
        || handle == target
        || !matches!(physical_root_bounds(physical), Some([_, _, 1, 1]))
    {
        return false;
    }
    let Some(first) = sample() else {
        return false;
    };
    let root = first.root;
    first.target_pid != 0
        && root.process_id == first.target_pid
        && first.target.process_creation_time_100ns != 0
        && root.instance.process_creation_time_100ns == first.target.process_creation_time_100ns
        && first.target.window_thread_id != 0
        && root.instance.window_thread_id == first.target.window_thread_id
        && root.instance.owner_window_handle == target
        && root.visible
        && root.cloaked == 0
        && root.dwm_edges == rect_edges(physical)
        && root.win32_edges == root.dwm_edges
        && sample() == Some(first)
}

#[cfg(test)]
mod tests;
