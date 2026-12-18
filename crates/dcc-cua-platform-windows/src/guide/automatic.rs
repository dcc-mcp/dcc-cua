//! Automatic navigation has an independent scope and no caller-supplied coordinates.
use super::*;
use crate::workbench_ocr::{RecognitionError, recognize_bot_tiles};
use dcc_cua_protocol::guide::{NavigationProfile, RegionBounds};
use host::Host;
use navigation::NavigationHit;
use region::{bounds, rect};
use serde::Serialize;
use sha2::{Digest, Sha256};

mod consent;
mod host;
mod panel;
mod rail;
mod visual;
pub use consent::Proposal;
pub(super) mod structure;
mod trust;

pub fn presenter_live(owner: (u32, u64)) -> bool {
    trust::image(owner.0).is_some_and(|(path, birth)| {
        birth == owner.1
            && path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|name| {
                    ["dcc-mcp-desktop.exe", "dcc-buddy.exe", "DccBuddy.exe"]
                        .iter()
                        .any(|approved| name.eq_ignore_ascii_case(approved))
                })
    })
}

#[derive(Clone, Copy, Serialize, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    Target,
    RootStructure,
    ShellGeometry,
    GeometryChanged,
    FocusLost,
    Authorization,
    OverlayExclusion,
    Installation,
    Host,
    UiaUnavailable,
    WorkbenchUnverified,
    AreaUnverified,
    CardsUnverified,
    SensitiveContext,
    InputActive,
    Occluded,
    Ambiguous,
    Missing,
    OcrUnavailable,
    Changed,
    CrossProcessUnverified,
    Ineligible,
    Interrupted,
    Ready,
    Timeout,
    CueUnverified,
    Stale,
    NoVisibleForeign,
    ForeignOutsideArea,
    ForeignTooSmall,
    ForeignHierarchy,
    ForeignIdentity,
    ForeignImage,
    ForeignPath,
    ForeignSignature,
    ForeignParentChain,
    ForeignLineage,
}
impl From<windows::core::Error> for Reason {
    fn from(_: windows::core::Error) -> Self {
        Self::UiaUnavailable
    }
}

#[derive(Default, Serialize)]
pub struct Probe {
    #[serde(skip)]
    native_overlap: bool,
    #[serde(skip)]
    panel: Option<(u64, [i32; 4])>,
    pub has_same_process_child: bool,
    pub has_other_process_child: bool,
    pub compatible_web: bool,
    pub updated_web: bool,
    pub flutter: bool,
    pub uia_available: bool,
    pub workbench_selected: bool,
    pub workbench_landmark: bool,
    pub app_area_verified: bool,
    pub cards_verified: bool,
    pub child_origin_verified: bool,
    pub actionable_cards: bool,
    pub visible_foreign: bool,
    pub foreign_intersects: bool,
    pub foreign_sized: bool,
    pub foreign_nested: bool,
    pub foreign_parent_is_root_process: bool,
    pub foreign_creation_verified: bool,
    pub foreign_wxworkweb: bool,
    pub foreign_flutter: bool,
    pub foreign_install_verified: bool,
    pub foreign_signature_verified: bool,
    pub foreign_parent_chain_verified: bool,
    pub foreign_lineage_verified: bool,
    pub same_process_visible: bool,
    pub same_process_panel: bool,
    pub drawn_panel_bound: bool,
    pub drawn_panel_area: bool,
    pub same_process_multiple_panels: bool,
    pub same_process_rail: bool,
    pub uia_document: bool,
    pub uia_workbench_name: bool,
    pub uia_selected_item: bool,
    pub uia_application_list: bool,
    pub uia_same_process_cards: bool,
    pub confirmed_region_supported: bool,
    pub known_layout: bool,
    pub visual_grid_eligible: bool,
    #[serde(flatten)]
    shell: structure::Shell,
}

impl Probe {
    fn record_child(&mut self, other: &Self) {
        // Keep one candidate's complete chain. Never combine a publisher,
        // executable or parent check from different child windows.
        let rank = |p: &Self| {
            [
                p.foreign_lineage_verified,
                p.foreign_parent_chain_verified,
                p.foreign_signature_verified,
                p.foreign_install_verified,
                p.foreign_wxworkweb || p.foreign_flutter,
                p.foreign_creation_verified,
            ]
        };
        if rank(other) > rank(self) {
            self.foreign_creation_verified = other.foreign_creation_verified;
            self.foreign_wxworkweb = other.foreign_wxworkweb;
            self.foreign_flutter = other.foreign_flutter;
            self.foreign_install_verified = other.foreign_install_verified;
            self.foreign_signature_verified = other.foreign_signature_verified;
            self.foreign_parent_chain_verified = other.foreign_parent_chain_verified;
            self.foreign_lineage_verified = other.foreign_lineage_verified;
        }
    }

