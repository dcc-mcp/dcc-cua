//! Read-only evidence for custom-drawn top-level clients. Negative evidence
//! may veto a proposal. No flag alone grants area access or input.
use super::*;
mod legacy;
mod panel;

#[derive(Default, Serialize)]
pub(in crate::guide::automatic) struct Shell {
    shell_outer_normalized: bool,
    uia_owned_title_bar: bool,
    uia_owned_shadow: bool,
    uia_root_frame_verified: bool,
    uia_single_shell: bool,
    uia_multiple_panels: bool,
    uia_content_panel: bool,
    uia_inset_panel: bool,
    uia_rail: bool,
    uia_nested_panel: bool,
    uia_legacy_bridge: bool,
    uia_workbench_alias: bool,
    uia_workbench_id: bool,
    uia_app_area_alias: bool,
    uia_app_area_id: bool,
    uia_grid: bool,
    uia_nav_container: bool,
    uia_bot_alias: bool,
}

impl Shell {
    pub(super) fn eligible(&self, report: &Probe) -> bool {
        !report.same_process_visible && self.unambiguous(report)
    }
    pub(super) fn can_propose_panel(&self, report: &Probe) -> bool {
        self.unambiguous(report)
            && report.same_process_visible
            && report.same_process_panel
            && !report.same_process_multiple_panels
            && !report.workbench_selected
            && self.uia_content_panel
            && self.uia_legacy_bridge
            && !self.uia_nested_panel
    }
    fn unambiguous(&self, report: &Probe) -> bool {
        report.known_layout
            && report.uia_available
            && !report.visible_foreign
            && !report.uia_document
            && !report.uia_same_process_cards
            && !report.workbench_landmark
            && !report.uia_workbench_name
            && !report.uia_selected_item
            && !report.uia_application_list
            && !self.uia_bot_alias
            && !self.uia_workbench_alias
            && !self.uia_app_area_alias
            && !self.uia_app_area_id
            && !self.uia_workbench_id
            && !self.uia_grid
            && !self.uia_nav_container
    }
    fn panel(&mut self, window: [i32; 4], safe: [i32; 4], r: [i32; 4], dpi: u32) {
        if !hints::contains(window, r) || dpi == 0 {
            return;
        }
        let [x, y, w, h] = window.map(i64::from);
        let [left, top, width, height] = r.map(i64::from);
        let dip = |v: i64| v * i64::from(dpi) / 96;
        self.uia_single_shell |= left - x <= dip(16)
            && top - y <= dip(64)
            && w - width <= dip(32)
            && h - height <= dip(96);
        self.uia_content_panel |= left - x >= dip(44) && width * 3 >= w && height * 3 >= h;
        self.uia_inset_panel |=
            width >= dip(180) && height >= dip(120) && r != safe && hints::contains(safe, r);
        self.uia_rail |=
            left - x <= dip(32) && width <= dip(160) && width * 4 <= w && height * 3 >= h;
    }
}

const WORKBENCH: &[&str] = &["工作台", "企业微信工作台"];
const APPLICATIONS: &[&str] = &[
    "应用列表",
    "工作台应用",
    "全部应用",
    "企业应用",
    "常用应用",
    "工作台应用区",
];

#[test]
fn workbench_auto_proposal_requires_a_known_shell_and_no_conflicting_surface() {
    let mut p = Probe {
        uia_available: true,
        known_layout: true,
        ..Probe::default()
    };
    assert!(p.shell.eligible(&p));
    p.shell.uia_bot_alias = true;
    assert!(!p.shell.eligible(&p));
    p.shell.uia_bot_alias = false;
    p.visible_foreign = true;
    assert!(!p.shell.eligible(&p));
    p.visible_foreign = false;
    p.known_layout = false;
    assert!(!p.shell.eligible(&p));
    p.known_layout = true;
    p.uia_document = true;
    assert!(!p.shell.eligible(&p));
}

fn project_outer(
    outer: [i32; 4],
    visible: [i32; 4],
    client: [i32; 4],
    safe: [i32; 4],
    raw: [i32; 4],
) -> Result<[i32; 4], Reason> {
    if raw != outer || !hints::contains(outer, visible) || !hints::contains(outer, client) {
        return Err(Reason::ShellGeometry);
    }
    let interior = crate::occlusion::intersection(client, visible).ok_or(Reason::ShellGeometry)?;
    if !hints::contains(interior, safe) {
        return Err(Reason::ShellGeometry);
    }
    Ok(interior)
}

