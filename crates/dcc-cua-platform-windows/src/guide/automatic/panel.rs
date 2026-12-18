//! A selected Workbench sidebar and one matching native content panel are
//! independent prerequisites. No coordinates or page claims come from clients.
use super::*;
use crate::{
    drawn_panel::{self, AccessiblePane, PanelPolicy},
    workbench_ocr::cards,
};
use windows_sys::Win32::Foundation::{HWND as Raw, POINT};
use windows_sys::Win32::UI::WindowsAndMessaging::WindowFromPoint;

#[derive(Default, Serialize)]
pub struct Report {
    unique_panel: bool,
    bounded_panel: bool,
    native_match: bool,
    controls_clear: bool,
    selected_rail: bool,
    panel_read: bool,
    #[serde(flatten)]
    recognition: cards::Checks,
}

#[derive(PartialEq, Eq)]
pub struct Target {
    rail: rail::Target,
    panel: (u64, [i32; 4]),
    host: Host,
    panel_client: [i32; 4],
    area: [i32; 4],
    digest: [u8; 32],
    pub(super) tile: [i32; 4],
    pub(super) point: (i32, i32),
}

impl Target {
    pub(super) fn current(&self) -> bool {
        self.rail.current()
    }
    pub(super) fn owns_point(&self, state: ExactWindowNativeState) -> bool {
        self.current()
            && self.host.live(state)
            && self.host.drawing_client() == Some(self.panel_client)
            && self.host.owns_point(state, self.point)
            && region::protection::check_visibility(
                state,
                bounds(self.area),
                Some((state.process_id, self.panel.0)),
            )
            .is_ok()
            && unsafe {
                WindowFromPoint(POINT {
                    x: self.point.0,
                    y: self.point.1,
                }) == self.panel.0 as Raw
            }
    }
}

fn area(client: [i32; 4], safe: [i32; 4], panel: [i32; 4], dpi: u32) -> Option<[i32; 4]> {
    let offset = i64::from(panel[0]) - i64::from(client[0]);
    if !hints::contains(client, panel)
        || offset * 96 < 96 * i64::from(dpi)
        || panel[2] < client[2] / 3
        || panel[3] < client[3] / 3
    {
        return None;
    }
    let marker = Identity {
        rect: panel,
        role: UIA_PaneControlTypeId.0,
        id: vec![],
    };
    let result = consent::suggested_area(safe, &[marker], dpi)?;
    (hints::contains(panel, result) && result != panel).then_some(result)
}