    fn failure(&self) -> Reason {
        if self.has_other_process_child
            && !(self.compatible_web || self.updated_web || self.flutter)
        {
            if !self.visible_foreign {
                return Reason::NoVisibleForeign;
            }
            if !self.foreign_intersects {
                return Reason::ForeignOutsideArea;
            }
            if !self.foreign_sized {
                return Reason::ForeignTooSmall;
            }
            if !self.foreign_parent_is_root_process {
                return Reason::ForeignHierarchy;
            }
            if !self.foreign_creation_verified {
                return Reason::ForeignIdentity;
            }
            if !self.foreign_wxworkweb && !self.foreign_flutter {
                return Reason::ForeignImage;
            }
            if !self.foreign_install_verified {
                return Reason::ForeignPath;
            }
            if !self.foreign_signature_verified {
                return Reason::ForeignSignature;
            }
            if !self.foreign_parent_chain_verified {
                return Reason::ForeignParentChain;
            }
            if !self.foreign_lineage_verified {
                return Reason::ForeignLineage;
            }
            return Reason::CrossProcessUnverified;
        }
        if !self.uia_available {
            Reason::UiaUnavailable
        } else if !self.workbench_selected && !self.workbench_landmark {
            Reason::WorkbenchUnverified
        } else {
            Reason::AreaUnverified
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
struct Identity {
    role: i32,
    rect: [i32; 4],
    id: Vec<i32>,
}

#[derive(PartialEq, Eq)]
struct Card {
    identity: Identity,
    hit: Option<NavigationHit>,
    // OCR cannot override a conflicting accessible name or help text.
    neutral: bool,
}

#[derive(PartialEq, Eq)]
struct Grid {
    host: Host,
    markers: Vec<Identity>,
    panel: Identity,
    cards: Vec<Card>,
    semantic: Option<usize>,
    area: [i32; 4],
    // Only a proposed custom-drawn area binds an additional client frame.
    proposed_client: Option<[i32; 4]>,
    panel_client: Option<[i32; 4]>,
}

#[derive(PartialEq, Eq)]
pub struct Evidence {
    grid: Grid,
    tile: [i32; 4],
    point: (i32, i32),
    visual: Option<crate::workbench_grid::GridHit>,
    // Input epoch from the one explicit shell confirmation. No event payload.
    consent_epoch: Option<u32>,
    // Process-private, ephemeral fingerprint of the verified application tiles.
    digest: Option<[u8; 32]>,
}
impl Evidence {
    pub fn page_current(&self) -> bool {
        self.grid.proposed_client.is_none()
            || consent::current(self.consent_epoch, consent::input_epoch())
    }
    pub fn bounds(&self) -> RegionBounds {
        bounds(self.tile)
    }
    pub fn source(&self) -> &'static str {
        if self.digest.is_some() {
            "local_ocr"
        } else {
            "semantic"
        }
    }
    pub fn point(&self) -> (i32, i32) {
        self.point
    }
    pub fn owns_point(&self, state: ExactWindowNativeState) -> bool {
        self.grid.host.owns_point(state, self.point())
    }
    pub fn cue_visible(&self, state: ExactWindowNativeState, owner: (u32, u64), cue: u64) -> bool {
        host::cue(state, owner, cue, self.tile)
    }
}

pub fn foreground(state: ExactWindowNativeState) -> bool {
    state_failure(state).is_none()
}

pub fn state_failure(state: ExactWindowNativeState) -> Option<Reason> {
    if state.process_id == 0 || state.window_handle == 0 {
        return Some(Reason::Target);
    }
    match exact_window_native_state(state.process_id, state.window_handle) {
        Ok(current) => compare_state(state, current),
        Err(_) => Some(Reason::Target),
    }
}

pub fn compare_state(
    state: ExactWindowNativeState,
    current: ExactWindowNativeState,
) -> Option<Reason> {
    if current.process_id != state.process_id
        || current.window_handle != state.window_handle
        || current.instance != state.instance
    {
        Some(Reason::Target)
    } else if !current.foreground {
        Some(Reason::FocusLost)
    } else if current != state {
        Some(Reason::GeometryChanged)
    } else {
        None
    }
}

#[derive(PartialEq, Eq)]
pub enum Candidate {
    Apps(Box<Evidence>),
    Rail(rail::Target),
    Panel(Box<panel::Target>),
}

impl Candidate {
    pub fn profile(&self) -> NavigationProfile {
        match self {
            Self::Rail(_) => NavigationProfile::WecomWorkbenchRail,
            Self::Panel(_) => NavigationProfile::WecomWorkbenchPanel,
            Self::Apps(_) => NavigationProfile::WecomWorkbenchRobotAuto,
        }
    }
    pub fn context(&self) -> &'static str {
        match self {
            Self::Rail(_) => "workbench_rail",
            Self::Panel(_) => "workbench_panel",
            Self::Apps(_) => "workbench_apps",
        }
    }
    pub fn page_current(&self) -> bool {
        match self {
            Self::Apps(e) => e.page_current(),
            Self::Rail(t) => t.current(),
            Self::Panel(t) => t.current(),
        }
    }
    pub fn source(&self) -> &'static str {
        match self {
            Self::Apps(e) => e.source(),
            Self::Rail(_) | Self::Panel(_) => "local_ocr",
        }
    }
    pub fn point(&self) -> (i32, i32) {
        match self {
            Self::Apps(e) => e.point(),
            Self::Rail(t) => t.point(),
            Self::Panel(t) => t.point,
        }
    }
    pub fn bounds(&self) -> RegionBounds {
        match self {
            Self::Apps(e) => e.bounds(),
            Self::Rail(t) => bounds(t.tile),
            Self::Panel(t) => bounds(t.tile),
        }
    }
    pub fn owns_point(&self, state: ExactWindowNativeState) -> bool {
        match self {
            Self::Apps(e) => e.owns_point(state),
            Self::Rail(t) => t.owns_point(state),
            Self::Panel(t) => t.owns_point(state),
        }
    }
    pub fn cue_visible(&self, state: ExactWindowNativeState, owner: (u32, u64), cue: u64) -> bool {
        match self {
            Self::Apps(e) => e.cue_visible(state, owner, cue),
            Self::Rail(t) => host::cue(state, owner, cue, t.tile),
            Self::Panel(t) => host::cue(state, owner, cue, t.tile),
        }
    }
    fn app(&self) -> Option<&Evidence> {
        match self {
            Self::Apps(e) => Some(e),
            Self::Rail(_) | Self::Panel(_) => None,
        }
    }
}

