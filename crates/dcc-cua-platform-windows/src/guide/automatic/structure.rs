//! The probe and delivery paths share the same scoped native predicates.
use super::*;
use windows::core::Result as ComResult;
mod shell;
pub(super) use shell::Shell;

fn any(
    u: &IUIAutomation2,
    property: UIA_PROPERTY_ID,
    values: impl IntoIterator<Item = VARIANT>,
) -> ComResult<IUIAutomationCondition> {
    let mut values = values.into_iter();
    unsafe {
        let mut condition =
            u.CreatePropertyCondition(property, &values.next().expect("fixed nonempty set"))?;
        for v in values {
            condition =
                u.CreateOrCondition(&condition, &u.CreatePropertyCondition(property, &v)?)?;
        }
        Ok(condition)
    }
}

fn named(
    u: &IUIAutomation2,
    names: &[&str],
    kinds: &[UIA_CONTROLTYPE_ID],
) -> ComResult<IUIAutomationCondition> {
    unsafe {
        u.CreateAndCondition(
            &any(
                u,
                UIA_ControlTypePropertyId,
                kinds.iter().map(|v| v.0.into()),
            )?,
            &any(u, UIA_NamePropertyId, names.iter().map(|v| (*v).into()))?,
        )
    }
}

pub(in crate::guide) fn page_landmark(u: &IUIAutomation2) -> ComResult<IUIAutomationCondition> {
    named(
        u,
        &["工作台", "企业微信工作台"],
        &[UIA_DocumentControlTypeId, UIA_TabControlTypeId],
    )
}
pub(in crate::guide) fn app_panel(u: &IUIAutomation2) -> ComResult<IUIAutomationCondition> {
    named(
        u,
        &[
            "应用列表",
            "工作台应用",
            "全部应用",
            "企业应用",
            "常用应用",
            "工作台应用区",
        ],
        &[
            UIA_ListControlTypeId,
            UIA_DataGridControlTypeId,
            UIA_ToolBarControlTypeId,
            UIA_GroupControlTypeId,
            UIA_PaneControlTypeId,
            UIA_CustomControlTypeId,
        ],
    )
}
pub(in crate::guide) fn card_role(u: &IUIAutomation2) -> ComResult<IUIAutomationCondition> {
    unsafe {
        let kind = any(
            u,
            UIA_ControlTypePropertyId,
            [
                UIA_ButtonControlTypeId,
                UIA_HyperlinkControlTypeId,
                UIA_ListItemControlTypeId,
                UIA_CustomControlTypeId,
            ]
            .map(|k| VARIANT::from(k.0)),
        )?;
        u.CreateAndCondition(&kind, &workbench::actionable(u)?)
    }
}

pub(in crate::guide) fn unqualified_entry(u: &IUIAutomation2) -> ComResult<IUIAutomationCondition> {
    // A control may have the right display name and a different accessible
    // action. Require positive agreement or an explicitly empty qualifier.
    unsafe {
        let permitted = |id| any(u, id, ["", "智能机器人"].map(VARIANT::from));
        let no_legacy = u.CreatePropertyCondition(
            UIA_IsLegacyIAccessiblePatternAvailablePropertyId,
            &false.into(),
        )?;
        u.CreateAndCondition(
            &permitted(UIA_HelpTextPropertyId)?,
            &u.CreateOrCondition(&no_legacy, &permitted(UIA_LegacyIAccessibleNamePropertyId)?)?,
        )
    }
}

