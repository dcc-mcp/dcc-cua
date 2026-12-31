//! Additional input proof for layered, mouse-transparent overlays. The shared
//! root check never establishes a pointer recipient or desktop pixel ownership.
use super::{
    CompositedRoots, ExactWindowPixelEvidence, ExactWindowPointEvidence, VisibleWindowCaptureReason,
};
use windows_sys::Win32::{
    Foundation::{HWND, POINT},
    UI::WindowsAndMessaging::{
        GA_ROOT, GUITHREADINFO, GWL_EXSTYLE, GWL_STYLE, GetAncestor, GetForegroundWindow,
        GetGUIThreadInfo, GetLayeredWindowAttributes, GetWindowDisplayAffinity, GetWindowLongPtrW,
        GetWindowThreadProcessId, IsChild, IsWindow, IsWindowVisible, LWA_ALPHA, WDA_NONE,
        WS_DISABLED, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOPMOST,
        WS_EX_TRANSPARENT, WindowFromPoint,
    },
};

mod composition;
mod webview;

const PASS_THROUGH: u32 = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE;
const TOPMOST_PASS_THROUGH: u32 = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST;

fn covers(rect: [i32; 4], (x, y): (i32, i32)) -> bool {
    crate::occlusion::point_visible((x, y), rect, &[])
}

fn rects_overlap(a: [i32; 4], b: [i32; 4]) -> bool {
    let a_right = i64::from(a[0]) + i64::from(a[2]);
    let a_bottom = i64::from(a[1]) + i64::from(a[3]);
    let b_right = i64::from(b[0]) + i64::from(b[2]);
    let b_bottom = i64::from(b[1]) + i64::from(b[3]);
    i64::from(a[0]) < b_right
        && a_right > i64::from(b[0])
        && i64::from(a[1]) < b_bottom
        && a_bottom > i64::from(b[1])
}

/// Passive click-through overlay style proof:
/// - Always requires BOTH `WS_EX_LAYERED` and `WS_EX_TRANSPARENT` (so Win32
///   hit-testing passes pointer input straight through).
/// - Accepts either:
///   1. Standard non-activating pass-through overlay (`WS_EX_NOACTIVATE`,
///      enabled), e.g., `DccPointerPatch` pass-through mode; or
///   2. Disabled topmost transparent system/companion overlay (`WS_DISABLED`
///      and `WS_EX_TOPMOST`), e.g., closed NVIDIA GeForce Overlay so it cannot
///      take focus or activation.
///
/// Enabled topmost windows without `WS_EX_NOACTIVATE`, plain disabled
/// non-topmost windows, and interactive overlays lacking `WS_EX_TRANSPARENT`
/// remain strictly rejected.
fn passive_style(style: u32, extended: u32) -> bool {
    if style == 0 {
        return false;
    }
    // Some system overlays, including the closed NVIDIA overlay surface, are
    // disabled topmost windows. They cannot activate or receive input, while
    // WS_EX_TRANSPARENT keeps the hit-test routed to the window underneath.
    if style & WS_DISABLED != 0 && extended & TOPMOST_PASS_THROUGH == TOPMOST_PASS_THROUGH {
        return true;
    }
    style & WS_DISABLED == 0 && extended & PASS_THROUGH == PASS_THROUGH
}

/// Require a complete traversal to the owner and independent evidence for
/// every root covering the physical point, even underneath another overlay.
fn all_pass_through(
    target: u64,
    point: (i32, i32),
    roots: &CompositedRoots,
    mut inspect: impl FnMut(u64) -> bool,
) -> bool {
    let mut found = false;
    for &(id, bounds, visible) in roots {
        if id == target {
            return found && visible && covers(bounds, point);
        }
        if visible && covers(bounds, point) {
            if !inspect(id) {
                return false;
            }
            found = true;
        }
    }
    false
}

/// Require a complete traversal to the target and passive click-through proof
/// for EVERY visible root overlapping ANY pixel of `target_bounds`.
fn all_overlapping_pass_through(
    target: u64,
    target_bounds: [i32; 4],
    roots: &CompositedRoots,
    mut inspect: impl FnMut(u64) -> bool,
) -> bool {
    let mut found = false;
    for &(id, bounds, visible) in roots {
        if id == target {
            return found && visible;
        }
        if visible && rects_overlap(bounds, target_bounds) {
            if !inspect(id) {
                return false;
            }
            found = true;
        }
    }
    false
}

