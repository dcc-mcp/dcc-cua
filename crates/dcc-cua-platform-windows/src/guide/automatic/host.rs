use super::{
    ExactWindowNativeState, Probe, Reason, hints,
    trust::{Installation, Kind},
};
use crate::{ExactWindowPixelInstanceEvidence, visible_capture::*};
use windows_sys::Win32::{
    Foundation::{HWND as Raw, LPARAM, RECT as Rect},
    UI::WindowsAndMessaging::*,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Host {
    pub pid: u32,
    pub hwnd: u64,
    pub kind: Kind,
    pub frame: [i32; 4],
    instance: ExactWindowPixelInstanceEvidence,
}

impl Host {
    pub fn main(state: ExactWindowNativeState) -> Option<Self> {
        Some(Self {
            pid: state.process_id,
            hwnd: state.window_handle,
            kind: Kind::Native,
            frame: state.visible_bounds?,
            instance: state.instance,
        })
    }
    /// A direct same-process child gets its own immutable generation and
    /// client frame. Cross-process hosts still use the separate signer path.
    pub fn panel(
        state: ExactWindowNativeState,
        hwnd: u64,
    ) -> Option<(Self, crate::drawn_panel::PanelFrame)> {
        let raw = usize::try_from(hwnd).ok()? as Raw;
        let main = state.window_handle as Raw;
        if hwnd == 0 || main.is_null() || state.window_handle == hwnd {
            return None;
        }
        let instance = exact_window_instance_evidence(state.process_id, hwnd).ok()?;
        if instance.process_creation_time_100ns != state.instance.process_creation_time_100ns
            || instance.owner_window_handle != 0
        {
            return None;
        }
        let frame = rect(raw)?;
        let host = Self {
            pid: state.process_id,
            hwnd,
            frame,
            kind: Kind::DrawnPanel,
            instance,
        };
        if !host.live(state) {
            return None;
        }
        let client = host.client()?;
        if !hints::contains(state.visible_bounds?, client) {
            return None;
        }
        Some((
            host,
            crate::drawn_panel::PanelFrame {
                process: state.process_id,
                process_birth: instance.process_creation_time_100ns,
                thread: instance.window_thread_id,
                class_hash: instance.window_class_hash,
                root: state.window_handle,
                window: hwnd,
                dpi: state.dpi,
                outer: frame,
                client,
            },
        ))
    }
    fn client(self) -> Option<[i32; 4]> {
        use windows_sys::Win32::{Foundation::POINT, Graphics::Gdi::ClientToScreen};
        let hwnd = usize::try_from(self.hwnd).ok()? as Raw;
        let mut r = Rect::default();
        let mut left_top = POINT::default();
        // SAFETY: query only the checked child, never a desktop handle.
        if hwnd.is_null()
            || unsafe { GetClientRect(hwnd, &mut r) } == 0
            || unsafe { ClientToScreen(hwnd, &mut left_top) } == 0
        {
            return None;
        }
        Some([left_top.x, left_top.y, r.right, r.bottom])
    }
    pub fn drawing_client(self) -> Option<[i32; 4]> {
        if self.kind == Kind::DrawnPanel {
            self.client()
        } else {
            None
        }
    }
    pub fn child(self) -> Option<(u32, u64)> {
        (self.kind != Kind::Native).then_some((self.pid, self.hwnd))
    }
    pub fn live(self, state: ExactWindowNativeState) -> bool {
        if self.kind == Kind::Native {
            return Self::main(state) == Some(self);
        }
        let hwnd = self.hwnd as Raw;
        let root = state.window_handle as Raw;
        unsafe {
            IsChild(root, hwnd) != 0
                && (self.kind != Kind::DrawnPanel
                    || (self.pid == state.process_id
                        && GetParent(hwnd) == root
                        && GetWindowLongPtrW(hwnd, GWL_STYLE) as u32 & WS_CHILD != 0
                        && GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32
                            & (WS_EX_LAYERED | WS_EX_TRANSPARENT)
                            == 0))
                && GetAncestor(hwnd, GA_ROOT) == root
                && IsWindowVisible(hwnd) != 0
                && rect(hwnd) == Some(self.frame)
                && exact_window_instance_evidence(self.pid, self.hwnd).ok() == Some(self.instance)
        }
    }
    pub fn owns_point(self, state: ExactWindowNativeState, point: (i32, i32)) -> bool {
        let Some(hwnd) = usize::try_from(self.hwnd).ok().map(|h| h as Raw) else {
            return false;
        };
        if hwnd.is_null() || !self.live(state) {
            return false;
        }
        unsafe {
            let hit = WindowFromPoint(windows_sys::Win32::Foundation::POINT {
                x: point.0,
                y: point.1,
            });
            let mut pid = 0;
            !hit.is_null()
                && (hit == hwnd || (self.kind != Kind::DrawnPanel && IsChild(hwnd, hit) != 0))
                && GetWindowThreadProcessId(hit, &mut pid) != 0
                && pid == self.pid
                && GetAncestor(hit, GA_ROOT) == state.window_handle as Raw
        }
    }
}

pub(super) fn rect(hwnd: Raw) -> Option<[i32; 4]> {
    let mut r = Rect::default();
    if unsafe { GetWindowRect(hwnd, &mut r) } == 0 {
        return None;
    }
    Some([
        r.left,
        r.top,
        r.right.checked_sub(r.left)?,
        r.bottom.checked_sub(r.top)?,
    ])
}

struct Scan<'a> {
    state: ExactWindowNativeState,
    allowed: [i32; 4],
    visits: u16,
    valid: bool,
    candidates: Vec<(u32, u64, [i32; 4])>,
    report: &'a mut Probe,
}
unsafe extern "system" fn collect(hwnd: Raw, param: LPARAM) -> i32 {
    // Synchronous metadata on descendants of one prevalidated non-null root.
    let s = unsafe { &mut *(param as *mut Scan) };
    let root = s.state.window_handle as Raw;
    let mut pid = 0;
    if s.visits >= 512
        || unsafe { IsChild(root, hwnd) } == 0
        || unsafe { GetWindowThreadProcessId(hwnd, &mut pid) } == 0
        || pid == 0
    {
        s.valid = false;
        return 0;
    }
    s.visits += 1;
    let same = pid == s.state.process_id;
    s.report.has_same_process_child |= same;
    s.report.has_other_process_child |= !same;
    if unsafe { IsWindowVisible(hwnd) } == 0 {
        return 1;
    }
    s.report.visible_foreign |= !same;
    s.report.same_process_visible |= same;
    let Some(r) = rect(hwnd) else {
        s.valid = false;
        return 0;
    };
    s.report.native_overlap |= crate::occlusion::intersection(s.allowed, r).is_some();
    if same {
        let [left, _, w, h] = s.state.visible_bounds.unwrap_or_default();
        s.report.same_process_rail |= r[0] >= left
            && r[0].saturating_sub(left) <= w / 16
            && r[2] > 0
            && r[2] <= w / 4
            && r[3] >= h / 3;
        if crate::occlusion::intersection(s.allowed, r).is_some_and(|v| v[2] >= 128 && v[3] >= 96) {
            s.report.same_process_multiple_panels |= s.report.same_process_panel;
            s.report.same_process_panel = true;
            s.report.panel = Some((hwnd as usize as u64, r));
        }
        return 1;
    }
    let Some([_, _, width, height]) = crate::occlusion::intersection(s.allowed, r) else {
        return 1;
    };
    s.report.foreign_intersects = true;
    if width < 128 || height < 96 {
        return 1;
    }
    s.report.foreign_sized = true;
    let mut parent = 0;
    let outer = unsafe { GetParent(hwnd) };
    unsafe { GetWindowThreadProcessId(outer, &mut parent) };
    s.report.foreign_nested |= outer != root;
    if parent != s.state.process_id {
        return 1;
    }
    s.report.foreign_parent_is_root_process = true;
    if s.candidates.len() >= 8 {
        s.valid = false;
        return 0;
    }
    s.candidates.push((pid, hwnd as usize as u64, r));
    1
}

