//! Metadata-only preflight for a selected workbench patch. No text getters.
use super::*;
use windows_sys::Win32::{
    Foundation::{HWND as Raw, LPARAM},
    UI::Input::KeyboardAndMouse::IsWindowEnabled,
};

struct Check {
    root_only: bool,
    trusted: Option<(u32, Raw)>,
    root: Raw,
    pid: u32,
    selection: [i32; 4],
    remaining: u16,
    valid: bool,
}

unsafe extern "system" fn child(hwnd: Raw, param: LPARAM) -> i32 {
    // SAFETY: stack data is borrowed only during the synchronous child enumeration.
    let check = unsafe { &mut *(param as *mut Check) };
    if check.remaining == 0 {
        check.valid = false;
        return 0;
    }
    check.remaining -= 1;
    if unsafe { IsWindowVisible(hwnd) } == 0 {
        return 1;
    }
    let mut r = WinRect::default();
    if unsafe { GetWindowRect(hwnd, &mut r) } == 0 || unsafe { IsChild(check.root, hwnd) } == 0 {
        check.valid = false;
        return 0;
    }
    let bounds = [
        r.left,
        r.top,
        r.right.saturating_sub(r.left),
        r.bottom.saturating_sub(r.top),
    ];
    if occlusion::intersection(bounds, check.selection).is_none() {
        return 1;
    }
    if check.root_only {
        check.valid = false;
        return 0;
    }
    let mut pid = 0;
    if unsafe { GetWindowThreadProcessId(hwnd, &mut pid) } == 0
        || (pid != check.pid
            && !check.trusted.is_some_and(|(allowed, host)| {
                pid == allowed && (hwnd == host || unsafe { IsChild(host, hwnd) } != 0)
            }))
    {
        check.valid = false;
        return 0;
    }
    let mut buf = [0u16; 128];
    let n = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    if n <= 0 || n as usize >= buf.len() - 1 {
        check.valid = false;
        return 0;
    }
    let class = String::from_utf16_lossy(&buf[..n as usize]).to_ascii_lowercase();
    check.valid = ![
        "edit", "combobox", "password", "#32770", "#32768", "tooltip", "textbox",
    ]
    .iter()
    .any(|pattern| class.contains(pattern));
    i32::from(check.valid)
}

pub(super) fn clear(state: ExactWindowNativeState, b: Bounds) -> bool {
    check_visibility(state, b, None).is_ok()
}

#[derive(Debug, PartialEq, Eq)]
pub(in crate::guide) enum Block {
    Occluded,
    InputActive,
}

fn root_focus(state: ExactWindowNativeState, rail: bool) -> Result<Raw, Block> {
    let hwnd = state.window_handle as Raw;
    if hwnd.is_null() || state.instance.window_thread_id == 0 {
        return Err(Block::Occluded);
    }
    // SAFETY: read native metadata only for the exact foreground root.
    unsafe {
        if GetForegroundWindow() != hwnd
            || IsWindowEnabled(hwnd) == 0
            || GetLastActivePopup(hwnd) != hwnd
        {
            return Err(Block::Occluded);
        }
        let mut gui = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        if GetGUIThreadInfo(state.instance.window_thread_id, &mut gui) == 0 {
            return Err(Block::Occluded);
        }
        // The independently granted sidebar is disjoint from the editor.
        // No text or caret coordinates are read back by the caller.
        match idle_focus(hwnd, &gui) {
            Err(Block::InputActive) if rail && separate_editor(hwnd, &gui, state.dpi) => Ok(hwnd),
            result => result,
        }
    }
}

fn separate_editor(hwnd: Raw, gui: &GUITHREADINFO, dpi: u32) -> bool {
    (96..=384).contains(&dpi)
        && gui.hwndCaret == hwnd
        && gui.hwndFocus == hwnd
        && gui.rcCaret.right > gui.rcCaret.left
        && gui.rcCaret.bottom > gui.rcCaret.top
        && i64::from(gui.rcCaret.left) * 96 >= i64::from(dpi) * 200
}

