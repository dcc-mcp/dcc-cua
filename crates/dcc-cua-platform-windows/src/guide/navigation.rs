//! Metadata kept inside the session. Only provider-derived clickable points are eligible.
use super::*;
use windows::Win32::{
    Foundation::POINT,
    System::{Com::SAFEARRAY, Ole::*, Variant::VT_I4},
};

#[derive(PartialEq, Eq)]
pub struct NavigationHit {
    pub bounds: [i32; 4],
    pub point: (i32, i32),
    control_type: i32,
    runtime_id: Vec<i32>,
    // The same navigation ancestry and optional matching leaf must survive revalidation.
    pub(super) chain: Vec<(i32, [i32; 4], Vec<i32>)>,
}

impl std::fmt::Debug for NavigationHit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NavigationHit").finish_non_exhaustive()
    }
}

// Filter the native MSAA bridge inside UIA. Never call AccessibleChildren or
// read accessible names into this process. An explicit conflicting UIA name wins.
pub(super) fn predicate(
    uia: &IUIAutomation2,
    standard: &IUIAutomationCondition,
    exact: &IUIAutomationCondition,
    label: &str,
) -> windows::core::Result<IUIAutomationCondition> {
    unsafe {
        let prop = |id, v: VARIANT| uia.CreatePropertyCondition(id, &v);
        let kind = |id: UIA_CONTROLTYPE_ID| prop(UIA_ControlTypePropertyId, id.0.into());
        let and =
            |a: &IUIAutomationCondition, b: &IUIAutomationCondition| uia.CreateAndCondition(a, b);
        let or =
            |a: &IUIAutomationCondition, b: &IUIAutomationCondition| uia.CreateOrCondition(a, b);
        let extra = or(
            &kind(UIA_CustomControlTypeId)?,
            &kind(UIA_ToolBarControlTypeId)?,
        )?;
        let action = or(
            &prop(UIA_IsInvokePatternAvailablePropertyId, true.into())?,
            &prop(UIA_IsSelectionItemPatternAvailablePropertyId, true.into())?,
        )?;
        let native = and(exact, &or(standard, &and(&extra, &action)?)?)?;
        let legacy_role = |id: u32| prop(UIA_LegacyIAccessibleRolePropertyId, (id as i32).into());
        let mut roles = legacy_role(ROLE_SYSTEM_PUSHBUTTON)?;
        for id in [
            ROLE_SYSTEM_LINK,
            ROLE_SYSTEM_PAGETAB,
            ROLE_SYSTEM_MENUITEM,
            ROLE_SYSTEM_LISTITEM,
            ROLE_SYSTEM_OUTLINEITEM,
        ] {
            roles = or(&roles, &legacy_role(id)?)?;
        }
        let legacy_name = and(
            &prop(UIA_LegacyIAccessibleNamePropertyId, label.into())?,
            &or(exact, &prop(UIA_NamePropertyId, "".into())?)?,
        )?;
        let legacy = and(
            &prop(
                UIA_IsLegacyIAccessiblePatternAvailablePropertyId,
                true.into(),
            )?,
            &and(&legacy_name, &and(&roles, &or(standard, &extra)?)?)?,
        )?;
        or(&native, &legacy)
    }
}

struct RuntimeId(*mut SAFEARRAY);
impl Drop for RuntimeId {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = SafeArrayDestroy(self.0);
            }
        }
    }
}

pub(super) fn hit(node: &IUIAutomationElement, bounds: [i32; 4]) -> windows::core::Result<Match> {
    unsafe {
        let mut p = POINT::default();
        let [x, y, w, h] = bounds;
        if !node.GetClickablePoint(&mut p)?.as_bool()
            || p.x < x
            || p.y < y
            || p.x >= x + w
            || p.y >= y + h
        {
            return Ok(Match::Unavailable);
        }
        let Some(runtime_id) = identity(node)? else {
            return Ok(Match::Unavailable);
        };
        Ok(Match::Navigable(NavigationHit {
            bounds,
            point: (p.x, p.y),
            control_type: node.CachedControlType()?.0,
            runtime_id,
            chain: Vec::new(),
        }))
    }
}

pub(super) fn identity(node: &IUIAutomationElement) -> windows::core::Result<Option<Vec<i32>>> {
    // SAFETY: the UIA-owned result transfers to the RAII guard. Check the
    // dimension, element type and both bounds before copying individual i32s.
    unsafe {
        let id = RuntimeId(node.GetRuntimeId()?);
        if id.0.is_null()
            || SafeArrayGetDim(id.0) != 1
            || SafeArrayGetVartype(id.0)? != VT_I4
            || SafeArrayGetElemsize(id.0) != 4
            || SafeArrayGetLBound(id.0, 1)? != 0
        {
            return Ok(None);
        }
        let last = SafeArrayGetUBound(id.0, 1)?;
        if !(0..64).contains(&last) {
            return Ok(None);
        }
        let mut runtime_id = Vec::new();
        for index in 0..=last {
            let mut value = 0i32;
            SafeArrayGetElement(id.0, &index, (&mut value as *mut i32).cast())?;
            runtime_id.push(value);
        }
        Ok(Some(runtime_id))
    }
}