pub(super) fn discover(
    state: ExactWindowNativeState,
    allowed: [i32; 4],
    probe: &mut Probe,
    active: &dyn Fn() -> bool,
) -> Result<Vec<Host>, Reason> {
    let main = Host::main(state).ok_or(Reason::Target)?;
    let root = state.window_handle as Raw;
    if root.is_null() || !active() {
        return Err(Reason::Target);
    }
    let mut scan = Scan {
        state,
        allowed,
        visits: 0,
        valid: true,
        candidates: vec![],
        report: probe,
    };
    unsafe {
        EnumChildWindows(root, Some(collect), std::ptr::from_mut(&mut scan) as LPARAM);
    }
    if !scan.valid {
        return Err(Reason::Host);
    }
    let installation =
        Installation::open(state.process_id, state.instance.process_creation_time_100ns)
            .ok_or(Reason::Installation)?;
    scan.report.known_layout = installation.known_layout();
    let mut hosts = vec![main];
    for (pid, hwnd, frame) in scan.candidates {
        if !active() {
            return Err(Reason::Target);
        }
        let Ok(instance) = exact_window_instance_evidence(pid, hwnd) else {
            continue;
        };
        let mut candidate = Probe::default();
        let kind = installation.child(pid, instance.process_creation_time_100ns, &mut candidate);
        scan.report.record_child(&candidate);
        let Some(kind) = kind else {
            continue;
        };
        let host = Host {
            pid,
            hwnd,
            kind,
            frame,
            instance,
        };
        if !host.live(state) {
            continue;
        }
        match kind {
            Kind::Compatible => scan.report.compatible_web = true,
            Kind::Updated => scan.report.updated_web = true,
            Kind::Flutter => scan.report.flutter = true,
            Kind::Native | Kind::DrawnPanel => continue,
        }
        hosts.push(host);
    }
    Ok(hosts)
}

