//! Non-blocking `dcc-buddy-client` lifecycle, capture-yield, and interaction hooks.
//!
//! When no `dcc-buddy-daemon` is connected (`!buddy.is_connected()`), every
//! helper reduces to an inline atomic load (`< 2 ns`) with zero heap allocation
//! and zero blocking I/O.

use std::time::Duration;

use dcc_buddy_client::BuddyClient;
use dcc_buddy_protocol::{
    BuddyEvent, BuddyRole, BuddyStatus, DEFAULT_QUERY_TIMEOUT_MS, InteractionKind,
    InteractionPhase, OravPhase, ScreenPoint, ScreenRect, TargetRef,
};
use dcc_cua_browser::{BrowserClickRequest, BrowserPointerRequest};
use dcc_cua_core::ComputerUseAction;
use serde_json::Value;

use crate::{HostSession, TaskObservationMode};

pub(crate) fn target_ref_from_window(pid: u32, hwnd: u64, target: Option<&Value>) -> TargetRef {
    let app = target
        .and_then(|value| value.get("app_name").and_then(Value::as_str))
        .filter(|value| !value.trim().is_empty())
        .map(str::to_owned);
    let label = target
        .and_then(|value| value.get("title").and_then(Value::as_str))
        .filter(|value| !value.trim().is_empty())
        .map(str::to_owned);
    let rect = target
        .and_then(|value| value.get("bounds"))
        .and_then(|bounds| serde_json::from_value::<[i32; 4]>(bounds.clone()).ok())
        .map(|[x, y, width, height]| ScreenRect {
            x: f64::from(x),
            y: f64::from(y),
            width: f64::from(width.max(0)),
            height: f64::from(height.max(0)),
        });
    TargetRef {
        pid: (pid != 0).then_some(pid),
        hwnd: (hwnd != 0).then_some(hwnd),
        app,
        rect,
        element_ref: None,
        label,
    }
}

pub(crate) fn host_target_ref(host: &HostSession) -> TargetRef {
    TargetRef {
        pid: (host.target_process_id != 0).then_some(host.target_process_id),
        hwnd: (host.target_window_handle != 0).then_some(host.target_window_handle),
        app: None,
        rect: None,
        element_ref: None,
        label: None,
    }
}

pub(crate) fn clear_trusted_overlay_pid(connection_id: &str) {
    #[cfg(windows)]
    dcc_cua_core::set_connection_trusted_buddy_overlay_pid(connection_id, None);
    #[cfg(not(windows))]
    let _ = connection_id;
}

pub(crate) fn clear_trusted_overlay_pid_if_disconnected(buddy: &BuddyClient, connection_id: &str) {
    if !buddy.is_connected() {
        clear_trusted_overlay_pid(connection_id);
    }
}

fn confirm_trusted_buddy_overlay_pid(buddy: &BuddyClient, connection_id: &str, ok: bool) -> bool {
    if !ok {
        clear_trusted_overlay_pid(connection_id);
        return false;
    }
    let Some(ack) = buddy.ping_default() else {
        clear_trusted_overlay_pid(connection_id);
        return false;
    };
    #[cfg(windows)]
    {
        if ack.pid == 0 {
            clear_trusted_overlay_pid(connection_id);
            return false;
        }
        dcc_cua_core::set_connection_trusted_buddy_overlay_pid(connection_id, Some(ack.pid));
    }
    let _ = (connection_id, ack.pid);
    true
}

pub(crate) fn emit_window_session_start(
    buddy: &BuddyClient,
    connection_id: &str,
    session_id: &str,
    pid: u32,
    hwnd: u64,
    app_name: &str,
    target: &Value,
) -> bool {
    if !buddy.is_connected() {
        clear_trusted_overlay_pid(connection_id);
        return false;
    }
    let target_ref = target_ref_from_window(pid, hwnd, Some(target));
    let label = target_ref
        .label
        .as_deref()
        .or(target_ref.app.as_deref())
        .filter(|s| !s.is_empty())
        .unwrap_or(app_name)
        .to_owned();
    let ok = buddy.emit_sync(
        BuddyEvent::SessionStart {
            session: session_id.to_owned(),
            role: BuddyRole::Lead,
            parent: None,
            label,
            dcc_type: None,
            target: Some(target_ref),
        },
        Duration::from_millis(DEFAULT_QUERY_TIMEOUT_MS),
    );
    confirm_trusted_buddy_overlay_pid(buddy, connection_id, ok)
}