pub enum ResultKind {
    Probe(Probe, Reason),
    Refused(Reason),
    Hint(RegionBounds),
    Unique(Candidate),
    RailReport(rail::Report, Reason),
    PanelReport(panel::Report, Reason),
    Offer(Proposal),
}

pub enum Lookup {
    Rail { inspect_only: bool },
    Panel { inspect_only: bool },
    Probe,
    Observe { offer: bool },
    Confirm(Box<Proposal>),
    Repeat(std::sync::Arc<Candidate>),
}
impl Lookup {
    fn may_propose(&self) -> bool {
        match self {
            Self::Probe | Self::Confirm(_) => true,
            Self::Observe { offer } => *offer,
            Self::Rail { .. } | Self::Panel { .. } => false,
            Self::Repeat(old) => old.app().is_some_and(|e| e.grid.proposed_client.is_some()),
        }
    }
}

fn verify_grid(
    window: [i32; 4],
    panel: [i32; 4],
    tiles: &[[i32; 4]],
    dpi: u32,
) -> Result<[i32; 4], Reason> {
    if !(2..=48).contains(&tiles.len()) || dpi == 0 {
        return Err(Reason::CardsUnverified);
    }
    let mut edges = [i64::MAX, i64::MAX, i64::MIN, i64::MIN];
    let mut coverage = 0i64;
    let mut row = false;
    let dip = |n: i32| i64::from(n) * 96 / i64::from(dpi);
    for (i, &tile) in tiles.iter().enumerate() {
        let [x, y, w, h] = tile;
        if !hints::contains(window, tile)
            || !hints::contains(panel, tile)
            || !(48..=360).contains(&dip(w))
            || !(32..=280).contains(&dip(h))
        {
            return Err(Reason::CardsUnverified);
        }
        if tiles[..i]
            .iter()
            .any(|r| crate::occlusion::intersection(*r, tile).is_some())
        {
            return Err(Reason::Ambiguous);
        }
        let [x, y, w, h] = [x, y, w, h].map(i64::from);
        edges = [
            edges[0].min(x),
            edges[1].min(y),
            edges[2].max(x + w),
            edges[3].max(y + h),
        ];
        coverage += w * h;
        // Require an independent aligned peer, not an isolated link or text row.
        let mut adjacent = false;
        for (j, peer) in tiles.iter().enumerate() {
            let [px, py, pw, ph] = peer.map(i64::from);
            if j == i || (pw - w).abs() > w / 3 || (ph - h).abs() > h / 3 {
                continue;
            }
            if (py - y).abs() <= h / 4 && (px - x).abs() <= w * 2 {
                adjacent = true;
                row = true;
            }
            if (px - x).abs() <= w / 4 && (py - y).abs() <= h * 2 {
                adjacent = true;
            }
        }
        if !adjacent {
            return Err(Reason::CardsUnverified);
        }
    }
    let [x, y, right, bottom] = edges;
    let (w, h) = (right - x, bottom - y);
    if !row || w > 4096 || h > 4096 || w * h > 1_500_000 || coverage * 2 < w * h {
        return Err(Reason::CardsUnverified);
    }
    Ok([x as i32, y as i32, w as i32, h as i32])
}