#[test]
fn workbench_auto_projects_only_exact_shell_into_stable_client() {
    let outer = [0, 0, 1280, 800];
    let visible = [8, 0, 1264, 792];
    let client = [8, 32, 1264, 760];
    let safe = [268, 180, 960, 540];
    assert_eq!(
        project_outer(outer, visible, client, safe, outer),
        Ok(client)
    );
    assert_eq!(
        project_outer(outer, visible, outer, safe, outer),
        Ok(visible)
    );
    for raw in [
        [0, 0, 1279, 800],
        [7, 0, 80, 24],
        [-1, 0, 1281, 800],
        [0, 1, 1280, 799],
    ] {
        assert_eq!(
            project_outer(outer, visible, client, safe, raw),
            Err(Reason::ShellGeometry)
        );
    }
    for bad in [[0, 0, 1280, 800], [7, 35, 412, 428], [1020, 180, 460, 280]] {
        assert_eq!(
            project_outer(outer, visible, client, bad, outer),
            Err(Reason::ShellGeometry)
        );
    }
    assert_eq!(
        project_outer(outer, visible, [-1, 32, 1264, 760], safe, outer),
        Err(Reason::ShellGeometry)
    );
    let shift = |[x, y, w, h]: [i32; 4]| [x - 1600, y - 100, w, h];
    assert_eq!(
        project_outer(
            shift(outer),
            shift(visible),
            shift(client),
            shift(safe),
            shift(outer)
        ),
        Ok(shift(client))
    );
}