pub(crate) fn emit_desktop_session_start(
    buddy: &BuddyClient,
    connection_id: &str,
    session_id: &str,
) -> bool {
    if !buddy.is_connected() {
        clear_trusted_overlay_pid(connection_id);
        return false;
    }
    let ok = buddy.emit_sync(
        BuddyEvent::SessionStart {
            session: session_id.to_owned(),
            role: BuddyRole::Lead,
            parent: None,
            label: "Desktop".to_owned(),
            dcc_type: None,
            target: None,
        },
        Duration::from_millis(DEFAULT_QUERY_TIMEOUT_MS),
    );
    confirm_trusted_buddy_overlay_pid(buddy, connection_id, ok)
}

pub(crate) fn emit_session_end(buddy: &BuddyClient, connection_id: &str, session_id: &str) {
    if !buddy.is_connected() {
        clear_trusted_overlay_pid(connection_id);
        return;
    }
    let _ = buddy.session_end(session_id);
}

/// RAII capture-yield fence: hides companion overlays for up to 15 ms before a
/// `pixels_only` screenshot and restores them immediately when dropped.
pub struct OverlayYieldGuard<'a> {
    buddy: &'a BuddyClient,
    token: Option<u64>,
}

impl<'a> OverlayYieldGuard<'a> {
    pub(crate) fn yield_if_pixels_only(
        buddy: &'a BuddyClient,
        observation_mode: TaskObservationMode,
        hwnd: u64,
    ) -> Option<Self> {
        if observation_mode != TaskObservationMode::PixelsOnly {
            return None;
        }
        Self::yield_target(buddy, (hwnd != 0).then_some(hwnd))
    }

    pub(crate) fn yield_desktop(buddy: &'a BuddyClient) -> Option<Self> {
        Self::yield_target(buddy, None)
    }

    fn yield_target(buddy: &'a BuddyClient, hwnd: Option<u64>) -> Option<Self> {
        if !buddy.is_connected() {
            return None;
        }
        let ack = buddy.yield_overlay_default(hwnd);
        ack.yielded.then_some(Self {
            buddy,
            token: Some(ack.token),
        })
    }
}

impl Drop for OverlayYieldGuard<'_> {
    fn drop(&mut self) {
        if let Some(token) = self.token.take() {
            let _ = self.buddy.restore_overlay(token);
        }
    }
}

/// RAII snapshot/observe guard: emits `Status(Capture)` + `Orav(Observe)` on
/// start and settles with `Done`/`Failed` when finished or dropped early.
pub struct ObserveGuard<'a> {
    buddy: &'a BuddyClient,
    session_id: String,
    target: Option<TargetRef>,
    finished: bool,
}

impl<'a> ObserveGuard<'a> {
    pub(crate) fn begin(
        buddy: &'a BuddyClient,
        session_id: &str,
        target: Option<TargetRef>,
    ) -> Option<Self> {
        if !buddy.is_connected() {
            return None;
        }
        let _ = buddy.status(
            session_id,
            BuddyStatus::Capture,
            Some("snapshot"),
            None,
            target.clone(),
        );
        let _ = buddy.orav(session_id, OravPhase::Observe, None, None, target.clone());
        Some(Self {
            buddy,
            session_id: session_id.to_owned(),
            target,
            finished: false,
        })
    }

    pub fn finish(mut self, ok: bool) {
        self.emit_terminal(ok);
        self.finished = true;
    }

