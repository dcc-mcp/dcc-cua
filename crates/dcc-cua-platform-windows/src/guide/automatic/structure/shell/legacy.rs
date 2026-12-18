//! A legacy window can expose its title bar and drop shadow as sibling panes.
//! Bind both decorations as negative evidence. Only the verified main client
//! may define an outline. This path grants neither pixels nor a click.
use super::*;
use windows::Win32::UI::WindowsAndMessaging::{
    GA_ROOT, GW_OWNER, GetAncestor, GetClassNameW, GetWindow, GetWindowThreadProcessId,
    IsWindowVisible,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Decoration {
    TitleBar,
    Shadow,
}

impl Decoration {
    fn from_class(name: &[u16]) -> Option<Self> {
        if name.iter().copied().eq("TitleBarWindow".encode_utf16()) {
            Some(Self::TitleBar)
        } else if name.iter().copied().eq("PerryShadowWnd".encode_utf16()) {
            Some(Self::Shadow)
        } else {
            None
        }
    }

    fn fits(self, frame: [i32; 4], safe: [i32; 4], r: [i32; 4], dpi: u32) -> bool {
        if !(72..=480).contains(&dpi) || r[2] <= 0 || r[3] <= 0 || !hints::contains(frame, safe) {
            return false;
        }
        let [x, y, w, h] = frame.map(i64::from);
        let [a, b, c, d] = r.map(i64::from);
        let margin = i64::from(dpi) * 48 / 96;
        if a < x - margin || b < y - margin || a + c > x + w + margin || b + d > y + h + margin {
            return false;
        }
        match self {
            Self::TitleBar => {
                b + d <= y + i64::from(dpi) * 120 / 96
                    && crate::occlusion::intersection(frame, r).is_some()
                    && crate::occlusion::intersection(safe, r).is_none()
            }
            Self::Shadow => hints::contains(r, frame) && r != frame,
        }
    }
}

fn cached_rect(item: &IUIAutomationElement) -> Result<[i32; 4], Reason> {
    // SAFETY: the cache is local to the current MTA worker.
    let r = unsafe { item.CachedBoundingRectangle()? };
    let w = r.right.checked_sub(r.left).ok_or(Reason::ShellGeometry)?;
    let h = r.bottom.checked_sub(r.top).ok_or(Reason::ShellGeometry)?;
    if w <= 0 || h <= 0 {
        return Err(Reason::ShellGeometry);
    }
    Ok([r.left, r.top, w, h])
}

impl Surface<'_> {
    pub(super) fn decorated_shell(
        &self,
        panels: &IUIAutomationElementArray,
        client: [i32; 4],
        safe: [i32; 4],
        report: &mut Shell,
    ) -> Result<(Vec<Identity>, Vec<Identity>), Reason> {
        let state = self.q.state;
        let outer = state.bounds.ok_or(Reason::ShellGeometry)?;
        let root = self.q.root;
        let hwnd = HWND(self.host.hwnd as usize as *mut _);
        let mut markers = Vec::with_capacity(3);
        // SAFETY: cached elements from the same root and MTA. Only fixed
        // classes and structural metadata of exact same-process owners.
        unsafe {
            if panels.Length()? != 2 || self.host.child().is_some() {
                return Err(Reason::RootStructure);
            }
            for i in 0..2 {
                if !(self.active)() {
                    return Err(Reason::Interrupted);
                }
                let node = panels.GetElement(i)?;
                let owned = node.CachedNativeWindowHandle()?;
                let role = node.CachedControlType()?;
                let mut pid = 0;
                if owned.0.is_null()
                    || owned == hwnd
                    || ![UIA_PaneControlTypeId, UIA_GroupControlTypeId].contains(&role)
                    || GetWindowThreadProcessId(owned, Some(&mut pid)) == 0
                    || pid != self.host.pid
                    || GetWindow(owned, GW_OWNER).ok() != Some(hwnd)
                    || GetAncestor(owned, GA_ROOT) != owned
                    || !IsWindowVisible(owned).as_bool()
                {
                    return Err(Reason::RootStructure);
                }
                let mut class = [0u16; 64];
                let n = GetClassNameW(owned, &mut class);
                if n <= 0 || n as usize >= class.len() - 1 {
                    return Err(Reason::RootStructure);
                }
                let kind =
                    Decoration::from_class(&class[..n as usize]).ok_or(Reason::RootStructure)?;
                let rect = cached_rect(&node)?;
                let physical = host::rect(owned.0).ok_or(Reason::ShellGeometry)?;
                if rect != physical || !kind.fits(self.q.window, safe, rect, state.dpi) {
                    return Err(Reason::ShellGeometry);
                }
                match kind {
                    Decoration::TitleBar if !report.uia_owned_title_bar => {
                        report.uia_owned_title_bar = true
                    }
                    Decoration::Shadow if !report.uia_owned_shadow => {
                        report.uia_owned_shadow = true
                    }
                    _ => return Err(Reason::RootStructure),
                }
                let id = navigation::identity(&node)?.ok_or(Reason::RootStructure)?;
                if markers.iter().any(|other: &Identity| other.id == id) {
                    return Err(Reason::RootStructure);
                }
                markers.push(Identity {
                    id,
                    role: role.0,
                    rect,
                });
            }
            let role = root.CachedControlType()?;
            if ![UIA_WindowControlTypeId, UIA_PaneControlTypeId].contains(&role)
                || !root.CachedIsEnabled()?.as_bool()
                || root.CachedIsPassword()?.as_bool()
                || root.CachedIsOffscreen()?.as_bool()
                || root.CachedNativeWindowHandle()? != hwnd
                || root.CachedProcessId()? != self.host.pid as i32
            {
                return Err(Reason::RootStructure);
            }
            let raw = cached_rect(root)?;
            if ![outer, self.q.window, client].contains(&raw) {
                return Err(Reason::ShellGeometry);
            }
            let rect = project_outer(outer, self.q.window, client, safe, outer)?;
            let id = navigation::identity(root)?.ok_or(Reason::RootStructure)?;
            if markers.iter().any(|m| m.id == id) {
                return Err(Reason::RootStructure);
            }
            let main = Identity {
                rect: raw,
                role: role.0,
                id,
            };
            markers.push(main.clone());
            report.uia_root_frame_verified = true;
            // The unchanged region::protection checks still reject any visible
            // occlusion, including this shadow if it is above the main window.
            Ok((markers, vec![Identity { rect, ..main }]))
        }
    }
}