impl Surface<'_> {
    // Only the single outer pane of a known, otherwise empty native shell
    // can differ from the DWM frame. Preserve its original identity as well
    // as the projected one. Never project a card, app panel or child HWND.
    pub(super) fn shell_markers(
        &self,
        visible: &IUIAutomationElementArray,
        client: [i32; 4],
        safe: [i32; 4],
        report: &mut Shell,
    ) -> Result<(Vec<Identity>, Vec<Identity>), Reason> {
        if self.host.child().is_some() {
            return Err(Reason::RootStructure);
        }
        let outer = self.q.state.bounds.ok_or(Reason::ShellGeometry)?;
        let mut markers = Vec::new();
        let mut projected = Vec::new();
        // SAFETY: exact same root and PID, same cached interface on the MTA.
        unsafe {
            let count = visible.Length()?;
            for i in 0..count {
                if !(self.active)() {
                    return Err(Reason::Interrupted);
                }
                let item = visible.GetElement(i)?;
                if self.q.geometry(&item)?.is_some() {
                    let id = self.identity(&item)?;
                    markers.push(id.clone());
                    projected.push(id);
                    continue;
                }
                // The legacy bridge can expose two owned decorations as direct
                // UIA panes. Never project either of them into the application.
                if count == 2 && report.uia_legacy_bridge && !report.uia_nested_panel {
                    return self.decorated_shell(visible, client, safe, report);
                }
                let hwnd = item.CachedNativeWindowHandle()?.0 as usize as u64;
                let role = item.CachedControlType()?;
                if count != 1
                    || (hwnd != 0 && hwnd != self.host.hwnd)
                    || ![UIA_PaneControlTypeId, UIA_GroupControlTypeId].contains(&role)
                {
                    return Err(Reason::RootStructure);
                }
                let q = hints::Query {
                    window: outer,
                    ..self.q
                };
                let g = q.geometry(&item)?.ok_or(Reason::ShellGeometry)?;
                let rect = project_outer(outer, self.q.window, client, safe, g.rect)?;
                let raw = Identity {
                    rect: g.rect,
                    role: g.role.0,
                    id: navigation::identity(&item)?.ok_or(Reason::RootStructure)?,
                };
                projected.push(Identity {
                    rect,
                    ..raw.clone()
                });
                markers.push(raw);
                report.shell_outer_normalized = true;
                report.panel(self.q.window, safe, rect, self.q.state.dpi);
            }
        }
        Ok((markers, projected))
    }

    pub(super) fn diagnose_shell(
        &self,
        visible: &IUIAutomationElementArray,
        safe: [i32; 4],
        report: &mut Shell,
    ) -> Result<(), Reason> {
        let u = self.q.uia;
        let root = self.q.root;
        // SAFETY: same verified HWND, MTA and visibility/PID constraints as
        // the native locator. Limit geometry inspection to direct panels.
        unsafe {
            let count = visible.Length()?;
            report.uia_multiple_panels = count > 1;
            let panels = any(
                u,
                UIA_ControlTypePropertyId,
                [
                    UIA_PaneControlTypeId,
                    UIA_GroupControlTypeId,
                    UIA_TabControlTypeId,
                    UIA_CustomControlTypeId,
                    UIA_DocumentControlTypeId,
                ]
                .map(|v| VARIANT::from(v.0)),
            )?;
            for i in 0..count.min(12) {
                let item = visible.GetElement(i)?;
                if let Some(g) = self.q.geometry(&item)? {
                    report.panel(self.q.window, safe, g.rect, self.q.state.dpi);
                }
                if !report.uia_nested_panel {
                    report.uia_nested_panel =
                        self.find(&item, TreeScope_Children, &panels)?.Length()? > 0;
                }
            }
            report.uia_single_shell &= count == 1;
            let any_match = |test: &IUIAutomationCondition| -> Result<bool, Reason> {
                if !(self.active)() {
                    return Err(Reason::Interrupted);
                }
                Ok(self.find(root, TreeScope_Subtree, test)?.Length()? > 0)
            };
            let has = |key, labels: &[&str]| -> Result<bool, Reason> {
                any_match(&any(u, key, labels.iter().copied().map(VARIANT::from))?)
            };
            let alias = |labels: &[&str]| -> Result<bool, Reason> {
                Ok(has(UIA_HelpTextPropertyId, labels)?
                    || has(UIA_LegacyIAccessibleNamePropertyId, labels)?)
            };
            // A legacy provider can cover an entire document. Only diagnose
            // the root itself, never collect arbitrary legacy descendants.
            report.uia_legacy_bridge = self
                .find(
                    root,
                    TreeScope_Element,
                    &u.CreatePropertyCondition(
                        UIA_IsLegacyIAccessiblePatternAvailablePropertyId,
                        &true.into(),
                    )?,
                )?
                .Length()?
                == 1;
            report.uia_workbench_alias = alias(WORKBENCH)?;
            report.uia_workbench_id = has(
                UIA_AutomationIdPropertyId,
                &[
                    "Workbench",
                    "workbench",
                    "WorkBench",
                    "WorkbenchPage",
                    "WorkbenchView",
                ],
            )?;
            report.uia_app_area_alias =
                has(UIA_NamePropertyId, APPLICATIONS)? || alias(APPLICATIONS)?;
            report.uia_app_area_id = has(
                UIA_AutomationIdPropertyId,
                &[
                    "AppList",
                    "app_list",
                    "AppGrid",
                    "WorkbenchAppList",
                    "WorkbenchApps",
                ],
            )?;
            report.uia_bot_alias =
                has(UIA_NamePropertyId, &["智能机器人"])? || alias(&["智能机器人"])?;
            report.uia_grid = any_match(&any(
                u,
                UIA_ControlTypePropertyId,
                [
                    UIA_ListControlTypeId,
                    UIA_DataGridControlTypeId,
                    UIA_TableControlTypeId,
                ]
                .map(|id| VARIANT::from(id.0)),
            )?)?;
            report.uia_nav_container = any_match(&any(
                u,
                UIA_ControlTypePropertyId,
                [UIA_TabControlTypeId, UIA_ToolBarControlTypeId].map(|id| VARIANT::from(id.0)),
            )?)?;
        }
        Ok(())
    }
}

#[test]
fn workbench_auto_shell_classifies_geometry_without_inference() {
    let window = [-1200, 20, 1000, 720];
    let safe = [-1000, 180, 780, 490];
    let mut report = Shell::default();
    report.panel(window, safe, window, 96);
    assert!(
        report.uia_single_shell
            && !report.uia_content_panel
            && !report.uia_rail
            && !report.uia_inset_panel
    );
    report.panel(window, safe, [-1190, 30, 75, 680], 96);
    assert!(report.uia_rail && !report.uia_content_panel);
    report.panel(window, safe, [-990, 200, 650, 410], 144);
    assert!(report.uia_content_panel && report.uia_inset_panel);
}
