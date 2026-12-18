//! A suggested area conveys no pixel permission. A user gesture on a dedicated
//! local, non-activating DCC Buddy button binds exactly this short-lived area.
use super::*;
use windows_sys::Win32::{
    Foundation::{HWND as Raw, POINT},
    UI::{
        Input::KeyboardAndMouse::{GetAsyncKeyState, GetLastInputInfo, LASTINPUTINFO, VK_LBUTTON},
        WindowsAndMessaging::*,
    },
};

pub(super) fn suggested_area(safe: [i32; 4], markers: &[Identity], dpi: u32) -> Option<[i32; 4]> {
    // Only propose an interior of the actual, visible native shell. The
    // eligibility envelope itself is never a crop, even after a gesture.
    let mut panels = markers
        .iter()
        .filter_map(|m| crate::occlusion::intersection(safe, m.rect))
        .filter(|r| r[2] >= safe[2] / 2 && r[3] >= safe[3] / 2);
    let [x, y, w, h] = panels.next()?;
    if panels.any(|r| r != [x, y, w, h]) || !(72..=480).contains(&dpi) {
        return None;
    }
    // At high DPI the nominal inset can exceed the same 1.5 MP budget as
    // the capture and grid stages. Tighten symmetrically before presentation,
    // never move or resize a proposal after the user has seen it.
    let dip = |n: i32| (n * dpi as i32 + 95) / 96;
    (dip(12)..=dip(48)).find_map(|inset| {
        let area = [
            x.checked_add(inset)?,
            y.checked_add(inset)?,
            w - 2 * inset,
            h - 2 * inset,
        ];
        visual::bounded_area(safe, area, dpi).then_some(area)
    })
}

#[test]
fn workbench_auto_proposal_keeps_large_dpi_frames_inside_the_pixel_budget() {
    let panel = Identity {
        id: vec![4],
        role: 1,
        rect: [-1800, 0, 1771, 1543],
    };
    let safe = [-1446, 257, 1393, 1214];
    let rect = suggested_area(safe, std::slice::from_ref(&panel), 144).unwrap();
    assert!(visual::bounded_area(safe, rect, 144));
    let margin = rect[0] - safe[0];
    assert!((19..=72).contains(&margin));
    assert_eq!(margin, rect[1] - safe[1]);
    assert_eq!(rect[2] + 2 * margin, safe[2]);
    assert_eq!(rect[3] + 2 * margin, safe[3]);
    assert_eq!(rect, suggested_area(safe, &[panel], 144).unwrap());
    let huge = Identity {
        id: vec![5],
        role: 1,
        rect: [0, 0, 3840, 2160],
    };
    assert!(suggested_area([800, 360, 2900, 1640], &[huge], 144).is_none());
}

pub(super) fn input_epoch() -> Option<u32> {
    let mut last = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    // Timestamp only. Never read the key, text or payload of an input event.
    (unsafe { GetLastInputInfo(&mut last) } != 0).then_some(last.dwTime)
}

pub struct Proposal {
    grid: Grid,
    receipt: Option<u32>,
}