impl From<region::protection::Block> for Reason {
    fn from(issue: region::protection::Block) -> Self {
        match issue {
            region::protection::Block::InputActive => Reason::InputActive,
            region::protection::Block::Occluded => Reason::Occluded,
        }
    }
}

fn authorize(
    state: ExactWindowNativeState,
    grid: &Grid,
    active: &dyn Fn() -> bool,
) -> Result<(), Reason> {
    if !active()
        || !grid.host.live(state)
        || grid.host.drawing_client() != grid.panel_client
        || grid
            .proposed_client
            .is_some_and(|expected| region::client(state).map(rect) != Some(expected))
    {
        return Err(Reason::Changed);
    }
    region::protection::check_visibility(state, bounds(grid.area), grid.host.child())?;
    region::same(state, active)
        .then_some(())
        .ok_or(Reason::Changed)
}

fn inspect(
    state: ExactWindowNativeState,
    active: &dyn Fn() -> bool,
    report: &mut Probe,
    lookup: &Lookup,
) -> Result<Grid, Reason> {
    if !region::same(state, active) {
        return Err(Reason::Target);
    }
    let client = region::client(state).ok_or(Reason::Target)?;
    let safe = region::inset(client, state.dpi).ok_or(Reason::AreaUnverified)?;
    let hosts = host::discover(state, rect(safe), report, active)?;
    // Fail closed before the first UIA query on an editing surface. This
    // preflight never replaces the full area checks before and after lookup.
    region::protection::preflight(state)?;
    let grid = structure::inspect(
        state,
        &hosts,
        rect(client),
        rect(safe),
        report,
        active,
        lookup,
    )?;
    authorize(state, &grid, active)?;
    region::protection::inspect(state, safe, Some(bounds(grid.area)), active)
        .map_err(|_| Reason::SensitiveContext)?;
    if let Some((pid, hwnd)) = grid.host.child() {
        region::protection::inspect_host(pid, hwnd, safe, Some(bounds(grid.area)), active)
            .map_err(|_| Reason::SensitiveContext)?;
    }
    authorize(state, &grid, active)?;
    report.confirmed_region_supported = grid.proposed_client.is_some();
    report.visual_grid_eligible = grid.cards.is_empty() && grid.proposed_client.is_none();
    Ok(grid)
}