    fn emit_terminal(&self, ok: bool) {
        let status = if ok {
            BuddyStatus::Done
        } else {
            BuddyStatus::Failed
        };
        let _ = self.buddy.orav(
            &self.session_id,
            OravPhase::Observe,
            Some(ok),
            None,
            self.target.clone(),
        );
        let _ = self
            .buddy
            .status(&self.session_id, status, None, None, self.target.clone());
    }
}

impl Drop for ObserveGuard<'_> {
    fn drop(&mut self) {
        if !self.finished {
            self.emit_terminal(false);
        }
    }
}

/// RAII input interaction guard: emits `Interaction(Begin)` before dispatch and
/// `Interaction(End | Cancel)` afterwards.
pub struct InteractionGuard<'a> {
    buddy: &'a BuddyClient,
    session_id: String,
    kind: InteractionKind,
    target: TargetRef,
    finished: bool,
}

impl<'a> InteractionGuard<'a> {
    pub(crate) fn begin(
        buddy: &'a BuddyClient,
        session_id: &str,
        kind: InteractionKind,
        mut target: TargetRef,
    ) -> Option<Self> {
        if !buddy.is_connected() {
            return None;
        }
        if let InteractionKind::Type { text_len } = &kind
            && target.rect.is_none()
        {
            target.rect = resolve_focused_typing_rect(target.hwnd, *text_len);
        }
        let _ = buddy.interaction(
            session_id,
            kind.clone(),
            target.clone(),
            InteractionPhase::Begin,
        );
        Some(Self {
            buddy,
            session_id: session_id.to_owned(),
            kind,
            target,
            finished: false,
        })
    }

    pub(crate) fn begin_action(
        buddy: &'a BuddyClient,
        session_id: &str,
        target: TargetRef,
        action: &ComputerUseAction,
    ) -> Option<Self> {
        if !buddy.is_connected() {
            return None;
        }
        Self::begin(
            buddy,
            session_id,
            interaction_kind_from_action(action),
            target,
        )
    }

    pub(crate) fn begin_browser_click(
        buddy: &'a BuddyClient,
        session_id: &str,
        mut target: TargetRef,
        request: &BrowserClickRequest,
    ) -> Option<Self> {
        if !buddy.is_connected() {
            return None;
        }
        target.element_ref = request.element_ref.clone();
        Self::begin(
            buddy,
            session_id,
            InteractionKind::Click {
                button: "left".into(),
            },
            target,
        )
    }

    pub(crate) fn begin_browser_type(
        buddy: &'a BuddyClient,
        session_id: &str,
        mut target: TargetRef,
        element_ref: String,
        text_len: usize,
    ) -> Option<Self> {
        if !buddy.is_connected() {
            return None;
        }
        target.element_ref = Some(element_ref);
        Self::begin(
            buddy,
            session_id,
            InteractionKind::Type { text_len },
            target,
        )
    }

    pub(crate) fn begin_browser_pointer(
        buddy: &'a BuddyClient,
        session_id: &str,
        mut target: TargetRef,
        request: &BrowserPointerRequest,
    ) -> Option<Self> {
        if !buddy.is_connected() {
            return None;
        }
        target.element_ref = request.element_ref.clone();
        let kind = match request.action.as_str() {
            "drag" => InteractionKind::Drag {
                from: ScreenPoint { x: 0.0, y: 0.0 },
                to: ScreenPoint {
                    x: request.delta_x.unwrap_or(0.0),
                    y: request.delta_y.unwrap_or(0.0),
                },
            },
            "scroll" | "wheel" => InteractionKind::Scrub {
                value: request.delta_y.or(request.delta_x).unwrap_or(0.0),
            },
            _ => InteractionKind::Click {
                button: "left".into(),
            },
        };
        Self::begin(buddy, session_id, kind, target)
    }

    pub(crate) fn begin_browser_navigate(
        buddy: &'a BuddyClient,
        session_id: &str,
        mut target: TargetRef,
        url: &str,
    ) -> Option<Self> {
        if !buddy.is_connected() {
            return None;
        }
        if !url.trim().is_empty() {
            target.label = Some(url.to_owned());
        }
        Self::begin(
            buddy,
            session_id,
            InteractionKind::Click {
                button: "left".into(),
            },
            target,
        )
    }

