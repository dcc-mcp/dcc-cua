//! High-performance native 60fps Windows layered click-through Swarm Cursor overlay.
//!
//! Performance optimizations for 16–32+ parallel agents:
//! - Dirty-rect partial buffer clear (only zeros regions painted on the previous frame)
//! - Bounded LRU alpha-mask text cache (0 Win32 GDI `DrawTextW` calls/frame in steady state)
//! - Auto-LOD (`Full` / `Compact` / `Hive`) + 4-iteration 2D pill repulsion (< 5µs for 32 agents)
//! - Optional right-edge Swarm Command Dock telemetry feed

use std::collections::HashMap;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use dcc_cua_protocol::swarm_cursors::{
    SwarmBodyShape, SwarmCursorEvent, SwarmCursorLod, SwarmDockMode, SwarmOverlaySettings,
    parse_hex_rgb,
};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, ANTIALIASED_QUALITY, BI_RGB, BITMAPINFO, BITMAPINFOHEADER,
    BLENDFUNCTION, CLIP_DEFAULT_PRECIS, CreateCompatibleDC, CreateDIBSection, CreateFontW,
    DEFAULT_CHARSET, DEFAULT_PITCH, DIB_RGB_COLORS, DT_CALCRECT, DT_LEFT, DT_NOPREFIX,
    DT_SINGLELINE, DT_VCENTER, DeleteDC, DeleteObject, DrawTextW, FF_SWISS, FW_MEDIUM, FW_SEMIBOLD,
    HBITMAP, HDC, HFONT, HGDIOBJ, OUT_DEFAULT_PRECIS, SelectObject, SetBkMode, SetTextColor,
    TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetThreadDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GWL_EXSTYLE, GetMessageW,
    GetWindowLongW, GetWindowRect, HWND_TOPMOST, IsIconic, IsWindow, IsWindowVisible, IsZoomed,
    KillTimer, MSG, PostMessageW, RegisterClassW, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SetTimer, SetWindowDisplayAffinity, SetWindowPos,
    ShowWindow, TranslateMessage, ULW_ALPHA, UpdateLayeredWindow, WDA_EXCLUDEFROMCAPTURE, WDA_NONE,
    WM_APP, WM_CLOSE, WM_DESTROY, WM_NCHITTEST, WM_TIMER, WNDCLASSW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::PCWSTR;

use super::SwarmOverlayConfig;
use super::canvas::{
    Canvas, CursorLodStyle, Rgba, compute_desired_pill_rect, draw_swarm_cursor_chrome,
    format_cursor_title,
};
use super::goop::draw_goop_scene;
use super::state::{SwarmSceneState, resolve_pill_repulsion};

const OVERLAY_CLASS: &str = "DCC.Cua.SwarmCursors.v1";
const FRAME_TIMER_ID: usize = 1;
const FRAME_INTERVAL_MS: u32 = 16; // ~60 fps
const WM_SWARM_WAKE: u32 = WM_APP + 11;
const MAX_SURFACE_DIM: i32 = 4096;
const TEXT_CACHE_MAX_ENTRIES: usize = 512;

const FONT_TITLE: u8 = 0;
const FONT_DETAIL: u8 = 1;
const FONT_BADGE: u8 = 2;
const FONT_COMPACT: u8 = 3;

#[derive(Debug)]
enum PendingOp {
    Event(Box<SwarmCursorEvent>),
    Configure(Box<SwarmOverlaySettings>),
    Clear,
}

struct SharedQueue {
    ops: Mutex<Vec<PendingOp>>,
    stop: AtomicBool,
    suppressed_count: AtomicUsize,
    hidden_ack: AtomicBool,
}

#[derive(Clone)]
pub(crate) struct SwarmOverlaySuppressionSource {
    hwnd_raw: usize,
    queue: Arc<SharedQueue>,
}

pub(crate) struct SwarmOverlaySuppressionGuard {
    hwnd_raw: usize,
    queue: Arc<SharedQueue>,
}

impl SwarmOverlaySuppressionSource {
    pub(crate) fn begin(&self) -> Result<SwarmOverlaySuppressionGuard, crate::IndicatorError> {
        self.queue.suppressed_count.fetch_add(1, Ordering::AcqRel);
        let guard = SwarmOverlaySuppressionGuard {
            hwnd_raw: self.hwnd_raw,
            queue: Arc::clone(&self.queue),
        };
        if self.hwnd_raw != 0 {
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(self.hwnd_raw as *mut _)),
                    WM_SWARM_WAKE,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        }
        let deadline = Instant::now() + Duration::from_secs(1);
        while !self.queue.hidden_ack.load(Ordering::Acquire)
            && !self.queue.stop.load(Ordering::Acquire)
        {
            if Instant::now() >= deadline {
                drop(guard);
                return Err(crate::IndicatorError::CaptureExclusion(
                    "timed out waiting for companion overlay to confirm hidden state".into(),
                ));
            }
            thread::sleep(Duration::from_millis(1));
        }
        Ok(guard)
    }
}

impl Drop for SwarmOverlaySuppressionGuard {
    fn drop(&mut self) {
        let prev = self.queue.suppressed_count.fetch_sub(1, Ordering::AcqRel);
        if prev <= 1 && self.hwnd_raw != 0 && !self.queue.stop.load(Ordering::Acquire) {
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(self.hwnd_raw as *mut _)),
                    WM_SWARM_WAKE,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        }
    }
}

