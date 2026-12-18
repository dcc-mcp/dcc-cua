//! Native UIA predicates with bounded navigation ancestry. Never fetch text or a tree.
use crate::{
    ExactWindowNativeState, exact_window_native_state, visible_capture::ThreadDpiAwarenessGuard,
};
use dcc_cua_protocol::guide::{GuideRole, GuideTarget};
pub mod automatic;
mod hints;
mod hosts;
mod navigation;
pub mod region;
pub use hosts::{HostDiagnostics, host_diagnostics};
mod workbench;
pub use navigation::NavigationHit;
use windows::{
    Win32::{
        Foundation::{HWND, RECT},
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
            CoUninitialize,
        },
        UI::Accessibility::*,
    },
    core::VARIANT,
};

#[derive(Debug, PartialEq, Eq)]
pub enum Match {
    Unique([i32; 4]),
    Hint([i32; 4]),
    Navigable(NavigationHit),
    Missing,
    Ambiguous,
    Unavailable,
}

fn classify(count: i32, window: [i32; 4], read: impl FnOnce() -> Option<RECT>) -> Match {
    match count {
        0 => return Match::Missing,
        1 => {}
        2.. => return Match::Ambiguous,
        _ => return Match::Unavailable,
    }
    let Some(rect) = read() else {
        return Match::Unavailable;
    };
    let [x, y, w, h] = window;
    if rect.left < x
        || rect.top < y
        || rect.right <= rect.left
        || rect.bottom <= rect.top
        || x.checked_add(w).is_none_or(|end| rect.right > end)
        || y.checked_add(h).is_none_or(|end| rect.bottom > end)
    {
        return Match::Unavailable;
    }
    Match::Unique([
        rect.left,
        rect.top,
        rect.right - rect.left,
        rect.bottom - rect.top,
    ])
}

fn control_type(role: GuideRole) -> i32 {
    match role {
        GuideRole::Button => UIA_ButtonControlTypeId,
        GuideRole::TabItem => UIA_TabItemControlTypeId,
        GuideRole::ListItem => UIA_ListItemControlTypeId,
        GuideRole::Hyperlink => UIA_HyperlinkControlTypeId,
        GuideRole::MenuItem => UIA_MenuItemControlTypeId,
        GuideRole::TreeItem => UIA_TreeItemControlTypeId,
    }
    .0
}

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}

/// Run on a dedicated MTA thread. COM diagnostics never cross this boundary.
pub fn locate(
    state: ExactWindowNativeState,
    selector: &GuideTarget,
    active: impl Fn() -> bool,
) -> Match {
    query_scoped(state, selector, active, None)
}

pub fn locate_navigation(
    state: ExactWindowNativeState,
    profile: dcc_cua_protocol::guide::NavigationProfile,
    index: u8,
    active: impl Fn() -> bool,
) -> Match {
    if !profile.permits_index(index) {
        return Match::Unavailable;
    }
    let targets = profile.targets();
    let Some(target) = targets.get(usize::from(index)) else {
        return Match::Unavailable;
    };
    query_scoped(state, target, active, Some((profile, index)))
}

fn query_scoped(
    state: ExactWindowNativeState,
    selector: &GuideTarget,
    active: impl Fn() -> bool,
    navigation: Option<(dcc_cua_protocol::guide::NavigationProfile, u8)>,
) -> Match {
    let Ok(_dpi) = ThreadDpiAwarenessGuard::per_monitor_v2() else {
        return Match::Unavailable;
    };
    let current = || {
        active()
            && exact_window_native_state(state.process_id, state.window_handle).ok() == Some(state)
    };
    if !state.visible || state.minimized || !state.foreground || !current() {
        return Match::Unavailable;
    }
    let Some(window) = state.visible_bounds else {
        return Match::Unavailable;
    };
    let Ok(pid) = i32::try_from(state.process_id) else {
        return Match::Unavailable;
    };
    let hwnd = HWND(state.window_handle as usize as *mut _);
    // SAFETY: all COM references stay in this apartment and are dropped before it.
    unsafe {
        if CoInitializeEx(None, COINIT_MULTITHREADED).is_err() {
            return Match::Unavailable;
        }
        let _apartment = Apartment;
        let query = || -> windows::core::Result<Match> {
            let uia: IUIAutomation2 =
                CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
            uia.SetConnectionTimeout(500)?;
            uia.SetTransactionTimeout(900)?;
            let root_cache = uia.CreateCacheRequest()?;
            root_cache.SetTreeScope(TreeScope_Element)?;
            root_cache.AddProperty(UIA_ProcessIdPropertyId)?;
            root_cache.AddProperty(UIA_NativeWindowHandlePropertyId)?;
            if !current() {
                return Ok(Match::Unavailable);
            }
            let root = uia.ElementFromHandleBuildCache(hwnd, &root_cache)?;
            if root.CachedProcessId()? != pid || root.CachedNativeWindowHandle()? != hwnd {
                return Ok(Match::Unavailable);
            }
            let condition = scoped_condition(&uia, selector, pid, navigation.is_some())?;
            let cache = uia.CreateCacheRequest()?;
            cache.SetTreeScope(TreeScope_Element)?;
            cache.SetAutomationElementMode(AutomationElementMode_None)?;
            cache.AddProperty(UIA_BoundingRectanglePropertyId)?;
            cache.AddProperty(UIA_IsOffscreenPropertyId)?;
            cache.AddProperty(UIA_IsEnabledPropertyId)?;
            if let Some((profile, index)) = navigation {
                let query = hints::Query {
                    uia: &uia,
                    root: &root,
                    state,
                    index,
                    label: &selector.name,
                    profile,
                    window,
                };
                return query.resolve(&condition, &current);
            }
            if !current() {
                return Ok(Match::Unavailable);
            }
            let matches = root.FindAllBuildCache(TreeScope_Descendants, &condition, &cache)?;
            if !current() {
                return Ok(Match::Unavailable);
            }
            let result = classify(matches.Length()?, window, || {
                let node = matches.GetElement(0).ok()?;
                if node.CachedIsOffscreen().ok()?.as_bool()
                    || !node.CachedIsEnabled().ok()?.as_bool()
                {
                    return None;
                }
                node.CachedBoundingRectangle().ok()
            });
            Ok(result)
        };
        query().unwrap_or(Match::Unavailable)
    }
}

fn scoped_condition(
    uia: &IUIAutomation2,
    selector: &GuideTarget,
    pid: i32,
    use_navigation: bool,
) -> windows::core::Result<IUIAutomationCondition> {
    unsafe {
        let role = |r| {
            uia.CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(control_type(r)))
        };
        let Some((&first, rest)) = selector.roles.split_first() else {
            return uia.CreateFalseCondition();
        };
        let mut condition = role(first)?;
        for &item in rest {
            condition = uia.CreateOrCondition(&condition, &role(item)?)?;
        }
        let name = uia
            .CreatePropertyCondition(UIA_NamePropertyId, &VARIANT::from(selector.name.as_str()))?;
        condition = if use_navigation {
            navigation::predicate(uia, &condition, &name, &selector.name)?
        } else {
            uia.CreateAndCondition(&condition, &name)?
        };
        for (property, value) in [
            (UIA_ProcessIdPropertyId, VARIANT::from(pid)),
            (UIA_IsPasswordPropertyId, VARIANT::from(false)),
        ] {
            let exact = uia.CreatePropertyCondition(property, &value)?;
            condition = uia.CreateAndCondition(&exact, &condition)?;
        }
        Ok(condition)
    }
}

#[cfg(test)]
mod tests;