fn inspect(
    state: ExactWindowNativeState,
    active: &dyn Fn() -> bool,
    prior: Option<&Target>,
    report: &mut Report,
) -> Result<Target, Reason> {
    if !region::same(state, active) {
        return Err(Reason::Target);
    }
    region::protection::preflight(state)?;
    let client = region::client(state).ok_or(Reason::Target)?;
    let safe = region::inset(client, state.dpi).ok_or(Reason::AreaUnverified)?;
    let epoch = consent::input_epoch().ok_or(Reason::Interrupted)?;
    let still = || {
        active()
            && consent::input_epoch() == Some(epoch)
            && region::client(state) == Some(client)
            && region::same(state, active)
    };
    let mut native = Probe::default();
    let hosts = host::discover(state, rect(safe), &mut native, &still)?;
    if hosts.len() != 1
        || !native.known_layout
        || native.visible_foreign
        || native.same_process_multiple_panels
    {
        return Err(Reason::RootStructure);
    }
    let panel = native.panel.ok_or(Reason::AreaUnverified)?;
    report.unique_panel = true;
    let area = area(rect(client), rect(safe), panel.1, state.dpi).ok_or(Reason::ShellGeometry)?;
    report.bounded_panel = true;
    let (host, frame) = Host::panel(state, panel.0).ok_or(Reason::RootStructure)?;
    if host.frame != panel.1
        || prior.is_some_and(|t| {
            t.host != host || t.panel_client != frame.client || t.panel != panel || !t.current()
        })
    {
        return Err(Reason::Changed);
    }
    report.native_match = true;
    let trusted = Some((state.process_id, panel.0));
    region::protection::check_visibility(state, bounds(area), trusted)?;
    region::protection::inspect_panel(state, safe, bounds(area), panel, &still).map_err(|_| {
        if still() {
            Reason::SensitiveContext
        } else {
            Reason::Changed
        }
    })?;
    // inspect_panel matched the native handle and exact outer rectangle in a
    // single visible UIA pane. Bound all sampling to the child client itself.
    let identity = AccessiblePane {
        process: state.process_id,
        native_window: panel.0,
        bounds: panel.1,
    };
    let policy = PanelPolicy {
        allowed: rect(safe),
        minimum_dip: [180, 120],
        margin_dip: 12,
        max_pixels: 1_500_000,
    };
    let permitted = drawn_panel::propose(frame, identity, policy).ok_or(Reason::AreaUnverified)?;
    let area = permitted.region();
    if !hints::contains(rect(client), area) || prior.is_some_and(|t| t.area != area) {
        return Err(Reason::Changed);
    }
    region::protection::check_visibility(state, bounds(area), trusted)?;
    report.controls_clear = true;
    let mut sidebar = rail::Report::default();
    let rail = rail::inspect(state, &still, prior.map(|t| &t.rail), &mut sidebar)?;
    if prior.is_none() && !sidebar.highlighted() {
        return Err(Reason::WorkbenchUnverified);
    }
    report.selected_rail = true;
    let current = || {
        still()
            && rail.current()
            && host.live(state)
            && host.drawing_client() == Some(frame.client)
            && region::protection::check_visibility(state, bounds(area), trusted).is_ok()
    };
    let image = region::capture::read_panel(
        state,
        client,
        panel.0,
        bounds(frame.client),
        bounds(area),
        &current,
    )
    .ok_or_else(|| {
        if still() {
            Reason::Occluded
        } else {
            Reason::Changed
        }
    })?;
    report.panel_read = true;
    let digest: [u8; 32] = Sha256::digest(&*image).into();
    let (tile, point) = if let Some(old) = prior {
        if old.digest != digest {
            return Err(Reason::Changed);
        }
        (old.tile, old.point)
    } else {
        let ([x, y, w, h], (px, py)) = cards::recognize(
            &image,
            area[2] as u32,
            area[3] as u32,
            state.dpi,
            &mut report.recognition,
        )
        .map_err(|e| match e {
            RecognitionError::Invalid => Reason::CardsUnverified,
            RecognitionError::Ambiguous => Reason::Ambiguous,
            RecognitionError::Unavailable => Reason::OcrUnavailable,
        })?
        .ok_or(Reason::Missing)?;
        (
            [area[0] + x, area[1] + y, w, h],
            (area[0] + px, area[1] + py),
        )
    };
    drop(image);
    if !hints::contains(area, tile)
        || !hints::contains(tile, [point.0, point.1, 1, 1])
        || !current()
    {
        return Err(Reason::Changed);
    }
    let target = Target {
        rail,
        panel,
        area,
        host,
        panel_client: frame.client,
        tile,
        point,
        digest,
    };
    if !target.owns_point(state) || prior.is_some_and(|old| old != &target) {
        return Err(Reason::Changed);
    }
    Ok(target)
}

pub(super) fn query(
    state: ExactWindowNativeState,
    active: &dyn Fn() -> bool,
    inspect_only: bool,
    prior: Option<&Target>,
) -> ResultKind {
    let mut report = Report::default();
    let result = inspect(state, active, prior, &mut report);
    if inspect_only {
        return ResultKind::PanelReport(report, result.err().unwrap_or(Reason::Ready));
    }
    match result {
        Ok(t) => ResultKind::Unique(Candidate::Panel(Box::new(t))),
        Err(code) => ResultKind::Refused(code),
    }
}

#[test]
fn workbench_auto_panel_excludes_the_sidebar_and_the_window_frame() {
    let c = [-1900, 20, 1560, 1200];
    let safe = rect(region::inset(bounds(c), 144).unwrap());
    assert!(area(c, safe, c, 144).is_none());
    assert!(area(c, safe, [-1898, 20, 1500, 900], 144).is_none());
    assert!(area(c, safe, [-1700, 120, 1000, 800], 144).is_some());
    assert!(area(c, safe, [-1720, 120, 1900, 800], 144).is_none());
}
