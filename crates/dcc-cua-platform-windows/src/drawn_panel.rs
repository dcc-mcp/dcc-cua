//! Reconcile a custom-drawn native panel with an independent accessibility
//! provider. This module has no labels, program names, input or image APIs.
//! A result describes only the intersection eligible for a user proposal.
//! It is never sufficient evidence of a page or permission to sample pixels.

#[cfg(windows)]
pub use crate::workbench_grid::{GridError, GridHit, locate_grid_with};

/// Physical virtual-desktop pixels: left, top, width, height.
pub type Bounds = [i32; 4];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PanelPolicy {
    /// Hard limit supplied by the application profile, after excluding chrome.
    pub allowed: Bounds,
    pub minimum_dip: [u32; 2],
    pub margin_dip: u32,
    pub max_pixels: u32,
}

/// Identity is kept locally, never serialized. The adapter must collect these
/// facts from the scoped operating-system provider, not from caller parameters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PanelFrame {
    pub root: u64,
    pub window: u64,
    pub process: u32,
    pub process_birth: u64,
    pub thread: u32,
    pub class_hash: u64,
    pub dpi: u32,
    pub outer: Bounds,
    pub client: Bounds,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AccessiblePane {
    pub process: u32,
    pub native_window: u64,
    pub bounds: Bounds,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Proposal {
    frame: PanelFrame,
    pane: AccessiblePane,
    region: Bounds,
}

impl Proposal {
    pub fn region(self) -> Bounds {
        self.region
    }
    pub fn matches(self, frame: PanelFrame, pane: AccessiblePane, policy: PanelPolicy) -> bool {
        self.frame == frame && self.pane == pane && propose(frame, pane, policy) == Some(self)
    }
}

fn ends([x, y, w, h]: Bounds) -> Option<[i32; 2]> {
    if w <= 0 || h <= 0 {
        return None;
    }
    Some([x.checked_add(w)?, y.checked_add(h)?])
}

fn intersection(a: Bounds, b: Bounds) -> Option<Bounds> {
    let [ar, ab] = ends(a)?;
    let [br, bb] = ends(b)?;
    let x = a[0].max(b[0]);
    let y = a[1].max(b[1]);
    let r = [x, y, ar.min(br).checked_sub(x)?, ab.min(bb).checked_sub(y)?];
    ends(r)?;
    Some(r)
}

/// Return a strict, bounded interior only when both providers identify the
/// very same child. An accessible rectangle alone cannot identify a panel.
pub fn propose(frame: PanelFrame, pane: AccessiblePane, policy: PanelPolicy) -> Option<Proposal> {
    if frame.window == 0
        || frame.root == 0
        || frame.window == frame.root
        || frame.process == 0
        || frame.process_birth == 0
        || frame.thread == 0
        || frame.class_hash == 0
        || pane.native_window != frame.window
        || pane.process != frame.process
        || !(72..=480).contains(&frame.dpi)
        || !(pane.bounds == frame.outer || pane.bounds == frame.client)
        || intersection(frame.outer, frame.client)? != frame.client
        || policy.minimum_dip.contains(&0)
        || policy.max_pixels == 0
        || policy.margin_dip == 0
    {
        return None;
    }
    let [x, y, w, h] = intersection(policy.allowed, frame.client)?;
    let px = |n: u32| i32::try_from((u64::from(n) * u64::from(frame.dpi)).div_ceil(96)).ok();
    let inset = px(policy.margin_dip)?;
    let [min_w, min_h] = policy.minimum_dip;
    let width = px(min_w)?;
    let height = px(min_h)?;
    let budget = i64::from(policy.max_pixels.min(1_500_000));
    // Shrink in a fixed, deterministic manner before the proposal is shown.
    // A huge panel never falls back to an arbitrary small crop near its centre.
    let limit = px(policy.margin_dip.checked_mul(4)?.min(128))?;
    for pad in inset..=limit {
        let region = [
            x.checked_add(pad)?,
            y.checked_add(pad)?,
            w.checked_sub(2 * pad)?,
            h.checked_sub(2 * pad)?,
        ];
        if region[2] < width || region[3] < height {
            return None;
        }
        if region[2] <= 4096
            && region[3] <= 4096
            && i64::from(region[2]) * i64::from(region[3]) <= budget
        {
            return Some(Proposal {
                frame,
                pane,
                region,
            });
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    fn data() -> (PanelFrame, AccessiblePane, PanelPolicy) {
        let frame = PanelFrame {
            root: 1,
            window: 2,
            process: 3,
            process_birth: 4,
            thread: 5,
            class_hash: 6,
            dpi: 144,
            outer: [-1700, 40, 1400, 974],
            client: [-1692, 56, 1384, 950],
        };
        let pane = AccessiblePane {
            native_window: 2,
            process: 3,
            bounds: frame.outer,
        };
        let policy = PanelPolicy {
            allowed: [-1512, 150, 1250, 912],
            minimum_dip: [180, 120],
            margin_dip: 12,
            max_pixels: 1_500_000,
        };
        (frame, pane, policy)
    }
    #[test]
    fn multiple_profiles_reuse_the_same_geometry_without_claiming_input() {
        let (a, b, c) = data();
        let p = propose(a, b, c).unwrap();
        assert_eq!(p.region(), [-1494, 168, 1168, 820]);
        let small = PanelPolicy {
            allowed: [-1200, 200, 419, 310],
            minimum_dip: [64, 48],
            margin_dip: 4,
            max_pixels: 128000,
        };
        assert_eq!(
            propose(a, b, small).unwrap().region(),
            [-1194, 206, 407, 298]
        );
        assert!(!p.matches(a, b, small));
    }
    #[test]
    fn changed_or_conflicting_native_identity_is_not_a_match() {
        let (a, b, c) = data();
        let p = propose(a, b, c).unwrap();
        for different in [
            PanelFrame { root: 9, ..a },
            PanelFrame { window: 3, ..a },
            PanelFrame {
                process_birth: 5,
                ..a
            },
            PanelFrame { thread: 9, ..a },
            PanelFrame {
                class_hash: 44,
                ..a
            },
            PanelFrame { dpi: 120, ..a },
        ] {
            assert!(!p.matches(different, b, c));
        }
        for item in [
            AccessiblePane { process: 4, ..b },
            AccessiblePane {
                native_window: 0,
                ..b
            },
            AccessiblePane {
                bounds: [-1699, 40, 1400, 974],
                ..b
            },
        ] {
            assert!(propose(a, item, c).is_none());
        }
    }
    #[test]
    fn invalid_tiny_or_overflowing_bounds_never_expand() {
        let (a, b, c) = data();
        for bounds in [
            [0, 0, 1, 1],
            [i32::MAX, 0, 2, 3],
            [-1200, 100, 20, 20],
            [-1400, 200, -2, 600],
        ] {
            assert!(
                propose(
                    a,
                    b,
                    PanelPolicy {
                        allowed: bounds,
                        ..c
                    }
                )
                .is_none()
            );
        }
        assert!(
            propose(
                a,
                b,
                PanelPolicy {
                    margin_dip: u32::MAX,
                    ..c
                }
            )
            .is_none()
        );
        assert!(
            propose(
                a,
                b,
                PanelPolicy {
                    max_pixels: 100,
                    ..c
                }
            )
            .is_none()
        );
        assert!(
            propose(
                PanelFrame {
                    window: a.root,
                    ..a
                },
                b,
                c
            )
            .is_none()
        );
    }
}
