//! Additional positive evidence for a fresh second-entry grant.
//! No caller assertions, cached prior dispatches or foreground changes.
use super::*;
use windows::core::Result;

type Identity = (i32, [i32; 4], Vec<i32>);

/// Only a selected navigation item or pressed toggle can attest the current page.
/// Caption and presence alone never attest selection.
pub(super) fn selected(u: &IUIAutomation2, pid: i32) -> Result<IUIAutomationCondition> {
    unsafe {
        let property = |id, v: VARIANT| u.CreatePropertyCondition(id, &v);
        let kind = |role: UIA_CONTROLTYPE_ID| property(UIA_ControlTypePropertyId, role.0.into());
        let mut roles = kind(UIA_TabItemControlTypeId)?;
        for id in [
            UIA_ButtonControlTypeId,
            UIA_ListItemControlTypeId,
            UIA_TreeItemControlTypeId,
            UIA_CustomControlTypeId,
        ] {
            roles = u.CreateOrCondition(&roles, &kind(id)?)?;
        }
        let selected = u.CreateAndCondition(
            &property(UIA_IsSelectionItemPatternAvailablePropertyId, true.into())?,
            &property(UIA_SelectionItemIsSelectedPropertyId, true.into())?,
        )?;
        let pressed = u.CreateAndCondition(
            &property(UIA_IsTogglePatternAvailablePropertyId, true.into())?,
            &property(UIA_ToggleToggleStatePropertyId, ToggleState_On.0.into())?,
        )?;
        let mut condition =
            u.CreateAndCondition(&roles, &u.CreateOrCondition(&selected, &pressed)?)?;
        for (id, v) in [
            (UIA_ProcessIdPropertyId, pid.into()),
            (UIA_NamePropertyId, "工作台".into()),
            (UIA_IsPasswordPropertyId, false.into()),
            (UIA_IsEnabledPropertyId, true.into()),
            (UIA_IsOffscreenPropertyId, false.into()),
        ] {
            condition = u.CreateAndCondition(&condition, &property(id, v)?)?;
        }
        Ok(condition)
    }
}

/// The ordinary exact action predicate and named workbench ancestor have
/// already matched. Require a provider action independently of its geometry.
pub(super) fn actionable(u: &IUIAutomation2) -> Result<IUIAutomationCondition> {
    unsafe {
        let prop = |id, b: bool| u.CreatePropertyCondition(id, &VARIANT::from(b));
        let selectable = u.CreateAndCondition(
            &prop(UIA_IsSelectionItemPatternAvailablePropertyId, true)?,
            &prop(UIA_SelectionItemIsSelectedPropertyId, false)?,
        )?;
        u.CreateOrCondition(
            &prop(UIA_IsInvokePatternAvailablePropertyId, true)?,
            &selectable,
        )
    }
}

/// Bind the current sidebar item's native identity and up to two ancestors.
/// Equality of NavigationHit rechecks this entire chain before input.
pub(super) fn prove(
    query: &hints::Query<'_>,
    bot: &IUIAutomationElement,
    cache: &IUIAutomationCacheRequest,
    active: &dyn Fn() -> bool,
) -> Result<Option<Vec<Identity>>> {
    let u = query.uia;
    if query.index != 1 || !active() {
        return Ok(None);
    }
    // SAFETY: this runs inside the same MTA as the exact-root query. The
    // element and parent interfaces never leave this call.
    unsafe {
        if bot
            .FindAllBuildCache(TreeScope_Element, &actionable(u)?, cache)?
            .Length()?
            != 1
        {
            return Ok(None);
        }
        if !active() {
            return Ok(None);
        }
        selected_rail(query, cache, active, Some(bot))
    }
}

pub(super) fn selected_rail(
    query: &hints::Query<'_>,
    cache: &IUIAutomationCacheRequest,
    active: &dyn Fn() -> bool,
    except: Option<&IUIAutomationElement>,
) -> Result<Option<Vec<Identity>>> {
    let u = query.uia;
    unsafe {
        let items = query.root.FindAllBuildCache(
            TreeScope_Descendants,
            &selected(u, query.state.process_id as i32)?,
            cache,
        )?;
        if items.Length()? != 1 || !active() {
            return Ok(None);
        }
        let item = items.GetElement(0)?;
        let Some(info) = query.geometry(&item)? else {
            return Ok(None);
        };
        if !hints::item_size(info.rect, query.window, query.state.dpi)
            || match except {
                Some(bot) => u.CompareElements(&item, bot)?.as_bool(),
                None => false,
            }
        {
            return Ok(None);
        }
        let Some(id) = navigation::identity(&item)? else {
            return Ok(None);
        };
        let mut proof = vec![(info.role.0, info.rect, id)];
        let walker = u.RawViewWalker()?;
        let mut child = item;
        let mut rect = info.rect;
        for _ in 0..2 {
            if !active() {
                return Ok(None);
            }
            let parent = walker.GetParentElementBuildCache(&child, cache)?;
            if u.CompareElements(&parent, query.root)?.as_bool() {
                return Ok(None);
            }
            let Some(g) = query.geometry(&parent)? else {
                return Ok(None);
            };
            if !hints::contains(g.rect, rect) {
                return Ok(None);
            }
            let Some(id) = navigation::identity(&parent)? else {
                return Ok(None);
            };
            proof.push((g.role.0, g.rect, id));
            if hints::navigation_container(0, query.window, query.state.dpi, g, false) {
                return Ok(active().then_some(proof));
            }
            if ![
                UIA_CustomControlTypeId,
                UIA_GroupControlTypeId,
                UIA_PaneControlTypeId,
            ]
            .contains(&g.role)
            {
                return Ok(None);
            }
            rect = g.rect;
            child = parent;
        }
        Ok(None)
    }
}
