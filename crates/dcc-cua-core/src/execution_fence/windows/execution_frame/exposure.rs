use super::*;
use windows::Win32::Graphics::Dwm::DWMWA_CLOAKED;
use windows::Win32::UI::WindowsAndMessaging::{
    GW_HWNDNEXT, GWL_EXSTYLE, GetTopWindow, GetWindow, GetWindowLongPtrW, IsIconic, WS_EX_TOPMOST,
};

// Retain only the presenter's instance and sample bands. Every input fence
// checks them against the current native z-order, including cached placements.
#[derive(Clone, Copy)]
pub(in crate::execution_fence::windows) struct Exposure {
    window: usize,
    instance: usize,
    bands: [RECT; 4],
    expected: RECT,
}

impl Exposure {
    pub(super) fn new(
        window: &OverlayWindow,
        placement: Placement,
        monitor: MonitorGeometry,
        depth: i32,
    ) -> Self {
        let rect = |x: i32, y: i32, width: i32, height: i32| RECT {
            left: x,
            top: y,
            right: x.saturating_add(width),
            bottom: y.saturating_add(height),
        };
        let (bands, expected) = match placement {
            Placement::Edge([x, y, w, h]) => ([rect(x, y, w, h); 4], rect(x, y, w, h)),
            Placement::Ring(g) => {
                let left = g.x.saturating_sub(depth);
                let top = g.y.saturating_sub(depth);
                let right = g.x.saturating_add(g.width);
                let bottom = g.y.saturating_add(g.height);
                (
                    [
                        rect(left, g.y, depth, g.height),
                        rect(right, g.y, depth, g.height),
                        rect(g.x, top, g.width, depth),
                        rect(g.x, bottom, g.width, depth),
                    ],
                    RECT {
                        left,
                        top,
                        right: right.saturating_add(depth),
                        bottom: bottom.saturating_add(depth),
                    },
                )
            }
        };
        let bands = bands.map(|b| {
            let left = b.left.max(monitor.left);
            let right = b.right.min(monitor.right);
            let top = b.top.max(monitor.top);
            let bottom = b.bottom.min(monitor.bottom);
            if left >= right || top >= bottom {
                return RECT::default();
            }
            let width = right.saturating_sub(left);
            let height = bottom.saturating_sub(top);
            let w = width.min(24);
            let h = height.min(24);
            rect(left + (width - w) / 2, top + (height - h) / 2, w, h)
        });
        Self {
            window: window.0.0 as usize,
            instance: window.1,
            bands,
            expected,
        }
    }

    pub(in crate::execution_fence::windows) fn exposed(self) -> bool {
        // The renderer records monitor and band rectangles in physical pixels.
        // An input worker can arrive with a different thread DPI context.
        let Ok(_awareness) = ThreadDpiAwareness::enter() else {
            return false;
        };
        let window = HWND(self.window as *mut _);
        let mut bounds = RECT::default();
        if !unsafe { IsWindowVisible(window) }.as_bool()
            || unsafe { GetPropW(window, OVERLAY_INSTANCE_PROP) }.0 as usize != self.instance
            || unsafe { GetWindowRect(window, &mut bounds) }.is_err()
            || bounds != self.expected
        {
            return false;
        }
        let mut exposed = self.bands.map(|b| b.left < b.right && b.top < b.bottom);
        let mut next = unsafe { GetTopWindow(None) };
        // Match visible_capture::MAX_ROOT_WINDOWS (4_096): real Windows
        // workstations routinely hold 500+ hidden/IME/tool top-level HWNDs
        // ahead of a normal foreground window in GetTopWindow z-order.
        for _ in 0..4_096 {
            let Ok(root) = next else { return false };
            if root == window {
                return exposed.iter().any(|value| *value);
            }
            if unsafe { IsWindowVisible(root) }.as_bool() && !unsafe { IsIconic(root) }.as_bool() {
                // Passive click-through layered overlays (e.g., NVIDIA Overlay,
                // transparent desktop assistants) do not visually occlude the
                // exterior execution frame edge.
                let ex_style = unsafe { GetWindowLongPtrW(root, GWL_EXSTYLE) } as u32;
                let click_through = ex_style & (WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0)
                    == (WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0)
                    && (ex_style & (WS_EX_NOACTIVATE.0 | WS_EX_TOPMOST.0) != 0);
                if click_through {
                    next = unsafe { GetWindow(root, GW_HWNDNEXT) };
                    continue;
                }
                // Fast zero-IPC bounding-box rejection: DWM extended frame
                // bounds are contained within GetWindowRect. Skip synchronous
                // dwm.exe ALPC calls (DWMWA_CLOAKED / DWMWA_EXTENDED_FRAME_BOUNDS)
                // for unrelated desktop windows that cannot intersect any
                // remaining exposed exterior band.
                let mut raw_rect = RECT::default();
                let have_raw = unsafe { GetWindowRect(root, &mut raw_rect) }.is_ok();
                if have_raw
                    && !exposed.iter().zip(self.bands).any(|(&vis, band)| {
                        vis && raw_rect.left < band.right
                            && raw_rect.right > band.left
                            && raw_rect.top < band.bottom
                            && raw_rect.bottom > band.top
                    })
                {
                    next = unsafe { GetWindow(root, GW_HWNDNEXT) };
                    continue;
                }
                let mut cloaked = 0_u32;
                if unsafe {
                    DwmGetWindowAttribute(
                        root,
                        DWMWA_CLOAKED,
                        (&raw mut cloaked).cast(),
                        std::mem::size_of::<u32>() as u32,
                    )
                }
                .is_ok()
                    && cloaked != 0
                {
                    next = unsafe { GetWindow(root, GW_HWNDNEXT) };
                    continue;
                }
                let mut above = raw_rect;
                if unsafe {
                    DwmGetWindowAttribute(
                        root,
                        DWMWA_EXTENDED_FRAME_BOUNDS,
                        (&raw mut above).cast(),
                        std::mem::size_of::<RECT>() as u32,
                    )
                }
                .is_err()
                    && !have_raw
                {
                    return false;
                }
                for (visible, band) in exposed.iter_mut().zip(self.bands) {
                    if above.left < band.right
                        && above.right > band.left
                        && above.top < band.bottom
                        && above.bottom > band.top
                    {
                        *visible = false;
                    }
                }
                if exposed.iter().all(|value| !*value) {
                    return false;
                }
            }
            next = unsafe { GetWindow(root, GW_HWNDNEXT) };
        }
        false
    }
}