    pub(crate) fn begin_browser_extension_call(
        buddy: &'a BuddyClient,
        session_id: &str,
        mut target: TargetRef,
        method: &str,
        params: &Value,
    ) -> Option<Self> {
        if !buddy.is_connected() {
            return None;
        }
        if let Some(element_ref) = params
            .get("element_ref")
            .or_else(|| params.get("ref"))
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
        {
            target.element_ref = Some(element_ref.to_owned());
        }
        if let Some(url) = params
            .get("url")
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
        {
            target.label = Some(url.to_owned());
        }
        let kind = match method {
            "type" => InteractionKind::Type {
                text_len: params
                    .get("text")
                    .and_then(Value::as_str)
                    .map_or(0, |text| text.chars().count()),
            },
            _ => InteractionKind::Click {
                button: "left".into(),
            },
        };
        Self::begin(buddy, session_id, kind, target)
    }

    pub fn finish(mut self, ok: bool) {
        let phase = if ok {
            InteractionPhase::End
        } else {
            InteractionPhase::Cancel
        };
        let _ = self.buddy.interaction(
            &self.session_id,
            self.kind.clone(),
            self.target.clone(),
            phase,
        );
        self.finished = true;
    }
}

impl Drop for InteractionGuard<'_> {
    fn drop(&mut self) {
        if !self.finished {
            let _ = self.buddy.interaction(
                &self.session_id,
                self.kind.clone(),
                self.target.clone(),
                InteractionPhase::Cancel,
            );
        }
    }
}

fn interaction_kind_from_action(action: &ComputerUseAction) -> InteractionKind {
    match action.action.as_str() {
        "type" | "type_chars" | "set_text" | "set_value" => InteractionKind::Type {
            text_len: action.text.as_deref().map_or(0, |s| s.chars().count()),
        },
        "keypress" | "keyboard_shortcut" | "key_sequence" => InteractionKind::Type {
            text_len: action.keys.len().max(1),
        },
        "drag" => {
            let from = action
                .path
                .first()
                .map(|p| ScreenPoint { x: p.x, y: p.y })
                .unwrap_or(ScreenPoint {
                    x: action.x.unwrap_or(0.0),
                    y: action.y.unwrap_or(0.0),
                });
            let to = action
                .path
                .last()
                .map(|p| ScreenPoint { x: p.x, y: p.y })
                .unwrap_or(ScreenPoint {
                    x: action.x.unwrap_or(0.0),
                    y: action.y.unwrap_or(0.0),
                });
            InteractionKind::Drag { from, to }
        }
        "scroll" => InteractionKind::Scrub {
            value: f64::from(action.scroll_y.or(action.scroll_x).unwrap_or(0)),
        },
        "long_press" => InteractionKind::LongPress {
            hold_ms: action.duration_ms.unwrap_or(500),
        },
        _ => {
            if let Some(hold_ms) = action.duration_ms.filter(|&ms| ms >= 350) {
                InteractionKind::LongPress { hold_ms }
            } else {
                InteractionKind::Click {
                    button: action.button.clone().unwrap_or_else(|| "left".to_owned()),
                }
            }
        }
    }
}