impl Proposal {
    pub(super) fn new(grid: Grid) -> Self {
        Self {
            grid,
            receipt: None,
        }
    }
    pub fn bounds(&self) -> RegionBounds {
        bounds(self.grid.area)
    }
    pub(super) fn epoch(&self) -> Option<u32> {
        self.receipt
    }
    pub(super) fn matches(&self, grid: &Grid) -> bool {
        grid.proposed_client.is_some() && &self.grid == grid && self.unchanged()
    }
    pub(super) fn unchanged(&self) -> bool {
        current(self.receipt, input_epoch())
    }
    pub fn wait_for_button(
        &mut self,
        state: ExactWindowNativeState,
        owner: (u32, u64),
        cue: u64,
        live: &dyn Fn() -> bool,
    ) -> bool {
        use std::time::{Duration, Instant};
        let Ok(_dpi) = ThreadDpiAwarenessGuard::per_monitor_v2() else {
            return false;
        };
        let valid = || live() && foreground(state) && host::cue(state, owner, cue, self.grid.area);
        if self.receipt.is_some() || !valid() {
            return false;
        }
        let hwnd = cue as Raw;
        let Some(frame) = host::rect(hwnd) else {
            return false;
        };
        let Ok(binding) = crate::visible_capture::exact_window_instance_evidence(owner.0, cue)
        else {
            return false;
        };
        let mut gesture = Gesture::default();
        let start = Instant::now();
        while live() && start.elapsed() < Duration::from_secs(20) {
            if unsafe { GetForegroundWindow() } != state.window_handle as Raw
                || host::rect(hwnd) != Some(frame)
                || unsafe { IsWindowVisible(hwnd) } == 0
                || unsafe { GetWindow(hwnd, GW_OWNER) } != state.window_handle as Raw
            {
                return false;
            }
            // A primary-button state is used only to reject a down outside
            // the approved control, or prove down/up on that exact control.
            // No event stream, hook, pointer history or keyboard sampling.
            let down = unsafe { GetAsyncKeyState(i32::from(VK_LBUTTON)) } < 0;
            let pressed = gesture.pressed;
            if !down && !pressed {
                std::thread::sleep(Duration::from_millis(8));
                continue;
            }
            let mut point = POINT::default();
            if unsafe { GetCursorPos(&mut point) } == 0 {
                return false;
            }
            let inside = hints::contains(frame, [point.x, point.y, 1, 1])
                && unsafe { WindowFromPoint(point) } == hwnd;
            if down && !pressed && (start.elapsed() < Duration::from_millis(220) || !valid()) {
                return false;
            }
            match gesture.step(inside, down) {
                Some(false) => return false,
                Some(true) => {
                    let Some(epoch) = input_epoch() else {
                        return false;
                    };
                    if !valid()
                        || crate::visible_capture::exact_window_instance_evidence(owner.0, cue).ok()
                            != Some(binding)
                        || host::rect(hwnd) != Some(frame)
                        || input_epoch() != Some(epoch)
                    {
                        return false;
                    }
                    self.receipt = Some(epoch);
                    return true;
                }
                None => std::thread::sleep(Duration::from_millis(8)),
            }
        }
        false
    }
}

pub(super) fn current(expected: Option<u32>, observed: Option<u32>) -> bool {
    expected.is_some() && expected == observed
}

#[derive(Default)]
struct Gesture {
    pressed: bool,
}
impl Gesture {
    fn step(&mut self, inside: bool, down: bool) -> Option<bool> {
        if !inside && (down || self.pressed) {
            return Some(false);
        }
        if self.pressed && !down {
            return Some(true);
        }
        self.pressed = down;
        None
    }
}

#[test]
fn workbench_auto_requires_a_complete_local_gesture() {
    let mut gesture = Gesture::default();
    assert_eq!(gesture.step(true, false), None);
    assert_eq!(gesture.step(false, true), Some(false));
    let mut drag = Gesture::default();
    assert_eq!(drag.step(true, true), None);
    assert_eq!(drag.step(false, false), Some(false));
    assert_eq!(gesture.step(true, true), None);
    assert_eq!(gesture.step(true, false), Some(true));
}

#[test]
fn workbench_auto_rejects_page_input_before_reading_a_second_frame() {
    for (expected, observed, allowed) in [
        (None, None, false),
        (None, Some(7), false),
        (Some(7), None, false),
        (Some(7), Some(7), true),
        (Some(7), Some(8), false),
        (Some(u32::MAX), Some(0), false),
    ] {
        assert_eq!(current(expected, observed), allowed);
    }
}

#[test]
fn workbench_auto_proposal_is_conservative_and_requires_one_shell() {
    let safe = [-1100, 158, 720, 490];
    let mut markers = vec![Identity {
        id: vec![7],
        role: 1,
        rect: [-1320, 0, 980, 720],
    }];
    assert_eq!(
        suggested_area(safe, &markers, 144),
        Some([-1082, 176, 684, 454])
    );
    markers.push(Identity {
        id: vec![2],
        role: 1,
        rect: [-1050, 160, 400, 410],
    });
    assert!(suggested_area(safe, &markers, 144).is_none());
    assert!(suggested_area(safe, &[], 144).is_none());
}
