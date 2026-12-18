//! Fixed-profile label hints. No caller-selected metadata or output text.
//! A parent must independently win the original, window-wide action predicate.
use super::*;
use windows::core::Result;

pub(super) struct Query<'a> {
    pub uia: &'a IUIAutomation2,
    pub root: &'a IUIAutomationElement,
    pub index: u8,
    pub profile: dcc_cua_protocol::guide::NavigationProfile,
    pub state: ExactWindowNativeState,
    pub label: &'a str,
    pub window: [i32; 4],
}

#[derive(Clone, Copy)]
pub(super) struct Geometry {
    pub(super) role: UIA_CONTROLTYPE_ID,
    pub(super) rect: [i32; 4],
}

pub(super) fn contains([x, y, w, h]: [i32; 4], [a, b, c, d]: [i32; 4]) -> bool {
    w > 0
        && h > 0
        && c > 0
        && d > 0
        && a >= x
        && b >= y
        && i64::from(a) + i64::from(c) <= i64::from(x) + i64::from(w)
        && i64::from(b) + i64::from(d) <= i64::from(y) + i64::from(h)
}

pub(super) fn navigation_container(
    index: u8,
    window: [i32; 4],
    dpi: u32,
    node: Geometry,
    named: bool,
) -> bool {
    let [x, _, width, height] = window;
    let [left, _, w, h] = node.rect;
    if dpi == 0 || !contains(window, node.rect) || node.rect == window {
        return false;
    }
    let semantic = [
        UIA_ToolBarControlTypeId,
        UIA_TabControlTypeId,
        UIA_MenuBarControlTypeId,
        UIA_MenuControlTypeId,
    ]
    .contains(&node.role);
    let panel = [
        UIA_GroupControlTypeId,
        UIA_PaneControlTypeId,
        UIA_CustomControlTypeId,
    ]
    .contains(&node.role);
    let dip = |v: i64| v * i64::from(dpi) / 96;
    match index {
        0 => {
            (semantic || (panel && named))
                && i64::from(left) - i64::from(x) <= dip(32)
                && w <= width / 4
                && i64::from(w) <= dip(160)
                && h >= height / 3
                && h > w
        }
        // A large content pane may be named after a chat. Its caption and
        // size alone cannot prove the second step belongs to the workbench.
        1 => named && semantic,
        _ => false,
    }
}

pub(super) fn broad(
    u: &IUIAutomation2,
    label: &str,
    pid: i32,
    strict: &IUIAutomationCondition,
) -> Result<IUIAutomationCondition> {
    // The provider compares BSTRs. No Name, HelpText, Value or Legacy text
    // property is cached or read, including on rejected candidates.
    unsafe {
        let prop = |id, v: VARIANT| u.CreatePropertyCondition(id, &v);
        let exact = |id| prop(id, label.into());
        let empty = prop(UIA_NamePropertyId, "".into())?;
        let legacy = u.CreateAndCondition(
            &prop(
                UIA_IsLegacyIAccessiblePatternAvailablePropertyId,
                true.into(),
            )?,
            &exact(UIA_LegacyIAccessibleNamePropertyId)?,
        )?;
        let alias = u.CreateAndCondition(
            &empty,
            &u.CreateOrCondition(&legacy, &exact(UIA_HelpTextPropertyId)?)?,
        )?;
        let name = u.CreateOrCondition(&exact(UIA_NamePropertyId)?, &alias)?;
        let kind = |id: UIA_CONTROLTYPE_ID| prop(UIA_ControlTypePropertyId, id.0.into());
        let mut roles = kind(UIA_TextControlTypeId)?;
        for id in [
            UIA_ImageControlTypeId,
            UIA_PaneControlTypeId,
            UIA_GroupControlTypeId,
            UIA_CustomControlTypeId,
            UIA_ButtonControlTypeId,
            UIA_ListItemControlTypeId,
            UIA_TabItemControlTypeId,
            UIA_HyperlinkControlTypeId,
            UIA_MenuItemControlTypeId,
            UIA_TreeItemControlTypeId,
            UIA_ToolBarControlTypeId,
        ] {
            roles = u.CreateOrCondition(&roles, &kind(id)?)?;
        }
        let mut filter = u.CreateOrCondition(strict, &u.CreateAndCondition(&roles, &name)?)?;
        for condition in [
            prop(UIA_ProcessIdPropertyId, pid.into())?,
            prop(UIA_IsPasswordPropertyId, false.into())?,
        ] {
            filter = u.CreateAndCondition(&condition, &filter)?;
        }
        Ok(filter)
    }
}