fn require_transparent_layer(
    attributes: Option<(u32, u8)>,
    affinity: Option<u32>,
) -> Result<(), &'static str> {
    // An unset alpha output can be zero even for an opaque color-keyed window.
    // Per-pixel UpdateLayeredWindow content cannot be proven here.
    match attributes {
        Some((LWA_ALPHA, 0)) => {}
        Some((LWA_ALPHA, _)) => return Err("An overlapping layer has nonzero opacity."),
        _ => return Err("Whole-window alpha is unavailable for an overlapping layer."),
    }
    if affinity != Some(WDA_NONE) {
        return Err("An overlapping layer has restricted or unknown display affinity.");
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Proof {
    WindowPixels,
    InputRoute,
    Pointer,
}

fn require_layer(
    proof: Proof,
    style: u32,
    extended: u32,
    attributes: Option<(u32, u8)>,
    affinity: Option<u32>,
) -> Result<(), &'static str> {
    if !passive_style(style, extended) {
        return Err("An overlapping root lacks stable, nonactivating mouse pass-through.");
    }
    // A disabled desktop overlay can return success with flags=0, alpha=0.
    // The zero byte is NOT an opacity measurement without LWA_ALPHA. Windows
    // routes mouse input through a layered WS_EX_TRANSPARENT surface regardless
    // of its shape. Only a live recipient check may use that fact. Keep failed
    // queries, color keys, protection and all capture decisions fail-closed.
    if matches!(proof, Proof::InputRoute | Proof::Pointer)
        && style & WS_DISABLED != 0
        && extended & TOPMOST_PASS_THROUGH == TOPMOST_PASS_THROUGH
        && attributes == Some((0, 0))
        && affinity == Some(WDA_NONE)
    {
        return Ok(());
    }
    require_transparent_layer(attributes, affinity)
}

pub(super) fn passive_root(handle: u64, target_pid: u32) -> Result<(u32, u32), &'static str> {
    inspect_root(handle, target_pid, Proof::WindowPixels).map(|root| (root.pid, root.thread))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Layer {
    Passive,
    NeedsPixelComparison,
}

fn classify_layer(
    proof: Proof,
    style: u32,
    extended: u32,
    attributes: Option<(u32, u8)>,
    affinity: Option<u32>,
) -> Result<Layer, &'static str> {
    // A visual tree can use a fully opaque global multiplier while painting
    // nothing at the pointer. Its styles establish only mouse transparency.
    const REQUIRED: u32 = PASS_THROUGH | WS_EX_TOPMOST | WS_EX_NOREDIRECTIONBITMAP;
    if proof == Proof::Pointer
        && style != 0
        && style & WS_DISABLED == 0
        && extended & REQUIRED == REQUIRED
        && attributes == Some((LWA_ALPHA, 255))
        && affinity == Some(WDA_NONE)
    {
        return Ok(Layer::NeedsPixelComparison);
    }
    require_layer(proof, style, extended, attributes, affinity).map(|()| Layer::Passive)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Root {
    pid: u32,
    thread: u32,
    style: u32,
    extended: u32,
    layer: Layer,
}

fn inspect_root(handle: u64, target_pid: u32, proof: Proof) -> Result<Root, &'static str> {
    let hwnd = handle as usize as HWND;
    let mut pid = 0;
    unsafe {
        let thread = GetWindowThreadProcessId(hwnd, &mut pid);
        if thread == 0
            || pid == 0
            || pid == target_pid
            || IsWindowVisible(hwnd) == 0
            || GetAncestor(hwnd, GA_ROOT) != hwnd
        {
            return Err("An overlapping root lacks a stable foreign window identity.");
        }
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
        let extended = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        let (mut flags, mut alpha, mut affinity) = (0, u8::MAX, u32::MAX);
        let attributes =
            GetLayeredWindowAttributes(hwnd, std::ptr::null_mut(), &mut alpha, &mut flags);
        let affinity_value =
            (GetWindowDisplayAffinity(hwnd, &mut affinity) != 0).then_some(affinity);
        let layer = classify_layer(
            proof,
            style,
            extended,
            (attributes != 0).then_some((flags, alpha)),
            affinity_value,
        )?;
        let mut gui = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        // An inactive GUI thread can retain its own active and focus HWND.
        // Only the foreground queue below identifies the live recipient.
        if GetGUIThreadInfo(thread, &mut gui) == 0
            || !gui.hwndCapture.is_null()
            || !gui.hwndMenuOwner.is_null()
            || !gui.hwndMoveSize.is_null()
            || GetForegroundWindow() == hwnd
        {
            return Err("An overlapping root has active or unverified mouse, menu or focus state.");
        }
        let mut current_pid = 0;
        if IsWindow(hwnd) == 0
            || IsWindowVisible(hwnd) == 0
            || GetWindowLongPtrW(hwnd, GWL_STYLE) as u32 != style
            || GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 != extended
            || GetWindowThreadProcessId(hwnd, &mut current_pid) != thread
            || current_pid != pid
            || GetAncestor(hwnd, GA_ROOT) != hwnd
        {
            return Err("An overlapping root changed during validation.");
        }
        Ok(Root {
            pid,
            thread,
            style,
            extended,
            layer,
        })
    }
}

