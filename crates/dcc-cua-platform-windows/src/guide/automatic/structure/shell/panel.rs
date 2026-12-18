//! A verified content child is distinct from an empty top-level shell.
//! It can offer a fixed region; it is not positive evidence of an app grid.
use super::*;
use crate::drawn_panel::{self, AccessiblePane, PanelPolicy};

impl Surface<'_> {
    pub(in crate::guide::automatic::structure) fn drawn_panel(
        &self,
        visible: &IUIAutomationElementArray,
        client: [i32; 4],
        safe: [i32; 4],
        report: &mut Probe,
    ) -> Result<Grid, Reason> {
        let state = self.q.state;
        if self.host.child().is_some() || !report.shell.can_propose_panel(report) {
            return Err(Reason::RootStructure);
        }
        let policy = PanelPolicy {
            allowed: safe,
            minimum_dip: [180, 120],
            margin_dip: 12,
            max_pixels: 1_500_000,
        };
        let mut candidate = None;
        // SAFETY: the caller supplies only filtered, cached children of the
        // exact UIA root. No names, document contents, or values are fetched.
        unsafe {
            let count = visible.Length()?;
            if !(1..=12).contains(&count) {
                return Err(Reason::RootStructure);
            }
            for i in 0..count {
                if !(self.active)() {
                    return Err(Reason::Interrupted);
                }
                let item = visible.GetElement(i)?;
                let Some(g) = self.q.geometry(&item)? else {
                    // Owned title/shadow windows cannot authorize a child.
                    // The separate coverage check still rejects occlusion.
                    continue;
                };
                let Some(intersection) = crate::occlusion::intersection(g.rect, safe) else {
                    continue;
                };
                if intersection[2] < 128 || intersection[3] < 96 {
                    continue;
                }
                if candidate.is_some() {
                    return Err(Reason::Ambiguous);
                }
                if ![UIA_PaneControlTypeId, UIA_GroupControlTypeId].contains(&g.role) {
                    return Err(Reason::Ineligible);
                }
                let handle = item.CachedNativeWindowHandle()?.0 as usize as u64;
                let (host, frame) = Host::panel(state, handle).ok_or(Reason::RootStructure)?;
                let process = u32::try_from(item.CachedProcessId()?).map_err(|_| Reason::Target)?;
                let pane = AccessiblePane {
                    process,
                    native_window: handle,
                    bounds: g.rect,
                };
                report.drawn_panel_bound = true;
                let proposal =
                    drawn_panel::propose(frame, pane, policy).ok_or(Reason::ShellGeometry)?;
                let area = proposal.region();
                if !visual::bounded_area(safe, area, state.dpi)
                    || !hints::contains(client, frame.client)
                    || !hints::contains(self.q.window, frame.client)
                {
                    return Err(Reason::AreaUnverified);
                }
                let marker = self.identity(&item)?;
                let root_id = navigation::identity(self.q.root)?.ok_or(Reason::RootStructure)?;
                if marker.id == root_id {
                    return Err(Reason::RootStructure);
                }
                let root = Identity {
                    role: self.q.root.CachedControlType()?.0,
                    rect: client,
                    id: root_id,
                };
                report.drawn_panel_area = true;
                candidate = Some(Grid {
                    host,
                    panel: marker.clone(),
                    markers: vec![root, marker],
                    cards: vec![],
                    semantic: None,
                    area,
                    proposed_client: Some(client),
                    panel_client: Some(frame.client),
                });
            }
        }
        candidate.ok_or(Reason::AreaUnverified)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_single_same_process_panel_can_only_be_a_proposal() {
        let mut report = Probe {
            known_layout: true,
            uia_available: true,
            same_process_visible: true,
            same_process_panel: true,
            ..Default::default()
        };
        report.shell.uia_content_panel = true;
        report.shell.uia_legacy_bridge = true;
        assert!(!report.shell.eligible(&report));
        assert!(report.shell.can_propose_panel(&report));
        assert!(!report.confirmed_region_supported && !report.app_area_verified);
        report.same_process_multiple_panels = true;
        assert!(!report.shell.can_propose_panel(&report));
        report.same_process_multiple_panels = false;
        report.visible_foreign = true;
        assert!(!report.shell.can_propose_panel(&report));
        report.visible_foreign = false;
        report.uia_document = true;
        assert!(!report.shell.can_propose_panel(&report));
        report.uia_document = false;
        report.shell.uia_nested_panel = true;
        assert!(!report.shell.can_propose_panel(&report));
        report.shell.uia_nested_panel = false;
        report.known_layout = false;
        assert!(!report.shell.can_propose_panel(&report));
    }
}