/// Derive a screen-space typing highlight [`ScreenRect`] for `dcc-buddy`'s
/// `.afield` box from Win32 `GetGUIThreadInfo` caret and focused-control rects.
///
/// - When a real caret (`caret_screen_rect`) is present inside a compact
///   single-line control, uses the control's full bounds.
/// - When a real caret is present inside a multiline editor (e.g. Notepad,
///   Maya Script Editor, Houdini Python Shell), snaps a crisp active-line box
///   onto the caret's Y line clamped horizontally inside the control.
/// - When no native Win32 caret is exposed (e.g. Chromium / VS Code / custom
///   Qt widgets), falls back to the focused control's window rect.
#[cfg(any(windows, test))]
pub(crate) fn typing_rect_from_gui_info(
    caret_screen_rect: Option<[i32; 4]>,
    caret_window_rect: Option<[i32; 4]>,
    focus_window_rect: Option<[i32; 4]>,
    text_len: usize,
) -> Option<ScreenRect> {
    let valid_rect = |r: [i32; 4]| (r[2] > r[0] && r[3] > r[1]).then_some(r);
    let container = caret_window_rect
        .and_then(valid_rect)
        .or_else(|| focus_window_rect.and_then(valid_rect));

    if let Some([cl, ct, cr, cb]) = caret_screen_rect {
        let caret_w = cr.saturating_sub(cl);
        let caret_h = cb.saturating_sub(ct);
        if caret_h > 0 {
            if let Some([rl, rt, rr, rb]) = container {
                let ctrl_w = rr.saturating_sub(rl);
                let ctrl_h = rb.saturating_sub(rt);
                let single_line_limit = caret_h.saturating_mul(3).clamp(44, 72);
                if ctrl_h <= single_line_limit {
                    return Some(ScreenRect {
                        x: f64::from(rl),
                        y: f64::from(rt),
                        width: f64::from(ctrl_w),
                        height: f64::from(ctrl_h),
                    });
                }
            }

            const PAD_Y: i32 = 6;
            const PAD_X: i32 = 12;
            let mut line_h = caret_h.saturating_add(PAD_Y * 2).clamp(26, 56);
            let mut line_y = ct.saturating_sub(line_h.saturating_sub(caret_h) / 2);
            let est_chars = i32::try_from(text_len.min(64)).unwrap_or(64);
            let desired_w = (est_chars * 10 + 96).clamp(180, 460);
            let mut box_w = desired_w.max(caret_w.saturating_add(PAD_X * 2));
            let mut box_x = cl.saturating_sub(PAD_X);

            if let Some([rl, rt, rr, rb]) = container {
                let inner_l = rl.saturating_add(4);
                let inner_r = rr.saturating_sub(4);
                if inner_r > inner_l {
                    let avail_w = inner_r.saturating_sub(inner_l);
                    box_w = box_w.min(avail_w);
                    let max_x = inner_r.saturating_sub(box_w).max(inner_l);
                    box_x = box_x.clamp(inner_l, max_x);
                }
                let avail_h = rb.saturating_sub(rt);
                if avail_h > 0 {
                    line_h = line_h.min(avail_h);
                    let max_y = rb.saturating_sub(line_h).max(rt);
                    line_y = line_y.clamp(rt, max_y);
                }
            }

            return Some(ScreenRect {
                x: f64::from(box_x),
                y: f64::from(line_y),
                width: f64::from(box_w),
                height: f64::from(line_h),
            });
        }
    }

    focus_window_rect
        .and_then(valid_rect)
        .or_else(|| caret_window_rect.and_then(valid_rect))
        .map(|[rl, rt, rr, rb]| ScreenRect {
            x: f64::from(rl),
            y: f64::from(rt),
            width: f64::from(rr.saturating_sub(rl)),
            height: f64::from(rb.saturating_sub(rt)),
        })
}