impl Query<'_> {
    pub(super) fn geometry(&self, node: &IUIAutomationElement) -> Result<Option<Geometry>> {
        self.bound_geometry(node, self.state.process_id, self.state.window_handle)
    }

    pub(super) fn bound_geometry(
        &self,
        node: &IUIAutomationElement,
        expected_pid: u32,
        host: u64,
    ) -> Result<Option<Geometry>> {
        unsafe {
            if node.CachedProcessId()? != expected_pid as i32
                || node.CachedIsPassword()?.as_bool()
                || node.CachedIsOffscreen()?.as_bool()
                || !node.CachedIsEnabled()?.as_bool()
            {
                return Ok(None);
            }
            let hwnd = node.CachedNativeWindowHandle()?;
            if !hwnd.0.is_null() {
                use windows::Win32::UI::WindowsAndMessaging::{
                    GA_ROOT, GetAncestor, GetWindowThreadProcessId, IsChild,
                };
                let mut pid = 0;
                if GetWindowThreadProcessId(hwnd, Some(&mut pid)) == 0
                    || pid != expected_pid
                    || (host != self.state.window_handle
                        && hwnd.0 as usize as u64 != host
                        && !IsChild(HWND(host as usize as *mut _), hwnd).as_bool())
                    || GetAncestor(hwnd, GA_ROOT).0 as usize as u64 != self.state.window_handle
                {
                    return Ok(None);
                }
            }
            let rect = node.CachedBoundingRectangle()?;
            let Match::Unique(rect) = classify(1, self.window, || Some(rect)) else {
                return Ok(None);
            };
            Ok(Some(Geometry {
                role: node.CachedControlType()?,
                rect,
            }))
        }
    }

    pub(super) fn resolve(
        &self,
        strict: &IUIAutomationCondition,
        active: &dyn Fn() -> bool,
    ) -> Result<Match> {
        // SAFETY: COM interfaces are local to the calling MTA. Candidate sets
        // are bounded and ancestry stops before the authorized root.
        unsafe {
            let u = self.uia;
            let cache = u.CreateCacheRequest()?;
            cache.SetTreeScope(TreeScope_Element)?;
            for id in [
                UIA_ProcessIdPropertyId,
                UIA_NativeWindowHandlePropertyId,
                UIA_IsPasswordPropertyId,
                UIA_IsOffscreenPropertyId,
                UIA_IsEnabledPropertyId,
                UIA_ControlTypePropertyId,
                UIA_BoundingRectanglePropertyId,
            ] {
                cache.AddProperty(id)?;
            }
            if !active() {
                return Ok(Match::Unavailable);
            }
            let primary = self
                .root
                .FindAllBuildCache(TreeScope_Descendants, strict, &cache)?;
            let action = match primary.Length()? {
                0 => None,
                1 => Some(primary.GetElement(0)?),
                2.. => return Ok(Match::Ambiguous),
                _ => return Ok(Match::Unavailable),
            };
            if !active() {
                return Ok(Match::Unavailable);
            }
            let matches = self.root.FindAllBuildCache(
                TreeScope_Descendants,
                &broad(u, self.label, self.state.process_id as i32, strict)?,
                &cache,
            )?;
            let count = matches.Length()?;
            if !active() {
                return Ok(Match::Unavailable);
            }
            if let Some(rejection) = reject_count(count, action.is_some()) {
                return Ok(rejection);
            }
            let first = matches.GetElement(0)?;
            let leaf = if let Some(a) = &action {
                let first_action = u.CompareElements(a, &first)?.as_bool();
                if count == 2 {
                    let second = matches.GetElement(1)?;
                    if first_action == u.CompareElements(a, &second)?.as_bool() {
                        return Ok(Match::Ambiguous);
                    }
                    if first_action { second } else { first }
                } else if first_action {
                    first
                } else {
                    return Ok(Match::Unavailable);
                }
            } else {
                first
            };
            let Some(label) = self.geometry(&leaf)? else {
                return Ok(Match::Unavailable);
            };
            if !item_size(label.rect, self.window, self.state.dpi) {
                return Ok(Match::Unavailable);
            }
            let mut chain = vec![(leaf, label)];
            let mut bound = action.is_none() || count == 1;
            let walker = u.RawViewWalker()?;
            let marker = if self.index == 0 {
                "导航栏"
            } else {
                "工作台"
            };
            let nav_name = u.CreatePropertyCondition(UIA_NamePropertyId, &VARIANT::from(marker))?;
            for _ in 0..2 {
                if !active() {
                    return Ok(Match::Unavailable);
                }
                let (child, child_geo) = chain.last().expect("leaf required");
                let parent = walker.GetParentElementBuildCache(child, &cache)?;
                if u.CompareElements(&parent, self.root)?.as_bool() {
                    return Ok(Match::Unavailable);
                }
                let Some(g) = self.geometry(&parent)? else {
                    return Ok(Match::Unavailable);
                };
                if !contains(g.rect, child_geo.rect) {
                    return Ok(Match::Unavailable);
                }
                let is_action = if let Some(a) = &action {
                    u.CompareElements(a, &parent)?.as_bool()
                } else {
                    false
                };
                if is_action && bound {
                    return Ok(Match::Unavailable);
                }
                if is_action {
                    bound = true;
                }
                if !active() {
                    return Ok(Match::Unavailable);
                }
                let named = navigation_container(self.index, self.window, self.state.dpi, g, true)
                    && !navigation_container(self.index, self.window, self.state.dpi, g, false)
                    && parent
                        .FindAllBuildCache(TreeScope_Element, &nav_name, &cache)?
                        .Length()?
                        == 1;
                let scope = navigation_container(self.index, self.window, self.state.dpi, g, named);
                chain.push((parent, g));
                if scope {
                    if !bound {
                        return Ok(Match::Ambiguous);
                    }
                    if is_action || !active() {
                        return Ok(Match::Unavailable);
                    }
                    let Some(a) = &action else {
                        return Ok(Match::Hint(label.rect));
                    };
                    let Some(geo) = self.geometry(a)? else {
                        return Ok(Match::Unavailable);
                    };
                    let confirmed = chain[if count == 2 { 1 } else { 0 }].1;
                    if geo.role != confirmed.role || geo.rect != confirmed.rect {
                        return Ok(Match::Unavailable);
                    }
                    if !item_size(geo.rect, self.window, self.state.dpi)
                        || !contains(geo.rect, label.rect)
                        || !contains(g.rect, geo.rect)
                    {
                        return Ok(Match::Unavailable);
                    }
                    let Ok(Match::Navigable(mut hit)) = navigation::hit(a, geo.rect) else {
                        return Ok(Match::Hint(label.rect));
                    };
                    for (element, info) in chain {
                        if !active() {
                            return Ok(Match::Unavailable);
                        }
                        let Ok(Some(id)) = navigation::identity(&element) else {
                            return Ok(Match::Hint(label.rect));
                        };
                        hit.chain.push((info.role.0, info.rect, id));
                    }
                    if self.profile
                        == dcc_cua_protocol::guide::NavigationProfile::WecomWorkbenchRobotOnly
                    {
                        if !active() {
                            return Ok(Match::Unavailable);
                        }
                        let Some(proof) = workbench::prove(self, a, &cache, active)? else {
                            return Ok(Match::Hint(label.rect));
                        };
                        hit.chain.extend(proof);
                    }
                    return Ok(Match::Navigable(hit));
                }
                if !is_action
                    && ![
                        UIA_GroupControlTypeId,
                        UIA_PaneControlTypeId,
                        UIA_CustomControlTypeId,
                        UIA_ButtonControlTypeId,
                        UIA_TabItemControlTypeId,
                        UIA_MenuItemControlTypeId,
                    ]
                    .contains(&g.role)
                {
                    return Ok(Match::Unavailable);
                }
            }
            Ok(Match::Unavailable)
        }
    }
}

// Two candidates can only proceed to the parent identity check if there
// was one independent strict action. Two hints never disambiguate each other.
fn reject_count(count: i32, action: bool) -> Option<Match> {
    match (count, action) {
        (0, false) => Some(Match::Missing),
        (1, _) | (2, true) => None,
        (2.., _) => Some(Match::Ambiguous),
        _ => Some(Match::Unavailable),
    }
}

pub(super) fn item_size([_, _, w, h]: [i32; 4], window: [i32; 4], dpi: u32) -> bool {
    w > 0
        && h > 0
        && w <= window[2] / 2
        && h <= window[3] / 3
        && i64::from(h) * 96 <= 144 * i64::from(dpi)
}

#[cfg(test)]
mod tests;