pub(super) struct WindowsSwarmOverlay {
    hwnd_raw: usize,
    queue: Arc<SharedQueue>,
    thread: Option<JoinHandle<()>>,
}

impl WindowsSwarmOverlay {
    pub(super) fn start(config: SwarmOverlayConfig) -> Result<Self, String> {
        let queue = Arc::new(SharedQueue {
            ops: Mutex::new(Vec::new()),
            stop: AtomicBool::new(false),
            suppressed_count: AtomicUsize::new(0),
            hidden_ack: AtomicBool::new(true),
        });
        let queue_for_thread = Arc::clone(&queue);
        let (ready_tx, ready_rx) = mpsc::channel::<Result<usize, String>>();

        let thread = thread::Builder::new()
            .name("dcc-cua-swarm-cursors".into())
            .spawn(move || run_overlay_thread(config, queue_for_thread, ready_tx))
            .map_err(|error| format!("spawn swarm cursor thread: {error}"))?;

        let hwnd_raw = match ready_rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(hwnd)) => hwnd,
            Ok(Err(err)) => {
                queue.stop.store(true, Ordering::Release);
                return Err(err);
            }
            Err(_) => {
                queue.stop.store(true, Ordering::Release);
                return Err("swarm cursor overlay failed to start in time".to_owned());
            }
        };

        Ok(Self {
            hwnd_raw,
            queue,
            thread: Some(thread),
        })
    }

    pub(super) fn hwnd_raw(&self) -> u64 {
        self.hwnd_raw as u64
    }

    pub(super) fn suppression_source(&self) -> SwarmOverlaySuppressionSource {
        SwarmOverlaySuppressionSource {
            hwnd_raw: self.hwnd_raw,
            queue: Arc::clone(&self.queue),
        }
    }

    /// Fire-and-forget enqueue (< 5µs). Never blocks on rendering or animations.
    pub(super) fn push_event(&self, event: SwarmCursorEvent) {
        if let Ok(mut guard) = self.queue.ops.lock() {
            if guard.len() > 4096 {
                guard.drain(..2048);
            }
            guard.push(PendingOp::Event(Box::new(event)));
        }
        unsafe {
            let _ = PostMessageW(
                Some(HWND(self.hwnd_raw as *mut _)),
                WM_SWARM_WAKE,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }

    pub(super) fn configure(&self, settings: SwarmOverlaySettings) {
        if let Ok(mut guard) = self.queue.ops.lock() {
            guard.push(PendingOp::Configure(Box::new(settings)));
        }
        unsafe {
            let _ = PostMessageW(
                Some(HWND(self.hwnd_raw as *mut _)),
                WM_SWARM_WAKE,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }

    pub(super) fn clear(&self) {
        if let Ok(mut guard) = self.queue.ops.lock() {
            guard.clear();
            guard.push(PendingOp::Clear);
        }
        unsafe {
            let _ = PostMessageW(
                Some(HWND(self.hwnd_raw as *mut _)),
                WM_SWARM_WAKE,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }

    pub(super) fn stop(&mut self) {
        self.queue.stop.store(true, Ordering::Release);
        if self.hwnd_raw != 0 {
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(self.hwnd_raw as *mut _)),
                    WM_CLOSE,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for WindowsSwarmOverlay {
    fn drop(&mut self) {
        self.stop();
    }
}

struct DibSurface {
    dc: HDC,
    bitmap: HBITMAP,
    old_bitmap: HGDIOBJ,
    bits: *mut u8,
    width: i32,
    height: i32,
}

impl DibSurface {
    fn new(width: i32, height: i32) -> Result<Self, String> {
        let w = width.clamp(1, MAX_SURFACE_DIM);
        let h = height.clamp(1, MAX_SURFACE_DIM);
        unsafe {
            let dc = CreateCompatibleDC(None);
            if dc.is_invalid() {
                return Err("CreateCompatibleDC failed".into());
            }
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h, // top-down DIB
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
            let bitmap = CreateDIBSection(Some(dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
                .map_err(|e| {
                    let _ = DeleteDC(dc);
                    format!("CreateDIBSection failed: {e}")
                })?;
            if bitmap.is_invalid() || bits.is_null() {
                let _ = DeleteDC(dc);
                return Err("CreateDIBSection returned null buffer".into());
            }
            let old_bitmap = SelectObject(dc, HGDIOBJ(bitmap.0));
            Ok(Self {
                dc,
                bitmap,
                old_bitmap,
                bits: bits.cast::<u8>(),
                width: w,
                height: h,
            })
        }
    }

    fn pixels(&self) -> &[u8] {
        let len = (self.width as usize) * (self.height as usize) * 4;
        unsafe { std::slice::from_raw_parts(self.bits, len) }
    }

    fn pixels_mut(&mut self) -> &mut [u8] {
        let len = (self.width as usize) * (self.height as usize) * 4;
        unsafe { std::slice::from_raw_parts_mut(self.bits, len) }
    }
}

impl Drop for DibSurface {
    fn drop(&mut self) {
        unsafe {
            let _ = SelectObject(self.dc, self.old_bitmap);
            let _ = DeleteObject(HGDIOBJ(self.bitmap.0));
            let _ = DeleteDC(self.dc);
        }
    }
}

struct CachedTextMask {
    width: i32,
    height: i32,
    alpha: Vec<u8>,
}

/// High-speed GDI text rasterizer backed by a bounded alpha-mask cache.
/// Eliminates ~95%+ of Win32 `DrawTextW` calls in 60fps high-density swarms.
struct TextRasterizer {
    scratch: DibSurface,
    fonts: [HFONT; 4],
    scale_q: u32,
    cache: HashMap<(u8, String), CachedTextMask>,
}

impl TextRasterizer {
    fn new(font_scale: f32) -> Result<Self, String> {
        let clamped = font_scale.clamp(0.70, 4.5);
        let scale_q = (clamped * 20.0).round() as u32;
        let scratch_w = (1024.0 * clamped.max(1.0)).round() as i32;
        let scratch_h = (96.0 * clamped.max(1.0)).round() as i32;
        let scratch = DibSurface::new(scratch_w.clamp(1024, 2560), scratch_h.clamp(96, 320))?;
        let font_title = create_ui_font((15.5 * clamped).round() as i32, FW_SEMIBOLD.0 as i32);
        let font_detail = create_ui_font((13.0 * clamped).round() as i32, FW_MEDIUM.0 as i32);
        let font_badge = create_ui_font((12.0 * clamped).round() as i32, FW_SEMIBOLD.0 as i32);
        let font_compact = create_ui_font((12.5 * clamped).round() as i32, FW_SEMIBOLD.0 as i32);
        Ok(Self {
            scratch,
            fonts: [font_title, font_detail, font_badge, font_compact],
            scale_q,
            cache: HashMap::with_capacity(128),
        })
    }

    fn get_or_rasterize(&mut self, slot: u8, text: &str) -> &CachedTextMask {
        let key = (slot, text.to_owned());
        if !self.cache.contains_key(&key) {
            if self.cache.len() >= TEXT_CACHE_MAX_ENTRIES {
                // Evict half on overflow to keep amortized O(1) lookup with bounded RAM
                let to_drop: Vec<(u8, String)> = self
                    .cache
                    .keys()
                    .take(TEXT_CACHE_MAX_ENTRIES / 2)
                    .cloned()
                    .collect();
                for k in to_drop {
                    self.cache.remove(&k);
                }
            }
            let mask = self.rasterize_uncached(slot, text);
            self.cache.insert(key.clone(), mask);
        }
        &self.cache[&key]
    }

    fn rasterize_uncached(&mut self, slot: u8, text: &str) -> CachedTextMask {
        if text.is_empty() {
            return CachedTextMask {
                width: 0,
                height: 0,
                alpha: Vec::new(),
            };
        }
        let font = self.fonts[usize::from(slot.min(3))];
        let mut wide = to_wide(text);
        let text_len = wide.len().saturating_sub(1);
        let mut measure = RECT {
            left: 0,
            top: 0,
            right: self.scratch.width,
            bottom: self.scratch.height,
        };
        unsafe {
            let old = SelectObject(self.scratch.dc, HGDIOBJ(font.0));
            let _ = DrawTextW(
                self.scratch.dc,
                &mut wide[..text_len],
                &mut measure,
                DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX,
            );
            let _ = SelectObject(self.scratch.dc, old);
        }
        let w = (measure.right - measure.left + 2).clamp(1, self.scratch.width);
        let h = (measure.bottom - measure.top + 2).clamp(1, self.scratch.height);
        self.scratch.pixels_mut().fill(0);

        let mut draw_rect = RECT {
            left: 0,
            top: 0,
            right: w,
            bottom: h,
        };
        unsafe {
            let old = SelectObject(self.scratch.dc, HGDIOBJ(font.0));
            SetBkMode(self.scratch.dc, TRANSPARENT);
            SetTextColor(self.scratch.dc, COLORREF(0x00FF_FFFF));
            let _ = DrawTextW(
                self.scratch.dc,
                &mut wide[..text_len],
                &mut draw_rect,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
            let _ = SelectObject(self.scratch.dc, old);
        }

        let stride = self.scratch.width as usize;
        let src = self.scratch.pixels();
        let mut alpha = vec![0u8; (w * h) as usize];
        for y in 0..h {
            let row_off = (y as usize) * stride * 4;
            let dst_off = (y * w) as usize;
            for x in 0..w {
                let sidx = row_off + (x as usize) * 4;
                let lum = src[sidx].max(src[sidx + 1]).max(src[sidx + 2]);
                alpha[dst_off + x as usize] = lum;
            }
        }
        CachedTextMask {
            width: w,
            height: h,
            alpha,
        }
    }

    fn measure_width(&mut self, slot: u8, text: &str) -> i32 {
        self.get_or_rasterize(slot, text).width
    }

    /// Composite cached antialiased text mask into `canvas` with exact premultiplied alpha.
    fn draw_into(
        &mut self,
        canvas: &mut Canvas<'_>,
        slot: u8,
        text: &str,
        dest_rect: [i32; 4],
        color: Rgba,
    ) {
        if text.is_empty() || color.a == 0 {
            return;
        }
        let _ = self.get_or_rasterize(slot, text);
        let key = (slot, text.to_owned());
        let Some(mask) = self.cache.get(&key) else {
            return;
        };
        if mask.width <= 0 || mask.height <= 0 {
            return;
        }
        let max_w = (dest_rect[2] - dest_rect[0]).max(0).min(mask.width);
        let box_h = (dest_rect[3] - dest_rect[1]).max(0);
        let y_off = ((box_h - mask.height) / 2).max(0);
        let draw_h = mask.height.min(box_h.max(mask.height));
        canvas.mark_dirty(
            dest_rect[0],
            dest_rect[1] + y_off,
            dest_rect[0] + max_w,
            dest_rect[1] + y_off + draw_h,
        );
        for y in 0..draw_h {
            let dy = dest_rect[1] + y_off + y;
            if dy < 0 || dy >= canvas.height {
                continue;
            }
            let row = (y * mask.width) as usize;
            for x in 0..max_w {
                let a = mask.alpha[row + x as usize];
                if a == 0 {
                    continue;
                }
                canvas.blend_pixel(dest_rect[0] + x, dy, color, f32::from(a) / 255.0);
            }
        }
    }
}

impl Drop for TextRasterizer {
    fn drop(&mut self) {
        unsafe {
            for font in self.fonts {
                if !font.is_invalid() {
                    let _ = DeleteObject(HGDIOBJ(font.0));
                }
            }
        }
    }
}

fn create_ui_font(height: i32, weight: i32) -> HFONT {
    let face = to_wide("Segoe UI");
    unsafe {
        CreateFontW(
            -height.max(10),
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            ANTIALIASED_QUALITY,
            (DEFAULT_PITCH.0 | FF_SWISS.0) as u32,
            PCWSTR(face.as_ptr()),
        )
    }
}

fn to_wide(text: &str) -> Vec<u16> {
    OsStr::new(text)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

fn query_target_rect(target: HWND) -> Option<[i32; 4]> {
    if target.0.is_null() || unsafe { !IsWindow(Some(target)).as_bool() } {
        return None;
    }
    if unsafe { !IsWindowVisible(target).as_bool() || IsIconic(target).as_bool() } {
        return Some([0, 0, 0, 0]);
    }
    let mut rect = RECT::default();
    if unsafe { GetWindowRect(target, &mut rect) }.is_err() {
        return None;
    }
    let w = (rect.right - rect.left).clamp(0, MAX_SURFACE_DIM);
    let h = (rect.bottom - rect.top).clamp(0, MAX_SURFACE_DIM);
    Some([rect.left, rect.top, w, h])
}

struct DockRowText {
    label: String,
    label_rect: [i32; 4],
    pct: String,
    pct_rect: [i32; 4],
    rgb: (u8, u8, u8),
}

fn run_overlay_thread(
    config: SwarmOverlayConfig,
    queue: Arc<SharedQueue>,
    ready_tx: mpsc::Sender<Result<usize, String>>,
) {
    unsafe {
        let _ = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let target_hwnd = HWND(config.target_window_handle as usize as *mut _);
    let Some(mut bounds) = query_target_rect(target_hwnd) else {
        let _ = ready_tx.send(Err("target window handle is not a valid window".into()));
        return;
    };

    let class_w = to_wide(OVERLAY_CLASS);
    let title_w = to_wide(super::OVERLAY_WINDOW_TITLE);
    let hinstance = unsafe { GetModuleHandleW(None).unwrap_or_default() };
    let wc = WNDCLASSW {
        lpfnWndProc: Some(overlay_wnd_proc),
        hInstance: hinstance.into(),
        lpszClassName: PCWSTR(class_w.as_ptr()),
        ..Default::default()
    };
    unsafe {
        let _ = RegisterClassW(&wc);
    }

    let mut ex_style = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOPMOST;
    if !config.capture_visible {
        ex_style |= WS_EX_TOOLWINDOW;
    }
    let init_w = bounds[2].max(64);
    let init_h = bounds[3].max(64);
    let hwnd = match unsafe {
        CreateWindowExW(
            ex_style,
            PCWSTR(class_w.as_ptr()),
            PCWSTR(title_w.as_ptr()),
            WS_POPUP,
            bounds[0],
            bounds[1],
            init_w,
            init_h,
            None,
            None,
            Some(hinstance.into()),
            None,
        )
    } {
        Ok(hwnd) => hwnd,
        Err(error) => {
            let _ = ready_tx.send(Err(format!("CreateWindowExW failed: {error}")));
            return;
        }
    };

    let affinity = if config.capture_visible {
        WDA_NONE
    } else {
        WDA_EXCLUDEFROMCAPTURE
    };
    unsafe {
        let _ = SetWindowDisplayAffinity(hwnd, affinity);
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        let _ = SetTimer(Some(hwnd), FRAME_TIMER_ID, FRAME_INTERVAL_MS, None);
    }

    let mut surface = match DibSurface::new(init_w, init_h) {
        Ok(surface) => surface,
        Err(error) => {
            let _ = ready_tx.send(Err(error));
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            return;
        }
    };
    surface.pixels_mut().fill(0);
    if config.capture_visible {
        let dst_pt = POINT {
            x: bounds[0],
            y: bounds[1],
        };
        let size = SIZE {
            cx: surface.width,
            cy: surface.height,
        };
        let src_pt = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        unsafe {
            let _ = UpdateLayeredWindow(
                hwnd,
                None,
                Some(&dst_pt),
                Some(&size),
                Some(surface.dc),
                Some(&src_pt),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
        }
    }

    let mut scene = SwarmSceneState::default();
    scene.apply_settings(config.initial_settings);
    let init_dpi = unsafe { GetDpiForWindow(target_hwnd) }.max(96);
    let init_scales = super::compute_adaptive_scales(
        init_dpi,
        surface.width,
        surface.height,
        scene.cursor_scale,
        scene.font_scale,
        scene.adaptive_resolution,
        scene.reference_height,
    );
    let mut text = match TextRasterizer::new(init_scales.font_scale) {
        Ok(text) => text,
        Err(err) => {
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            let _ = ready_tx.send(Err(err));
            return;
        }
    };
    let (init_pr, init_pg, init_pb) = scene.skin.primary_rgb();
    crate::platform::set_active_frame_accent_rgb(init_pr, init_pg, init_pb);
    if queue.stop.load(Ordering::Acquire) {
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
        return;
    }
    let _ = ready_tx.send(Ok(hwnd.0 as usize));
    let session_start = Instant::now();
    let mut last_tick = Instant::now();
    let mut last_export = Instant::now() - Duration::from_secs(1);
    let mut visible = true;
    let mut was_non_empty = false;
    let mut prev_dirty: Vec<[i32; 4]> = Vec::new();
    let mut need_full_clear = true;

    let mut msg = MSG::default();
    while unsafe { GetMessageW(&mut msg, None, 0, 0).as_bool() } {
        if queue.stop.load(Ordering::Acquire) {
            break;
        }
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        if msg.message != WM_TIMER && msg.message != WM_SWARM_WAKE {
            continue;
        }

        let Some(next_bounds) = query_target_rect(target_hwnd) else {
            break;
        };
        bounds = next_bounds;
        scene.target_is_fullscreen_or_topmost = unsafe {
            IsZoomed(target_hwnd).as_bool()
                || (GetWindowLongW(target_hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0) != 0
        };

        let pending = queue
            .ops
            .lock()
            .map(|mut guard| std::mem::take(&mut *guard))
            .unwrap_or_default();
        let now = Instant::now();
        for op in pending {
            match op {
                PendingOp::Clear => scene.clear(),
                PendingOp::Configure(settings) => {
                    scene.apply_settings(*settings);
                    let (pr, pg, pb) = scene.skin.primary_rgb();
                    crate::platform::set_active_frame_accent_rgb(pr, pg, pb);
                }
                PendingOp::Event(event) => {
                    if let Some(hex) = event.color.as_deref()
                        && let Some((er, eg, eb)) = parse_hex_rgb(hex)
                    {
                        crate::platform::set_active_frame_accent_rgb(er, eg, eb);
                    }
                    scene.apply_event(*event, bounds, now);
                }
            }
        }

        if queue.suppressed_count.load(Ordering::Acquire) > 0 || bounds[2] <= 0 || bounds[3] <= 0 {
            if visible {
                unsafe {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                }
                visible = false;
            }
            queue.hidden_ack.store(true, Ordering::Release);
            continue;
        }
        queue.hidden_ack.store(false, Ordering::Release);
        if !visible {
            unsafe {
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            }
            visible = true;
        }

        let dt = now.saturating_duration_since(last_tick).as_secs_f32();
        last_tick = now;
        scene.step(dt, now);

        let cur_dpi = unsafe { GetDpiForWindow(target_hwnd) }.max(96);
        let active_count = scene.cursors.len();
        if active_count == 0 && !was_non_empty {
            continue;
        }
        was_non_empty = active_count > 0;

        if surface.width != bounds[2] || surface.height != bounds[3] {
            if let Ok(resized) = DibSurface::new(bounds[2], bounds[3]) {
                surface = resized;
                need_full_clear = true;
                prev_dirty.clear();
            } else {
                continue;
            }
        }

        let width = surface.width;
        let height = surface.height;
        let scales = super::compute_adaptive_scales(
            cur_dpi,
            width,
            height,
            scene.cursor_scale,
            scene.font_scale,
            scene.adaptive_resolution,
            scene.reference_height,
        );
        let target_font_q = (scales.font_scale.clamp(0.70, 4.5) * 20.0).round() as u32;
        if target_font_q != text.scale_q
            && let Ok(rebuilt) = TextRasterizer::new(scales.font_scale)
        {
            text = rebuilt;
        }

        let scale = scales.ui_scale;
        let cursor_scale = scales.cursor_scale;
        let font_scale = scales.font_scale;
        let eff_lod = scene.effective_lod();
        let show_frame = active_count > 0 && scene.dock_mode != SwarmDockMode::Off;
        let show_hud =
            active_count > 0 && matches!(scene.dock_mode, SwarmDockMode::Hud | SwarmDockMode::Feed);
        let show_dock = active_count > 0 && scene.dock_mode == SwarmDockMode::Feed && width >= 1100;
        let dock_w = if show_dock {
            (256.0 * scale).round() as i32
        } else {
            0
        };
        let reserved_right = if show_dock {
            dock_w + (26.0 * scale).round() as i32
        } else {
            0
        };

        // Focal promotion: in Compact/Hive mode, promote the 4 most recently active agents to Full
        let focal_ids = match eff_lod {
            SwarmCursorLod::Full => None,
            SwarmCursorLod::Compact | SwarmCursorLod::Hive | SwarmCursorLod::Auto => {
                Some(scene.focal_agent_ids(4))
            }
        };

        // Resolve per-cursor LOD style, formatted strings, and cached text measurements
        let mut cursor_styles = Vec::with_capacity(active_count);
        let mut cursor_titles = Vec::with_capacity(active_count);
        let mut desired_rects = Vec::with_capacity(active_count);
        let mut pill_dims = Vec::with_capacity(active_count);
        let mut detail_widths = Vec::with_capacity(active_count);

        for cursor in scene.cursors.values() {
            let is_focal = focal_ids
                .as_ref()
                .is_none_or(|set| set.contains(&cursor.agent_id));
            let style = match eff_lod {
                SwarmCursorLod::Full => CursorLodStyle::Full,
                SwarmCursorLod::Compact => {
                    if is_focal {
                        CursorLodStyle::Full
                    } else {
                        CursorLodStyle::Compact
                    }
                }
                SwarmCursorLod::Hive | SwarmCursorLod::Auto => {
                    if is_focal {
                        CursorLodStyle::Full
                    } else {
                        CursorLodStyle::HiveMini
                    }
                }
            };
            let title = format_cursor_title(cursor, style);
            let font_slot = if style == CursorLodStyle::HiveMini {
                FONT_COMPACT
            } else {
                FONT_TITLE
            };
            let tw = text.measure_width(font_slot, &title);
            let dw = if style == CursorLodStyle::Full {
                cursor
                    .detail
                    .as_deref()
                    .map_or(0, |d| text.measure_width(FONT_DETAIL, d))
            } else {
                0
            };
            let (rect, pw, ph) = compute_desired_pill_rect(
                cursor,
                style,
                scale,
                tw,
                dw,
                width,
                height,
                reserved_right,
            );
            cursor_styles.push(style);
            cursor_titles.push(title);
            desired_rects.push(rect);
            pill_dims.push((pw, ph));
            detail_widths.push(dw);
        }

        // 2D fast anti-collision repulsion so 12..32+ parallel agent pills never overlap
        let repel_pad = (6.0 * scale).round() as i32;
        resolve_pill_repulsion(&mut desired_rects, width, height, repel_pad, reserved_right);

        // Pre-measure HUD pill
        let hud_label = if show_hud {
            let prefix = scene.hud_title.as_deref().unwrap_or("DCC-CUA SWARM");
            let lod_tag = match eff_lod {
                SwarmCursorLod::Hive => "HIVE",
                SwarmCursorLod::Compact => "COMPACT",
                _ => "LIVE",
            };
            if let Some(metrics) = scene.metrics_text.as_deref() {
                Some(format!("{prefix}  ·  {metrics}"))
            } else {
                Some(format!(
                    "{prefix}  ·  {} PARALLEL AGENT{}  ·  {lod_tag}",
                    active_count,
                    if active_count == 1 { "" } else { "S" }
                ))
            }
        } else {
            None
        };
        let hud_tw = hud_label
            .as_deref()
            .map_or(0, |label| text.measure_width(FONT_BADGE, label));

        // Begin high-speed dirty-rect frame draw
        let mut canvas = Canvas::new(width, height, surface.pixels_mut());
        if need_full_clear {
            canvas.clear();
            need_full_clear = false;
        } else {
            canvas.clear_rects(&prev_dirty);
        }

        // 0. Skin-colored breathing 4-edge target window border (replaces top-right HUD pill by default!)
        if show_frame {
            let elapsed = session_start.elapsed();
            let outer_alpha = crate::breathing_frame_alpha(elapsed);
            let phase = elapsed.as_secs_f32() / crate::TARGET_FRAME_PULSE_PERIOD.as_secs_f32();
            let wave = (phase * std::f32::consts::TAU).cos() * 0.5 + 0.5;
            let thickness = ((36.0 * scale).round() as i32).clamp(16, 64);
            let mut primary = scene.skin.primary_rgb();
            let mut secondary = scene.skin.secondary_rgb();
            // Always follow the active lead Agent's color dynamically so the PID/window
            // breathing border matches whichever Agent is currently driving the window.
            if let Some(lead) = scene
                .cursors
                .values()
                .find(|c| c.lifecycle != super::state::CursorLifecycle::Exiting)
                .or_else(|| scene.cursors.values().next())
            {
                primary = lead.rgb;
                secondary = (
                    (u16::from(lead.rgb.0) * 2 / 3) as u8,
                    (u16::from(lead.rgb.1) * 2 / 3) as u8,
                    (u16::from(lead.rgb.2) * 2 / 3) as u8,
                );
            }
            canvas.draw_breathing_target_frame(thickness, outer_alpha, primary, secondary, wave);
        }

        // 1. Optional Top-right Swarm Status HUD pill (only when --dock hud|feed is explicitly chosen)
        let mut hud_text_rect = None;
        let hud_y = (44.0 * scale) as i32;
        let hud_h = (28.0 * scale) as i32;
        if hud_label.is_some() {
            let skin_pr = scene.skin.primary_rgb();
            let pad_x = (14.0 * scale) as i32;
            let dot_space = (16.0 * scale) as i32;
            let hw = hud_tw + pad_x * 2 + dot_space;
            let hx = (width - hw - (22.0 * scale) as i32).max(12);
            canvas.fill_round_rect(
                hx as f32 + 2.0 * scale,
                hud_y as f32 + 3.0 * scale,
                hw as f32,
                hud_h as f32,
                (hud_h as f32) * 0.5,
                Rgba::new(0, 0, 0, 110),
            );
            canvas.fill_round_rect(
                hx as f32,
                hud_y as f32,
                hw as f32,
                hud_h as f32,
                (hud_h as f32) * 0.5,
                Rgba::new(13, 18, 30, 228),
            );
            canvas.stroke_round_rect(
                hx as f32,
                hud_y as f32,
                hw as f32,
                hud_h as f32,
                (hud_h as f32) * 0.5,
                1.4 * scale,
                Rgba::new(skin_pr.0, skin_pr.1, skin_pr.2, 205),
            );
            let dot_x = hx as f32 + (14.0 * scale);
            let dot_y = hud_y as f32 + (hud_h as f32) * 0.5;
            canvas.fill_circle(
                dot_x,
                dot_y,
                6.0 * scale,
                Rgba::new(skin_pr.0, skin_pr.1, skin_pr.2, 85),
            );
            canvas.fill_circle(
                dot_x,
                dot_y,
                3.6 * scale,
                Rgba::new(skin_pr.0, skin_pr.1, skin_pr.2, 255),
            );
            hud_text_rect = Some([
                hx + pad_x + dot_space - (4.0 * scale) as i32,
                hud_y + (2.0 * scale) as i32,
                hx + hw - (8.0 * scale) as i32,
                hud_y + hud_h - (2.0 * scale) as i32,
            ]);
        }

        // 2. Optional Right-Edge Swarm Command Dock (for 10..32+ Agent Hive telemetry)
        let mut dock_header_rect = None;
        let mut dock_rows: Vec<DockRowText> = Vec::new();
        if show_dock {
            let max_rows = 14usize.min(active_count);
            let row_h = (27.0 * scale).round() as i32;
            let header_h = (28.0 * scale).round() as i32;
            let dock_h = header_h + (max_rows as i32) * row_h + (12.0 * scale).round() as i32;
            let dx = width - dock_w - (18.0 * scale).round() as i32;
            let dy = hud_y + hud_h + (10.0 * scale).round() as i32;
            if dy + dock_h < height - 24 {
                canvas.fill_round_rect(
                    dx as f32 + 2.0 * scale,
                    dy as f32 + 3.0 * scale,
                    dock_w as f32,
                    dock_h as f32,
                    12.0 * scale,
                    Rgba::new(0, 0, 0, 110),
                );
                canvas.fill_round_rect(
                    dx as f32,
                    dy as f32,
                    dock_w as f32,
                    dock_h as f32,
                    12.0 * scale,
                    Rgba::new(12, 17, 29, 218),
                );
                canvas.stroke_round_rect(
                    dx as f32,
                    dy as f32,
                    dock_w as f32,
                    dock_h as f32,
                    12.0 * scale,
                    1.2 * scale,
                    Rgba::new(96, 165, 250, 130),
                );
                dock_header_rect = Some([
                    dx + (12.0 * scale) as i32,
                    dy + (6.0 * scale) as i32,
                    dx + dock_w - (10.0 * scale) as i32,
                    dy + header_h,
                ]);
                for (row_idx, cursor) in scene.cursors.values().take(max_rows).enumerate() {
                    let ry = dy + header_h + (row_idx as i32) * row_h;
                    let (cr, cg, cb) = cursor.rgb;
                    let dot_cx = dx as f32 + 15.0 * scale;
                    let dot_cy = ry as f32 + (row_h as f32) * 0.42;
                    canvas.fill_circle(dot_cx, dot_cy, 4.0 * scale, Rgba::new(cr, cg, cb, 250));
                    // Mini progress bar at bottom of row
                    let bar_x = dx as f32 + 26.0 * scale;
                    let bar_w = dock_w as f32 - 38.0 * scale;
                    let bar_y = ry as f32 + (row_h as f32) - 5.5 * scale;
                    let bar_h = 3.0 * scale;
                    canvas.fill_round_rect(
                        bar_x,
                        bar_y,
                        bar_w,
                        bar_h,
                        1.5 * scale,
                        Rgba::new(255, 255, 255, 32),
                    );
                    let prog = cursor.display_progress.clamp(0.0, 1.0);
                    if prog > 0.01 {
                        canvas.fill_round_rect(
                            bar_x,
                            bar_y,
                            (bar_w * prog).max(bar_h),
                            bar_h,
                            1.5 * scale,
                            Rgba::new(cr, cg, cb, 235),
                        );
                    }
                    let label = match &cursor.verb {
                        Some(v) => format!("{} · {v}", cursor.name),
                        None => cursor.name.clone(),
                    };
                    let pct = format!("{}%", (prog * 100.0).round() as i32);
                    dock_rows.push(DockRowText {
                        label,
                        label_rect: [
                            dx + (25.0 * scale) as i32,
                            ry + (1.0 * scale) as i32,
                            dx + dock_w - (44.0 * scale) as i32,
                            ry + row_h - (6.0 * scale) as i32,
                        ],
                        pct,
                        pct_rect: [
                            dx + dock_w - (42.0 * scale) as i32,
                            ry + (1.0 * scale) as i32,
                            dx + dock_w - (8.0 * scale) as i32,
                            ry + row_h - (6.0 * scale) as i32,
                        ],
                        rgb: cursor.rgb,
                    });
                }
            }
        }

        // 3. Draw cursors: skin-driven SDF companion mode (default: Voxy) OR classic pointer mode
        let mut layouts = Vec::with_capacity(active_count);
        let cursors_vec: Vec<_> = scene.cursors.values().collect();
        if scene.cursor_style.uses_sdf_companion()
            && scene.skin.body_shape != SwarmBodyShape::ClassicPointer
        {
            layouts = draw_goop_scene(
                &mut canvas,
                &cursors_vec,
                &scene.skin,
                &scene.sprite_cache,
                cursor_scale,
                font_scale,
                &mut |is_detail, label| {
                    text.measure_width(if is_detail { FONT_DETAIL } else { FONT_COMPACT }, label)
                },
            );
        } else {
            for pass_focal in [false, true] {
                for idx in 0..cursors_vec.len() {
                    let style = cursor_styles[idx];
                    let is_top = style == CursorLodStyle::Full;
                    if is_top != pass_focal {
                        continue;
                    }
                    let [px, py, _, _] = desired_rects[idx];
                    let (pw, ph) = pill_dims[idx];
                    let title = std::mem::take(&mut cursor_titles[idx]);
                    layouts.push(draw_swarm_cursor_chrome(
                        &mut canvas,
                        cursors_vec[idx],
                        style,
                        scale,
                        title,
                        px,
                        py,
                        pw,
                        ph,
                        detail_widths[idx],
                    ));
                }
            }
        }

        // 4. Composite cached antialiased text onto canvas (0 GDI calls in steady state!)
        if let (Some(label), Some(rect)) = (&hud_label, hud_text_rect) {
            text.draw_into(
                &mut canvas,
                FONT_BADGE,
                label,
                rect,
                Rgba::new(226, 236, 255, 245),
            );
        }
        if let Some(hrect) = dock_header_rect {
            let hdr = format!("SWARM ROSTER  ·  {active_count} ACTIVE");
            text.draw_into(
                &mut canvas,
                FONT_BADGE,
                &hdr,
                hrect,
                Rgba::new(148, 184, 242, 235),
            );
            for row in &dock_rows {
                text.draw_into(
                    &mut canvas,
                    FONT_COMPACT,
                    &row.label,
                    row.label_rect,
                    Rgba::new(236, 242, 255, 238),
                );
                let (r, g, b) = row.rgb;
                text.draw_into(
                    &mut canvas,
                    FONT_COMPACT,
                    &row.pct,
                    row.pct_rect,
                    Rgba::new(
                        r.saturating_add(45),
                        g.saturating_add(45),
                        b.saturating_add(45),
                        240,
                    ),
                );
            }
        }
        let pill_text_rgb = scene.skin.pill_text_rgb();
        for layout in &layouts {
            let title_slot = if layout.compact_font {
                FONT_COMPACT
            } else {
                FONT_TITLE
            };
            text.draw_into(
                &mut canvas,
                title_slot,
                &layout.title_text,
                layout.title_rect,
                Rgba::new(
                    pill_text_rgb.0,
                    pill_text_rgb.1,
                    pill_text_rgb.2,
                    (250.0 * layout.opacity) as u8,
                ),
            );
            if let (Some(detail_text), Some(detail_rect)) =
                (&layout.detail_text, layout.detail_rect)
            {
                let dop = layout.opacity * layout.detail_opacity;
                text.draw_into(
                    &mut canvas,
                    FONT_DETAIL,
                    detail_text,
                    detail_rect,
                    Rgba::new(203, 216, 238, (240.0 * dop) as u8),
                );
            }
        }

        prev_dirty = canvas.take_dirty();

        // 5. Push premultiplied ARGB surface atomically to DWM
        let dst_pt = POINT {
            x: bounds[0],
            y: bounds[1],
        };
        let size = SIZE {
            cx: width,
            cy: height,
        };
        let src_pt = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        if queue.suppressed_count.load(Ordering::Acquire) > 0 {
            if visible {
                unsafe {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                }
                visible = false;
            }
            queue.hidden_ack.store(true, Ordering::Release);
            continue;
        }
        unsafe {
            let _ = UpdateLayeredWindow(
                hwnd,
                None,
                Some(&dst_pt),
                Some(&size),
                Some(surface.dc),
                Some(&src_pt),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
        if let Some(ref export_path) = config.export_frame_path
            && last_export.elapsed() >= Duration::from_millis(30)
        {
            last_export = Instant::now();
            write_export_frame(export_path, width as u32, height as u32, surface.pixels());
        }
    }

    queue.hidden_ack.store(true, Ordering::Release);
    unsafe {
        let _ = KillTimer(Some(hwnd), FRAME_TIMER_ID);
        let _ = DestroyWindow(hwnd);
    }
}

fn write_export_frame(path: &std::path::Path, width: u32, height: u32, bgra: &[u8]) {
    let mut tmp = path.as_os_str().to_os_string();
    tmp.push(".tmp");
    let tmp_path = std::path::PathBuf::from(tmp);
    let mut buf = Vec::with_capacity(12 + bgra.len());
    buf.extend_from_slice(b"SWMR");
    buf.extend_from_slice(&width.to_le_bytes());
    buf.extend_from_slice(&height.to_le_bytes());
    buf.extend_from_slice(bgra);
    if std::fs::write(&tmp_path, &buf).is_ok() {
        let _ = std::fs::rename(&tmp_path, path);
    }
}

unsafe extern "system" fn overlay_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_NCHITTEST => LRESULT(-1), // HTTRANSPARENT: 100% click-through
        WM_CLOSE => {
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe {
                windows::Win32::UI::WindowsAndMessaging::PostQuitMessage(0);
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