fn resolve(
    state: ExactWindowNativeState,
    grid: Grid,
    prior: Option<&Evidence>,
    active: &dyn Fn() -> bool,
) -> Result<ResultKind, Reason> {
    if prior.is_some_and(|e| e.grid != grid) {
        return Err(Reason::Changed);
    }
    let (index, digest) = if let Some(index) = grid.semantic {
        (index, None)
    } else {
        let frame = region::client(state).ok_or(Reason::Target)?;
        let current = || {
            authorize(state, &grid, active).is_ok()
                && region::client(state) == Some(frame)
                && active()
        };
        let image = if let Some(panel) = grid.panel_client {
            if grid.proposed_client.is_none() {
                return Err(Reason::Ineligible);
            }
            region::capture::read_panel(
                state,
                frame,
                grid.host.hwnd,
                bounds(panel),
                bounds(grid.area),
                &current,
            )
        } else {
            region::capture::read(state, frame, bounds(grid.area), &current)
        }
        .ok_or(Reason::Occluded)?;
        if !current() {
            return Err(Reason::Changed);
        }
        let [left, top, width, height] = grid.area;
        let tiles: Vec<_> = grid
            .cards
            .iter()
            .map(|c| {
                let [x, y, w, h] = c.identity.rect;
                [x - left, y - top, w, h]
            })
            .collect();
        let digest: [u8; 32] = Sha256::digest(&*image).into();
        if prior.is_some_and(|old| old.digest != Some(digest)) {
            return Err(Reason::Changed);
        }
        if grid.cards.is_empty() {
            let hit = visual::lookup(&image, width, height, state.dpi, prior)?;
            drop(image);
            if !current() {
                return Err(Reason::Changed);
            }
            return visual::resolve(state, grid, hit, digest, prior, active);
        }
        let index = if let Some(old) = prior {
            // Re-prove the same app area and every pixel. Never OCR a different
            // page or issue an additional recognition on the delivery path.
            grid.cards
                .iter()
                .position(|c| c.identity.rect == old.tile)
                .ok_or(Reason::Changed)?
        } else {
            recognize_bot_tiles(&image, width as u32, height as u32, &tiles)
                .map_err(|e| match e {
                    RecognitionError::Ambiguous => Reason::Ambiguous,
                    RecognitionError::Invalid => Reason::SensitiveContext,
                    RecognitionError::Unavailable => Reason::OcrUnavailable,
                })?
                .ok_or(Reason::Missing)?
        };
        drop(image);
        if !current() {
            return Err(Reason::Changed);
        }
        (index, Some(digest))
    };
    let tile = grid.cards.get(index).ok_or(Reason::Changed)?;
    if digest.is_some() && !tile.neutral {
        return Err(Reason::Ineligible);
    }
    let Some(hit) = &tile.hit else {
        return Ok(ResultKind::Hint(bounds(tile.identity.rect)));
    };
    let evidence = Evidence {
        tile: tile.identity.rect,
        point: hit.point,
        visual: None,
        grid,
        digest,
        consent_epoch: None,
    };
    if prior.is_some_and(|p| p != &evidence) || !evidence.owns_point(state) || !active() {
        return Err(Reason::Changed);
    }
    Ok(ResultKind::Unique(Candidate::Apps(Box::new(evidence))))
}

pub fn query(
    state: ExactWindowNativeState,
    lookup: Lookup,
    active: &dyn Fn() -> bool,
) -> ResultKind {
    let Ok(_dpi) = ThreadDpiAwarenessGuard::per_monitor_v2() else {
        return ResultKind::Refused(Reason::Target);
    };
    match &lookup {
        Lookup::Rail { inspect_only } => return rail::query(state, active, *inspect_only, None),
        Lookup::Panel { inspect_only } => return panel::query(state, active, *inspect_only, None),
        Lookup::Repeat(old) => {
            if let Candidate::Rail(t) = old.as_ref() {
                return rail::query(state, active, false, Some(t));
            }
            if let Candidate::Panel(t) = old.as_ref() {
                return panel::query(state, active, false, Some(t));
            }
        }
        _ => {}
    }
    // Revoke the old area BEFORE querying the page or acquiring a client DC.
    let epoch = match &lookup {
        Lookup::Confirm(p) => p.epoch(),
        Lookup::Repeat(p) => p.app().and_then(|a| a.consent_epoch),
        _ => None,
    };
    if matches!(&lookup,Lookup::Repeat(p) if !p.page_current())
        || matches!(&lookup,Lookup::Confirm(p) if !p.unchanged())
    {
        return ResultKind::Refused(Reason::Changed);
    }
    let active = &|| active() && epoch.is_none_or(|value| consent::input_epoch() == Some(value));
    let mut report = Probe::default();
    let checked = inspect(state, active, &mut report, &lookup);
    if matches!(lookup, Lookup::Probe) {
        let reason = if report.confirmed_region_supported {
            report.failure()
        } else {
            checked.err().unwrap_or(Reason::Ready)
        };
        return ResultKind::Probe(report, reason);
    }
    checked
        .and_then(|g| match lookup {
            Lookup::Observe { offer: true } if g.proposed_client.is_some() => {
                Ok(ResultKind::Offer(Proposal::new(g)))
            }
            Lookup::Observe { .. } if g.proposed_client.is_none() => {
                resolve(state, g, None, active)
            }
            Lookup::Confirm(p) if p.matches(&g) => {
                resolve(state, g, None, &|| active() && p.unchanged())
            }
            Lookup::Repeat(prior) if prior.app().is_some_and(|a| a.grid == g) => {
                resolve(state, g, prior.app(), active)
            }
            _ => Err(Reason::Changed),
        })
        .unwrap_or_else(ResultKind::Refused)
}

#[cfg(test)]
mod tests;