fn recipient_is_bound_window(
    process_id: u32,
    window: u64,
    hit: Option<u64>,
    hit_pid: Option<u32>,
    root: Option<u64>,
    child_or_self: bool,
) -> bool {
    child_or_self
        && hit.is_some_and(|h| h != 0)
        && hit_pid == Some(process_id)
        && root == Some(window)
}

unsafe fn foreground_queue_belongs_to_target(target_pid: u32, hwnd: HWND) -> Option<GUITHREADINFO> {
    let mut gui = GUITHREADINFO {
        cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        if GetGUIThreadInfo(0, &mut gui) == 0
            || gui.hwndActive != hwnd
            || GetForegroundWindow() != hwnd
            || !gui.hwndMenuOwner.is_null()
            || !gui.hwndMoveSize.is_null()
        {
            return None;
        }
        for recipient in [gui.hwndCapture, gui.hwndFocus] {
            if recipient.is_null() {
                continue;
            }
            let mut pid = 0;
            if GetWindowThreadProcessId(recipient, &mut pid) == 0
                || pid != target_pid
                || (recipient != hwnd && IsChild(hwnd, recipient) == 0)
            {
                return None;
            }
        }
    }
    Some(gui)
}

const COMPOSITION_CACHE_TTL: std::time::Duration = std::time::Duration::from_secs(2);

#[derive(Clone, PartialEq, Eq)]
struct VerifiedComposition {
    target_hwnd: u64,
    target_instance: crate::visible_capture::ExactWindowPixelInstanceEvidence,
    target_visible_bounds: [i32; 4],
    covering_roots: Vec<(u64, [i32; 4])>,
    verified_points: Vec<(i32, i32)>,
    verified_at: std::time::Instant,
}

impl VerifiedComposition {
    fn matches(
        &self,
        target: &ExactWindowPixelEvidence,
        point: (i32, i32),
        covering_roots: &[(u64, [i32; 4])],
        now: std::time::Instant,
    ) -> bool {
        now.saturating_duration_since(self.verified_at) <= COMPOSITION_CACHE_TTL
            && self.target_hwnd == target.window_handle
            && self.target_instance == target.instance
            && self.target_visible_bounds == target.visible_bounds
            && self.covering_roots.as_slice() == covering_roots
            && self.verified_points.contains(&point)
    }
}

fn covering_roots_above(
    target_hwnd: u64,
    target_bounds: [i32; 4],
    roots: &CompositedRoots,
) -> Vec<(u64, [i32; 4])> {
    let mut covering = Vec::new();
    for &(id, bounds, visible) in roots {
        if id == target_hwnd {
            break;
        }
        if visible && rects_overlap(bounds, target_bounds) {
            covering.push((id, bounds));
        }
    }
    covering
}

fn capture_matches_target_tree(capture: HWND, current: HWND, target_root: HWND) -> bool {
    capture.is_null() || capture == current || capture == target_root
}

/// Per input transaction. Retain the live browser identity, a reusable
/// graphics device, and a transaction-scoped passive-overlay composition proof
/// keyed to the exact covering root stack and preflighted points.
#[derive(Default)]
pub(crate) struct PointerContext {
    browser: Option<webview::BrowserChild>,
    device: Option<crate::SnapshotDevice>,
    verified_composition: Option<VerifiedComposition>,
}

impl PointerContext {
    pub(super) fn route<'a>(&'a mut self, points: &'a [(i32, i32)]) -> Route<'a> {
        Route {
            context: self,
            points,
            compared: false,
        }
    }
}

pub(super) struct Route<'a> {
    context: &'a mut PointerContext,
    points: &'a [(i32, i32)],
    compared: bool,
}