#[cfg(windows)]
fn resolve_focused_typing_rect(target_hwnd: Option<u64>, text_len: usize) -> Option<ScreenRect> {
    use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
    use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
    use windows_sys::Win32::UI::HiDpi::{
        DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        SetThreadDpiAwarenessContext,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GUITHREADINFO, GetGUIThreadInfo, GetWindowRect, GetWindowThreadProcessId, IsWindow,
    };

    struct ThreadDpiGuard(DPI_AWARENESS_CONTEXT);
    impl Drop for ThreadDpiGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    SetThreadDpiAwarenessContext(self.0);
                }
            }
        }
    }

    let _dpi_guard = ThreadDpiGuard(unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)
    });

    let matches_pid = |hwnd: HWND, expected_pid: Option<u32>| -> bool {
        if hwnd.is_null() || unsafe { IsWindow(hwnd) } == 0 {
            return false;
        }
        match expected_pid {
            None => true,
            Some(expected) => {
                let mut pid = 0_u32;
                unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
                pid == expected
            }
        }
    };

    let window_rect = |hwnd: HWND, expected_pid: Option<u32>| -> Option<[i32; 4]> {
        if !matches_pid(hwnd, expected_pid) {
            return None;
        }
        let mut rect = RECT::default();
        (unsafe { GetWindowRect(hwnd, &mut rect) } != 0).then_some([
            rect.left,
            rect.top,
            rect.right,
            rect.bottom,
        ])
    };

    let query_thread = |thread_id: u32, expected_pid: Option<u32>| -> Option<ScreenRect> {
        let mut gui: GUITHREADINFO = unsafe { std::mem::zeroed() };
        gui.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
        if unsafe { GetGUIThreadInfo(thread_id, &mut gui) } == 0 {
            return None;
        }

        let caret_screen_rect = if matches_pid(gui.hwndCaret, expected_pid)
            && (gui.rcCaret.bottom > gui.rcCaret.top || gui.rcCaret.right > gui.rcCaret.left)
        {
            let mut tl = POINT {
                x: gui.rcCaret.left,
                y: gui.rcCaret.top,
            };
            let mut br = POINT {
                x: gui.rcCaret.right,
                y: gui.rcCaret.bottom,
            };
            let ok_tl = unsafe { ClientToScreen(gui.hwndCaret, &mut tl) } != 0;
            let ok_br = unsafe { ClientToScreen(gui.hwndCaret, &mut br) } != 0;
            (ok_tl && ok_br).then_some([tl.x, tl.y, br.x, br.y])
        } else {
            None
        };

        let caret_window_rect = window_rect(gui.hwndCaret, expected_pid);
        let focus_window_rect = window_rect(gui.hwndFocus, expected_pid);
        typing_rect_from_gui_info(
            caret_screen_rect,
            caret_window_rect,
            focus_window_rect,
            text_len,
        )
    };

    match target_hwnd.filter(|&raw| raw != 0) {
        Some(raw) => {
            let hwnd = raw as HWND;
            if unsafe { IsWindow(hwnd) } == 0 {
                return None;
            }
            let mut pid = 0_u32;
            let thread_id = unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
            if thread_id == 0 || pid == 0 {
                return None;
            }
            query_thread(thread_id, None).or_else(|| query_thread(0, Some(pid)))
        }
        None => query_thread(0, None),
    }
}

#[cfg(not(windows))]
fn resolve_focused_typing_rect(_target_hwnd: Option<u64>, _text_len: usize) -> Option<ScreenRect> {
    None
}

/// Non-blocking `dcc-buddy-daemon` session lifecycle wrapper for direct CLI CUA commands.
///
/// Mirrors the host's `BuddyClient` hooks (session start, trusted overlay PID
/// confirmation, capture yield, observe/interaction guards, and synchronous
/// session-end flush) while degrading to a `< 2 ns` no-op when no daemon is
/// running or `DCC_BUDDY_DISABLE=1` is set.
pub struct CliBuddySession {
    client: BuddyClient,
    connection_id: String,
    session_id: String,
    started: bool,
    finished: bool,
}

impl CliBuddySession {
    pub fn connect(session_id: impl Into<String>) -> Self {
        Self::with_client(BuddyClient::try_connect(), session_id)
    }

    pub(crate) fn with_client(client: BuddyClient, session_id: impl Into<String>) -> Self {
        Self {
            client,
            connection_id: format!("cli-buddy-{}", uuid::Uuid::new_v4()),
            session_id: session_id.into(),
            started: false,
            finished: false,
        }
    }

    #[inline(always)]
    pub fn is_connected(&self) -> bool {
        self.client.is_connected()
    }