struct Surface<'a> {
    q: hints::Query<'a>,
    host: Host,
    cache: &'a IUIAutomationCacheRequest,
    active: &'a dyn Fn() -> bool,
}
impl Surface<'_> {
    fn find(
        &self,
        root: &IUIAutomationElement,
        scope: TreeScope,
        test: &IUIAutomationCondition,
    ) -> Result<IUIAutomationElementArray, Reason> {
        if !(self.active)() {
            return Err(Reason::Interrupted);
        }
        let u = self.q.uia;
        unsafe {
            let mut only = test.clone();
            for (key, value) in [
                (UIA_IsEnabledPropertyId, true.into()),
                (UIA_IsOffscreenPropertyId, false.into()),
                (UIA_IsPasswordPropertyId, false.into()),
                (UIA_ProcessIdPropertyId, (self.host.pid as i32).into()),
            ] {
                only = u.CreateAndCondition(&u.CreatePropertyCondition(key, &value)?, &only)?;
            }
            Ok(root.FindAllBuildCache(scope, &only, self.cache)?)
        }
    }

    fn one(
        &self,
        root: &IUIAutomationElement,
        test: &IUIAutomationCondition,
    ) -> Result<Option<IUIAutomationElement>, Reason> {
        let found = self.find(root, TreeScope_Descendants, test)?;
        unsafe {
            match found.Length()? {
                0 => Ok(None),
                1 => Ok(Some(found.GetElement(0)?)),
                _ => Err(Reason::Ambiguous),
            }
        }
    }

    fn identity(&self, item: &IUIAutomationElement) -> Result<Identity, Reason> {
        let geo = self
            .q
            .bound_geometry(item, self.host.pid, self.host.hwnd)?
            .ok_or(Reason::Changed)?;
        if !hints::contains(self.host.frame, geo.rect) {
            return Err(Reason::Changed);
        }
        Ok(Identity {
            rect: geo.rect,
            role: geo.role.0,
            id: navigation::identity(item)?.ok_or(Reason::UiaUnavailable)?,
        })
    }

    fn grid(
        &self,
        safe: [i32; 4],
        report: &mut Probe,
        rail: &[Identity],
        probe: bool,
    ) -> Result<Option<Grid>, Reason> {
        let u = self.q.uia;
        let root = self.q.root;
        let pages = self.find(root, TreeScope_Subtree, &page_landmark(u)?)?;
        let page = match unsafe { pages.Length()? } {
            0 => None,
            1 => Some(unsafe { pages.GetElement(0)? }),
            _ => return Err(Reason::Ambiguous),
        };
        let mut markers = Vec::new();
        if let Some(page) = &page {
            let id = self.identity(page)?;
            if id.rect[2] < self.q.window[2] / 3 || id.rect[3] < self.q.window[3] / 3 {
                return Err(Reason::WorkbenchUnverified);
            }
            report.workbench_landmark = true;
            markers.push(id);
        }
        // Web hosts must supply their own workbench document, not merely a
        // process, window class, or similarly named item in the parent app.
        if page.is_none() && (self.host.child().is_some() || rail.is_empty()) {
            return Ok(None);
        }
        let within = page.as_ref().unwrap_or(root);
        let mut panel = self.one(within, &app_panel(u)?)?;
        let dedicated = panel.is_some();
        if panel.is_none() && !rail.is_empty() && self.host.child().is_none() {
            panel = self.one(
                root,
                &named(
                    u,
                    &["工作台"],
                    &[UIA_ToolBarControlTypeId, UIA_TabControlTypeId],
                )?,
            )?;
        }
        let Some(panel) = panel else { return Ok(None) };
        let panel_id = self.identity(&panel)?;
        if panel_id.rect == self.q.window
            || markers
                .first()
                .is_some_and(|m| !hints::contains(m.rect, panel_id.rect))
        {
            return Err(Reason::AreaUnverified);
        }
        report.app_area_verified = true;
        let forbidden = any(
            u,
            UIA_NamePropertyId,
            [
                "聊天",
                "消息",
                "发送",
                "编辑",
                "添加",
                "设置",
                "删除",
                "凭据",
                "扫码登录",
                "搜索",
                "智能机器人配置",
                "编辑智能机器人",
                "授权",
                "确认授权",
                "创建",
                "新建",
                "管理",
                "配置",
                "登录",
                "密码",
                "创建智能机器人",
                "管理智能机器人",
                "添加智能机器人",
                "智能机器人管理",
            ]
            .map(VARIANT::from),
        )?;
        if unsafe {
            self.find(&panel, TreeScope_Descendants, &forbidden)?
                .Length()?
        } != 0
        {
            return Err(Reason::SensitiveContext);
        }
        let controls = self.find(&panel, TreeScope_Children, &card_role(u)?)?;
        let count = unsafe { controls.Length()? };
        if count == 0 && dedicated && visual::bounded_area(safe, panel_id.rect, self.q.state.dpi) {
            // Only a positively identified application panel can take the
            // visual path. Never reinterpret incomplete semantic controls.
            let conflict = unsafe {
                u.CreateOrCondition(
                    &card_role(u)?,
                    &u.CreatePropertyCondition(UIA_NamePropertyId, &"智能机器人".into())?,
                )?
            };
            if unsafe {
                self.find(&panel, TreeScope_Descendants, &conflict)?
                    .Length()?
            } != 0
            {
                return Err(Reason::Ineligible);
            }
            markers.extend_from_slice(rail);
            report.child_origin_verified = self.host.child().is_some();
            return Ok(Some(Grid {
                area: panel_id.rect,
                panel: panel_id,
                host: self.host,
                markers,
                cards: vec![],
                semantic: None,
                proposed_client: None,
                panel_client: None,
            }));
        }
        if !(2..=48).contains(&count) {
            return Err(Reason::CardsUnverified);
        }
        report.actionable_cards = true;
        let mut cards = Vec::new();
        let mut semantic = None;
        // No property values are requested for names. In particular a
        // conflicting accessible name cannot be replaced by an OCR inference.
        let exact = named(
            u,
            &["智能机器人"],
            &[
                UIA_ButtonControlTypeId,
                UIA_HyperlinkControlTypeId,
                UIA_ListItemControlTypeId,
                UIA_CustomControlTypeId,
            ],
        )?;
        let neutral = unsafe {
            let empty = |id| u.CreatePropertyCondition(id, &VARIANT::from(""));
            let quiet =
                u.CreateAndCondition(&empty(UIA_NamePropertyId)?, &empty(UIA_HelpTextPropertyId)?)?;
            let no_legacy = u.CreatePropertyCondition(
                UIA_IsLegacyIAccessiblePatternAvailablePropertyId,
                &VARIANT::from(false),
            )?;
            u.CreateAndCondition(
                &quiet,
                &u.CreateOrCondition(&no_legacy, &empty(UIA_LegacyIAccessibleNamePropertyId)?)?,
            )?
        };
        let permitted = unqualified_entry(u)?;
        let nested = workbench::actionable(u)?;
        for i in 0..count {
            if !(self.active)() {
                return Err(Reason::Interrupted);
            }
            let item = unsafe { controls.GetElement(i)? };
            let identity = self.identity(&item)?;
            if !hints::contains(panel_id.rect, identity.rect)
                || cards.iter().any(|c: &Card| c.identity.id == identity.id)
            {
                return Err(Reason::CardsUnverified);
            }
            let mut hit = None;
            let mut unnamed = false;
            if !probe {
                if unsafe { self.find(&item, TreeScope_Element, &exact)?.Length()? } == 1 {
                    if semantic.replace(i as usize).is_some() {
                        return Err(Reason::Ambiguous);
                    }
                    if unsafe { self.find(&item, TreeScope_Element, &permitted)?.Length()? } != 1 {
                        return Err(Reason::Ineligible);
                    }
                }
                unnamed = unsafe { self.find(&item, TreeScope_Element, &neutral)?.Length()? } == 1;
                if (unnamed || semantic == Some(i as usize))
                    && unsafe { self.find(&item, TreeScope_Descendants, &nested)?.Length()? } != 0
                {
                    return Err(Reason::Ineligible);
                }
                if let Match::Navigable(point) = navigation::hit(&item, identity.rect)? {
                    hit = Some(point)
                }
            }
            cards.push(Card {
                identity,
                hit,
                neutral: unnamed,
            });
        }
        let rects = cards.iter().map(|c| c.identity.rect).collect::<Vec<_>>();
        let area = verify_grid(safe, panel_id.rect, &rects, self.q.state.dpi)?;
        if !probe {
            let selector = &self.q.profile.targets()[1];
            let strict = scoped_condition(u, selector, self.host.pid as i32, true)?;
            let all = hints::broad(u, &selector.name, self.host.pid as i32, &strict)?;
            let matches = self.find(&panel, TreeScope_Descendants, &all)?;
            match (unsafe { matches.Length()? }, semantic) {
                (0, None) => {}
                (1, Some(i))
                    if unsafe {
                        u.CompareElements(&matches.GetElement(0)?, &controls.GetElement(i as i32)?)?
                    }
                    .as_bool() => {}
                (1, None) => return Err(Reason::Ineligible),
                _ => return Err(Reason::Ambiguous),
            }
        }
        markers.extend_from_slice(rail);
        report.cards_verified = true;
        report.child_origin_verified = self.host.child().is_some();
        Ok(Some(Grid {
            host: self.host,
            markers,
            panel: panel_id,
            cards,
            semantic,
            area,
            proposed_client: None,
            panel_client: None,
        }))
    }
}