#[test]
fn workbench_auto_recognizes_only_the_two_exact_decoration_classes() {
    let classify = |s: &str| Decoration::from_class(&s.encode_utf16().collect::<Vec<_>>());
    assert_eq!(classify("TitleBarWindow"), Some(Decoration::TitleBar));
    assert_eq!(classify("PerryShadowWnd"), Some(Decoration::Shadow));
    for invalid in [
        "",
        "PerryShadowWnd2",
        "titlebarwindow",
        "TitleBarWindow\0",
        "ShadowWnd",
        "Dialog",
    ] {
        assert_eq!(classify(invalid), None);
    }
}

#[test]
fn workbench_auto_decoration_classes_cannot_substitute_for_geometry() {
    let frame = [-1600, 40, 1280, 800];
    let safe = [-1320, 220, 930, 540];
    let fits = |kind: Decoration, r| kind.fits(frame, safe, r, 144);
    let title = [-1606, 38, 1290, 64];
    let shadow = [-1628, 16, 1340, 858];
    assert!(fits(Decoration::TitleBar, title));
    assert!(fits(Decoration::Shadow, shadow));
    for invalid in [
        frame,
        safe,
        shadow,
        [-1600, 40, 1280, 181],
        [-1673, 40, 1280, 56],
        [-1600, 40, 200, 0],
    ] {
        assert!(!fits(Decoration::TitleBar, invalid));
    }
    for invalid in [
        frame,
        safe,
        title,
        [-1673, 16, 1400, 858],
        [-1599, 16, 1340, 858],
        [i32::MIN, 0, i32::MAX, 850],
    ] {
        assert!(!fits(Decoration::Shadow, invalid));
    }
}