pub(super) fn cue(
    state: ExactWindowNativeState,
    owner: (u32, u64),
    cue: u64,
    tile: [i32; 4],
) -> bool {
    let hwnd = cue as Raw;
    if hwnd.is_null() || cue == state.window_handle || owner.0 == state.process_id {
        return false;
    }
    let Ok(evidence) = exact_window_instance_evidence(owner.0, cue) else {
        return false;
    };
    if evidence.process_creation_time_100ns != owner.1
        || evidence.owner_window_handle != state.window_handle
    {
        return false;
    }
    if !super::presenter_live(owner) {
        return false;
    }
    let Some(frame) = rect(hwnd) else {
        return false;
    };
    if !cue_geometry(
        state.visible_bounds.unwrap_or_default(),
        tile,
        frame,
        state.dpi,
    ) {
        return false;
    }
    unsafe {
        if IsWindowVisible(hwnd) == 0
            || IsIconic(hwnd) != 0
            || GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_NOACTIVATE == 0
            || GetForegroundWindow() != state.window_handle as Raw
        {
            return false;
        }
    }
    exact_window_point_evidence(
        owner.0,
        cue,
        (frame[0] + frame[2] / 2, frame[1] + frame[3] / 2),
    )
    .is_ok_and(|p| p.visible && p.hit_process_id == Some(owner.0) && p.redacted_regions.is_empty())
}

pub(super) fn cue_geometry(window: [i32; 4], tile: [i32; 4], frame: [i32; 4], dpi: u32) -> bool {
    if !hints::contains(window, tile)
        || !hints::contains(window, frame)
        || crate::occlusion::intersection(tile, frame).is_some()
    {
        return false;
    }
    let [x, y, w, h] = frame.map(i64::from);
    let [tx, ty, tw, th] = tile.map(i64::from);
    let pad = i64::from(dpi);
    w * 96 >= 120 * pad
        && h * 96 >= 44 * pad
        && w * 96 <= 700 * pad
        && h * 96 <= 400 * pad
        && x <= tx + tw + pad
        && x + w + pad >= tx
        && y <= ty + th + pad
        && y + h + pad >= ty
}