    pub fn start_window(&mut self, target: Option<&Value>, app_name: &str) -> bool {
        if !self.client.is_connected() {
            clear_trusted_overlay_pid(&self.connection_id);
            return false;
        }
        let pid = target
            .and_then(|value| value.get("process_id").and_then(Value::as_u64))
            .and_then(|value| u32::try_from(value).ok())
            .unwrap_or(0);
        let hwnd = target
            .and_then(|value| value.get("window_handle").and_then(Value::as_u64))
            .unwrap_or(0);
        let empty = Value::Null;
        let ok = emit_window_session_start(
            &self.client,
            &self.connection_id,
            &self.session_id,
            pid,
            hwnd,
            app_name,
            target.unwrap_or(&empty),
        );
        self.started = ok;
        ok
    }

    pub fn start_desktop(&mut self) -> bool {
        if !self.client.is_connected() {
            clear_trusted_overlay_pid(&self.connection_id);
            return false;
        }
        let ok = emit_desktop_session_start(&self.client, &self.connection_id, &self.session_id);
        self.started = ok;
        ok
    }

    pub fn trusted_overlay_pid(&self) -> Option<u32> {
        #[cfg(windows)]
        {
            dcc_cua_core::trusted_buddy_overlay_pid_for_connection(&self.connection_id)
        }
        #[cfg(not(windows))]
        {
            None
        }
    }

    pub async fn scope_trusted_overlay<F>(&self, future: F) -> F::Output
    where
        F: std::future::Future,
    {
        #[cfg(windows)]
        {
            dcc_cua_core::scope_trusted_buddy_overlay_pid(self.trusted_overlay_pid(), future).await
        }
        #[cfg(not(windows))]
        {
            future.await
        }
    }

    pub fn begin_observe(&self, target: Option<&Value>) -> Option<ObserveGuard<'_>> {
        let target_ref = target.map(target_ref_from_value);
        ObserveGuard::begin(&self.client, &self.session_id, target_ref)
    }

    pub fn yield_if_pixels_only(
        &self,
        pixels_only: bool,
        hwnd: u64,
    ) -> Option<OverlayYieldGuard<'_>> {
        let mode = if pixels_only {
            TaskObservationMode::PixelsOnly
        } else {
            TaskObservationMode::Semantic
        };
        OverlayYieldGuard::yield_if_pixels_only(&self.client, mode, hwnd)
    }

    pub fn yield_desktop(&self) -> Option<OverlayYieldGuard<'_>> {
        OverlayYieldGuard::yield_desktop(&self.client)
    }

    pub fn begin_action(
        &self,
        target: Option<&Value>,
        action: &ComputerUseAction,
    ) -> Option<InteractionGuard<'_>> {
        let target_ref = target.map(target_ref_from_value).unwrap_or_default();
        InteractionGuard::begin_action(&self.client, &self.session_id, target_ref, action)
    }

    pub fn finish(mut self) {
        self.finish_inner();
    }

    fn finish_inner(&mut self) {
        if self.finished {
            return;
        }
        self.finished = true;
        if self.started && self.client.is_connected() {
            // Allow the async emit worker a brief window to drain queued
            // Observe/Interaction frames before committing the synchronous
            // SessionEnd barrier and exiting a short-lived CLI process.
            std::thread::sleep(Duration::from_millis(10));
            let _ = self.client.emit_sync(
                BuddyEvent::SessionEnd {
                    session: self.session_id.clone(),
                },
                Duration::from_millis(DEFAULT_QUERY_TIMEOUT_MS),
            );
        }
        clear_trusted_overlay_pid(&self.connection_id);
    }
}

impl Drop for CliBuddySession {
    fn drop(&mut self) {
        self.finish_inner();
    }
}

fn target_ref_from_value(target: &Value) -> TargetRef {
    let pid = target
        .get("process_id")
        .and_then(Value::as_u64)
        .and_then(|value| u32::try_from(value).ok())
        .unwrap_or(0);
    let hwnd = target
        .get("window_handle")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    target_ref_from_window(pid, hwnd, Some(target))
}