fn idle_focus(hwnd: Raw, gui: &GUITHREADINFO) -> Result<Raw, Block> {
    if gui.hwndActive != hwnd
        || !gui.hwndMenuOwner.is_null()
        || !gui.hwndCapture.is_null()
        || !gui.hwndMoveSize.is_null()
    {
        return Err(Block::Occluded);
    }
    if !gui.hwndCaret.is_null() {
        return Err(Block::InputActive);
    }
    Ok(gui.hwndFocus)
}

pub(in crate::guide) fn preflight(state: ExactWindowNativeState) -> Result<(), Block> {
    root_focus(state, false).map(|_| ())
}

pub(in crate::guide) fn check_visibility(
    state: ExactWindowNativeState,
    b: Bounds,
    host: Option<(u32, u64)>,
) -> Result<(), Block> {
    check_region(state, b, host, false)
}

pub(in crate::guide) fn check_rail(
    state: ExactWindowNativeState,
    client: Bounds,
) -> Result<(), Block> {
    let area = rail_interior(client, state.dpi).ok_or(Block::Occluded)?;
    if super::client(state) != Some(client) {
        return Err(Block::Occluded);
    }
    check_region(state, area, None, true)
}

fn check_region(
    state: ExactWindowNativeState,
    b: Bounds,
    host: Option<(u32, u64)>,
    rail: bool,
) -> Result<(), Block> {
    if !valid(b) {
        return Err(Block::Occluded);
    }
    let trusted = host.map(|(pid, h)| (pid, h as Raw));
    let hwnd = state.window_handle as Raw;
    let focus = root_focus(state, rail)?;
    // SAFETY: inspect only descendants of the already bound foreground root.
    unsafe {
        if !focus.is_null() {
            let mut owner = 0;
            if GetWindowThreadProcessId(focus, &mut owner) == 0
                || (owner != state.process_id
                    && !trusted.is_some_and(|(pid, h)| {
                        owner == pid && (focus == h || IsChild(h, focus) != 0)
                    }))
                || GetAncestor(focus, GA_ROOT) != hwnd
            {
                return Err(Block::Occluded);
            }
        }
        let mut check = Check {
            root_only: rail,
            trusted,
            root: hwnd,
            pid: state.process_id,
            selection: rect(b),
            remaining: 512,
            valid: true,
        };
        EnumChildWindows(hwnd, Some(child), std::ptr::from_mut(&mut check) as LPARAM);
        if !check.valid {
            return Err(Block::Occluded);
        }
        let desktop = [
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        ];
        if !hints::contains(desktop, rect(b)) {
            return Err(Block::Occluded);
        }
    }
    let centre = (b.x + b.width / 2, b.y + b.height / 2);
    let clear = visible_capture::with_trusted_buddy_overlay_pid(None, || {
        visible_capture::exact_window_point_evidence(state.process_id, state.window_handle, centre)
            .is_ok_and(|proof| {
                proof.visible
                    && proof.hit_process_id == Some(host.map_or(state.process_id, |h| h.0))
                    && trusted.is_none_or(|(_, h)| {
                        proof.hit_window_handle.is_some_and(|hit| {
                            hit as Raw == h || unsafe { IsChild(h, hit as Raw) } != 0
                        })
                    })
                    && proof.hit_root_window_handle == Some(state.window_handle)
                    && proof
                        .redacted_regions
                        .iter()
                        .all(|r| occlusion::intersection(*r, rect(b)).is_none())
            })
    });
    clear.then_some(()).ok_or(Block::Occluded)
}