pub(super) fn inspect(
    state: ExactWindowNativeState,
    hosts: &[Host],
    client: [i32; 4],
    safe: [i32; 4],
    report: &mut Probe,
    active: &dyn Fn() -> bool,
    lookup: &Lookup,
) -> Result<Grid, Reason> {
    let probe = matches!(lookup, Lookup::Probe);
    // SAFETY: all COM interfaces are created, queried and released on the same
    // MTA worker. Roots have already passed exact HWND and process verification.
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        let _guard = Apartment;
        let u: IUIAutomation2 = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
        u.SetConnectionTimeout(500)?;
        u.SetTransactionTimeout(900)?;
        let cache = u.CreateCacheRequest()?;
        cache.SetTreeScope(TreeScope_Element)?;
        for key in [
            UIA_IsOffscreenPropertyId,
            UIA_IsEnabledPropertyId,
            UIA_ProcessIdPropertyId,
            UIA_NativeWindowHandlePropertyId,
            UIA_IsPasswordPropertyId,
            UIA_ControlTypePropertyId,
            UIA_BoundingRectanglePropertyId,
        ] {
            cache.AddProperty(key)?
        }
        let mut grid = None;
        let mut rail = Vec::new();
        for &host in hosts {
            if !active() || !host.live(state) {
                return Err(Reason::Target);
            }
            let hwnd = HWND(host.hwnd as usize as *mut _);
            let root = u.ElementFromHandleBuildCache(hwnd, &cache)?;
            if root.CachedNativeWindowHandle()? != hwnd
                || root.CachedProcessId()? != host.pid as i32
            {
                return Err(Reason::RootStructure);
            }
            let q = hints::Query {
                uia: &u,
                root: &root,
                index: 1,
                profile: NavigationProfile::WecomWorkbenchRobotAuto,
                label: "智能机器人",
                state,
                window: state.visible_bounds.ok_or(Reason::Target)?,
            };
            if host.child().is_none()
                && let Some(items) = workbench::selected_rail(&q, &cache, active, None)?
            {
                rail = items
                    .into_iter()
                    .map(|(role, rect, id)| Identity { role, rect, id })
                    .collect();
                report.workbench_selected = true;
            }
            let surface = Surface {
                q,
                host,
                cache: &cache,
                active,
            };
            let visible = surface.find(
                &root,
                TreeScope_Children,
                &any(
                    &u,
                    UIA_ControlTypePropertyId,
                    [
                        UIA_PaneControlTypeId,
                        UIA_DocumentControlTypeId,
                        UIA_TabControlTypeId,
                        UIA_ToolBarControlTypeId,
                        UIA_GroupControlTypeId,
                    ]
                    .map(|role| VARIANT::from(role.0)),
                )?,
            )?;
            report.uia_available |= visible.Length()? > 0;
            if probe
                || (lookup.may_propose()
                    && hosts.len() == 1
                    && report.known_layout
                    && !report.visible_foreign
                    && (!report.same_process_visible || report.same_process_panel)
                    && !report.workbench_selected)
            {
                let present = |test: &IUIAutomationCondition| -> Result<bool, Reason> {
                    Ok(surface.find(&root, TreeScope_Subtree, test)?.Length()? > 0)
                };
                report.uia_document |= present(&u.CreatePropertyCondition(
                    UIA_ControlTypePropertyId,
                    &VARIANT::from(UIA_DocumentControlTypeId.0),
                )?)?;
                report.uia_workbench_name |= present(
                    &u.CreatePropertyCondition(UIA_NamePropertyId, &VARIANT::from("工作台"))?,
                )?;
                report.uia_application_list |= present(&app_panel(&u)?)?;
                if host.child().is_none() {
                    surface.diagnose_shell(&visible, safe, &mut report.shell)?;
                    report.uia_selected_item =
                        present(&workbench::selected(&u, state.process_id as i32)?)?;
                    report.uia_same_process_cards = surface
                        .find(&root, TreeScope_Descendants, &card_role(&u)?)?
                        .Length()?
                        >= 2;
                }
            }
            if let Some(found) = surface.grid(safe, report, &rail, probe)?
                && grid.replace(found).is_some()
            {
                return Err(Reason::Ambiguous);
            }
            if grid.is_none()
                && hosts.len() == 1
                && lookup.may_propose()
                && report.shell.can_propose_panel(report)
            {
                grid = Some(surface.drawn_panel(&visible, client, safe, report)?);
            }
            if grid.is_none()
                && hosts.len() == 1
                && lookup.may_propose()
                && !report.workbench_selected
                && report.shell.eligible(report)
            {
                let count = visible.Length()?;
                if (1..=12).contains(&count) {
                    let (markers, projected) =
                        surface.shell_markers(&visible, client, safe, &mut report.shell)?;
                    if let Some(area) = consent::suggested_area(safe, &projected, state.dpi) {
                        grid = Some(Grid {
                            host,
                            panel: projected[0].clone(),
                            markers,
                            cards: vec![],
                            semantic: None,
                            area,
                            proposed_client: Some(client),
                            panel_client: None,
                        });
                    } else {
                        return Err(Reason::ShellGeometry);
                    }
                } else {
                    return Err(Reason::RootStructure);
                }
            }
        }
        grid.ok_or_else(|| report.failure())
    }
}