impl Route<'_> {
    pub(super) fn same_recipient(
        &self,
        target: &ExactWindowPixelEvidence,
        hit: &ExactWindowPointEvidence,
    ) -> bool {
        self.context.browser.as_ref().is_none_or(|bound| {
            hit.hit_is_target_or_child
                && hit.hit_root_window_handle == Some(target.window_handle)
                && bound.matches(
                    target.window_handle,
                    hit.hit_window_handle.unwrap_or(0),
                    hit.hit_process_id.unwrap_or(0),
                )
        })
    }

    fn recipient(
        &mut self,
        target: &ExactWindowPixelEvidence,
        hit: &ExactWindowPointEvidence,
    ) -> bool {
        if self.context.browser.is_some() {
            return self.same_recipient(target, hit);
        }
        if recipient_is_bound_window(
            target.process_id,
            target.window_handle,
            hit.hit_window_handle,
            hit.hit_process_id,
            hit.hit_root_window_handle,
            hit.hit_is_target_or_child,
        ) {
            return true;
        }
        if !hit.hit_is_target_or_child || hit.hit_root_window_handle != Some(target.window_handle) {
            return false;
        }
        self.context.browser = webview::BrowserChild::bind(
            target,
            hit.hit_window_handle.unwrap_or(0),
            hit.hit_process_id.unwrap_or(0),
        );
        self.context.browser.is_some()
    }

    pub(super) fn confirmed(
        &mut self,
        target: &ExactWindowPixelEvidence,
        hit: &ExactWindowPointEvidence,
        point: (i32, i32),
        roots: &CompositedRoots,
    ) -> Result<(), &'static str> {
        if !target
            .visibility_failure
            .is_some_and(|failure| failure.reason == VisibleWindowCaptureReason::RootOverlap)
            || !self.recipient(target, hit)
        {
            return Err("The physical hit does not identify the exact target or its own child.");
        }
        let mut refusal = "The complete covering window stack could not be verified.";
        let mut compare = false;
        if !all_pass_through(target.window_handle, point, roots, |id| match inspect_root(
            id,
            target.process_id,
            Proof::Pointer,
        ) {
            Ok(root) => {
                compare |= root.layer == Layer::NeedsPixelComparison;
                true
            }
            Err(reason) => {
                refusal = reason;
                false
            }
        }) {
            return Err(refusal);
        }
        if compare && !self.compared {
            let now = std::time::Instant::now();
            let covering = covering_roots_above(target.window_handle, target.visible_bounds, roots);
            let cached = self
                .context
                .verified_composition
                .as_ref()
                .is_some_and(|proof| proof.matches(target, point, &covering, now));
            if !cached {
                composition::verify(target, roots, self.points, &mut self.context.device)?;
                self.context.verified_composition = Some(VerifiedComposition {
                    target_hwnd: target.window_handle,
                    target_instance: target.instance,
                    target_visible_bounds: target.visible_bounds,
                    covering_roots: covering,
                    verified_points: self.points.to_vec(),
                    verified_at: now,
                });
            }
            self.compared = true;
        }
        let hwnd = target.window_handle as usize as HWND;
        let mut gui = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        unsafe {
            if GetGUIThreadInfo(0, &mut gui) == 0
                || gui.hwndActive != hwnd
                || GetForegroundWindow() != hwnd
                || !gui.hwndMenuOwner.is_null()
                || !gui.hwndMoveSize.is_null()
            {
                return Err("The active foreground window or menu state could not be verified.");
            }
            for recipient in [gui.hwndCapture, gui.hwndFocus] {
                if recipient.is_null() {
                    continue;
                }
                let mut pid = 0;
                if GetWindowThreadProcessId(recipient, &mut pid) == 0
                    || (pid != target.process_id
                        && !self.context.browser.as_ref().is_some_and(|browser| {
                            browser.matches(target.window_handle, recipient as usize as u64, pid)
                        }))
                    || (recipient != hwnd && IsChild(hwnd, recipient) == 0)
                {
                    return Err("Focus or mouse capture is outside the bound target.");
                }
            }
            // A transient panel may have become interactive during inspection.
            let current = WindowFromPoint(POINT {
                x: point.0,
                y: point.1,
            });
            let mut pid = 0;
            (!current.is_null()
                && capture_matches_target_tree(gui.hwndCapture, current, hwnd)
                && Some(current as usize as u64) == hit.hit_window_handle
                && GetWindowThreadProcessId(current, &mut pid) != 0
                && Some(pid) == hit.hit_process_id
                && self.same_recipient(target, hit)
                && GetAncestor(current, GA_ROOT) == hwnd
                && (current == hwnd || IsChild(hwnd, current) != 0))
                .then_some(())
                .ok_or("The pointer recipient or mouse capture changed during validation.")
        }
    }
}

/// Confirm foreground keyboard delivery when every root overlapping the target
/// is proven to be a foreign passive click-through overlay and the live Win32
/// foreground/focus queue belongs strictly to the bound target window.
pub(super) fn confirmed_keyboard(
    target: &ExactWindowPixelEvidence,
    roots: &CompositedRoots,
) -> bool {
    if !target
        .visibility_failure
        .is_some_and(|failure| failure.reason == VisibleWindowCaptureReason::RootOverlap)
        || !all_overlapping_pass_through(target.window_handle, target.visible_bounds, roots, |id| {
            inspect_root(id, target.process_id, Proof::InputRoute).is_ok()
        })
    {
        return false;
    }
    let hwnd = target.window_handle as usize as HWND;
    unsafe { foreground_queue_belongs_to_target(target.process_id, hwnd).is_some() }
}

#[cfg(test)]
mod tests;