#[test]
fn workbench_auto_rejects_input_before_enumerating_controls() {
    let root = std::ptr::dangling_mut();
    let mut gui = GUITHREADINFO {
        hwndActive: root,
        hwndFocus: root,
        ..Default::default()
    };
    assert_eq!(idle_focus(root, &gui), Ok(root));
    gui.hwndCaret = root;
    assert_eq!(idle_focus(root, &gui), Err(Block::InputActive));
    assert!(!separate_editor(root, &gui, 144));
    gui.rcCaret = WinRect {
        left: 420,
        top: 200,
        right: 422,
        bottom: 228,
    };
    assert!(separate_editor(root, &gui, 144));
    assert_eq!(idle_focus(root, &gui), Err(Block::InputActive));
    gui.rcCaret.left = 40;
    assert!(!separate_editor(root, &gui, 144));
    gui.hwndCapture = root;
    assert_eq!(idle_focus(root, &gui), Err(Block::Occluded));
    gui.hwndCapture = std::ptr::null_mut();
    gui.hwndActive = std::ptr::null_mut();
    assert_eq!(idle_focus(root, &gui), Err(Block::Occluded));
}

fn safe_node(node: &IUIAutomationElement, pid: i32) -> windows::core::Result<Option<Bounds>> {
    unsafe {
        if node.CachedProcessId()? != pid || node.CachedIsOffscreen()?.as_bool() {
            return Ok(None);
        }
        let r = node.CachedBoundingRectangle()?;
        Ok(Some(Bounds {
            x: r.left,
            y: r.top,
            width: r.right.saturating_sub(r.left),
            height: r.bottom.saturating_sub(r.top),
        })
        .filter(|b| valid(*b)))
    }
}

pub(in crate::guide) fn inspect(
    state: ExactWindowNativeState,
    safe: Bounds,
    selection: Option<Bounds>,
    active: &dyn Fn() -> bool,
) -> Result<Option<Bounds>, ()> {
    if !active() {
        return Err(());
    }
    let pid = i32::try_from(state.process_id).map_err(|_| ())?;
    inspect_host(pid as u32, state.window_handle, safe, selection, active)
}

pub(in crate::guide) fn inspect_host(
    process: u32,
    window: u64,
    safe: Bounds,
    selection: Option<Bounds>,
    active: &dyn Fn() -> bool,
) -> Result<Option<Bounds>, ()> {
    inspect_controls(process, window, safe, selection, active, None)
}

pub(in crate::guide) fn inspect_panel(
    state: ExactWindowNativeState,
    safe: Bounds,
    area: Bounds,
    child: (u64, [i32; 4]),
    active: &dyn Fn() -> bool,
) -> Result<(), ()> {
    inspect_controls(
        state.process_id,
        state.window_handle,
        safe,
        Some(area),
        active,
        Some(child),
    )
    .map(|_| ())
}

fn inspect_controls(
    process: u32,
    window: u64,
    safe: Bounds,
    selection: Option<Bounds>,
    active: &dyn Fn() -> bool,
    child: Option<(u64, [i32; 4])>,
) -> Result<Option<Bounds>, ()> {
    let pid = i32::try_from(process).map_err(|_| ())?;
    let hwnd = HWND(window as usize as *mut _);
    if hwnd.0.is_null() || pid == 0 || !active() {
        return Err(());
    }
    // SAFETY: only exact native predicates on the authorized root. Cache only
    // the metadata needed to exclude controls and verify a known container.
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED)
            .ok()
            .map_err(|_| ())?;
        let _apt = Apartment;
        let check = || -> windows::core::Result<Option<Bounds>> {
            let deny =
                || windows::core::Error::from_hresult(windows::Win32::Foundation::E_ACCESSDENIED);
            let u: IUIAutomation2 = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
            u.SetConnectionTimeout(500)?;
            u.SetTransactionTimeout(900)?;
            let cache = u.CreateCacheRequest()?;
            cache.SetTreeScope(TreeScope_Element)?;
            for id in [
                UIA_ProcessIdPropertyId,
                UIA_NativeWindowHandlePropertyId,
                UIA_BoundingRectanglePropertyId,
                UIA_IsOffscreenPropertyId,
                UIA_HasKeyboardFocusPropertyId,
            ] {
                cache.AddProperty(id)?;
            }
            let root = u.ElementFromHandleBuildCache(hwnd, &cache)?;
            if root.CachedProcessId()? != pid
                || root.CachedNativeWindowHandle()? != hwnd
                || !active()
            {
                return Err(deny());
            }
            cache.SetAutomationElementMode(AutomationElementMode_None)?;
            let prop = |id, v: VARIANT| u.CreatePropertyCondition(id, &v);
            let kind = |t: UIA_CONTROLTYPE_ID| prop(UIA_ControlTypePropertyId, t.0.into());
            let visible = u.CreateAndCondition(
                &prop(UIA_ProcessIdPropertyId, pid.into())?,
                &prop(UIA_IsOffscreenPropertyId, false.into())?,
            )?;
            if let Some((target, frame)) = child {
                let roles = u.CreateOrCondition(
                    &kind(UIA_PaneControlTypeId)?,
                    &kind(UIA_GroupControlTypeId)?,
                )?;
                let condition = u.CreateAndCondition(
                    &visible,
                    &u.CreateAndCondition(
                        &roles,
                        &prop(UIA_NativeWindowHandlePropertyId, (target as i32).into())?,
                    )?,
                )?;
                let panels = root.FindAllBuildCache(TreeScope_Children, &condition, &cache)?;
                if panels.Length()? != 1 {
                    return Err(deny());
                }
                let panel = panels.GetElement(0)?;
                if panel.CachedNativeWindowHandle()?.0 as usize as u64 != target
                    || safe_node(&panel, pid)?.map(rect) != Some(frame)
                {
                    return Err(deny());
                }
            }
            let find = |predicate: &IUIAutomationCondition| {
                if !active() {
                    return Err(deny());
                }
                root.FindAllBuildCache(
                    TreeScope_Descendants,
                    &u.CreateAndCondition(&visible, predicate)?,
                    &cache,
                )
            };
            let sensitive = u.CreateOrCondition(
                &prop(UIA_IsPasswordPropertyId, true.into())?,
                &prop(UIA_IsDialogPropertyId, true.into())?,
            )?;
            if find(&sensitive)?.Length()? != 0 {
                return Err(deny());
            }
            let editable = u.CreateAndCondition(
                &prop(UIA_IsValuePatternAvailablePropertyId, true.into())?,
                &prop(UIA_ValueIsReadOnlyPropertyId, false.into())?,
            )?;
            let editors = find(&u.CreateOrCondition(&editable, &kind(UIA_EditControlTypeId)?)?)?;
            let count = editors.Length()?;
            if !(0..=32).contains(&count) {
                return Err(deny());
            }
            for index in 0..count {
                let node = editors.GetElement(index)?;
                let area = safe_node(&node, pid)?.ok_or_else(deny)?;
                if node.CachedHasKeyboardFocus()?.as_bool()
                    || selection
                        .is_some_and(|b| occlusion::intersection(rect(area), rect(b)).is_some())
                {
                    return Err(deny());
                }
            }
            // A positively unselected Workbench tab invalidates even manual selection.
            let name = prop(UIA_NamePropertyId, "工作台".into())?;
            let inactive = u.CreateAndCondition(
                &prop(UIA_IsSelectionItemPatternAvailablePropertyId, true.into())?,
                &prop(UIA_SelectionItemIsSelectedPropertyId, false.into())?,
            )?;
            if find(&u.CreateAndCondition(&name, &inactive)?)?.Length()? != 0 {
                return Err(deny());
            }
            let roles = u.CreateOrCondition(
                &kind(UIA_TabControlTypeId)?,
                &kind(UIA_ToolBarControlTypeId)?,
            )?;
            let panels = find(&u.CreateAndCondition(&name, &roles)?)?;
            match panels.Length()? {
                0 => return Ok(None),
                1 => {}
                _ => return Err(deny()),
            }
            let panel = safe_node(&panels.GetElement(0)?, pid)?.ok_or_else(deny)?;
            Ok(occlusion::intersection(rect(panel), rect(safe))
                .map(bounds)
                .filter(|b| b.width >= 64 && b.height >= 36 && *b != safe))
        };
        check().map_err(|_| ())
    }
}
