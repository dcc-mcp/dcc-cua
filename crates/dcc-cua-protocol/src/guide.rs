//! A caller can only select an entry fixed at admission. No free-form UIA filters.
use serde::Deserialize;
use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GuideRole {
    Button,
    TabItem,
    ListItem,
    Hyperlink,
    MenuItem,
    TreeItem,
}

#[derive(Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GuideTarget {
    pub name: String,
    pub roles: Vec<GuideRole>,
}

impl std::fmt::Debug for GuideTarget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GuideTarget").finish_non_exhaustive()
    }
}

pub fn validate_targets(targets: &[GuideTarget]) -> Result<(), &'static str> {
    if !(1..=4).contains(&targets.len()) {
        return Err("guide_targets requires 1..=4 fixed selectors");
    }
    let mut names = BTreeSet::new();
    for target in targets {
        if !names.insert(&target.name)
            || !(1..=64).contains(&target.name.chars().count())
            || target.name.trim() != target.name
            || target
                .name
                .chars()
                .any(|c| c.is_control() || matches!(c, '*' | '?'))
            || !(1..=6).contains(&target.roles.len())
            || target.roles.iter().collect::<BTreeSet<_>>().len() != target.roles.len()
        {
            return Err(
                "guide_targets requires unique exact labels and nonempty unique navigation roles",
            );
        }
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GuideQuery {
    pub index: u8,
}

/// Trusted recipes own both the executable boundary and all navigation labels.
/// The caller cannot supply a label, role, point, action or alternative target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NavigationProfile {
    WecomWorkbenchRobot,
    WecomWorkbenchRobotOnly,
    WecomWorkbenchRobotRegion,
    WecomWorkbenchRobotAuto,
    WecomWorkbenchRail,
    WecomWorkbenchPanel,
}

impl NavigationProfile {
    pub fn first_index(self) -> u8 {
        match self {
            Self::WecomWorkbenchRobot | Self::WecomWorkbenchRail => 0,
            Self::WecomWorkbenchRobotOnly
            | Self::WecomWorkbenchRobotRegion
            | Self::WecomWorkbenchPanel
            | Self::WecomWorkbenchRobotAuto => 1,
        }
    }

    pub fn permits_index(self, index: u8) -> bool {
        !self.is_region() && !self.is_auto() && (self.first_index()..=1).contains(&index)
    }

    pub fn is_auto(self) -> bool {
        matches!(
            self,
            Self::WecomWorkbenchRobotAuto | Self::WecomWorkbenchRail | Self::WecomWorkbenchPanel
        )
    }

    pub fn is_rail(self) -> bool {
        self == Self::WecomWorkbenchRail
    }

    pub fn is_panel(self) -> bool {
        self == Self::WecomWorkbenchPanel
    }

    pub fn is_region(self) -> bool {
        self == Self::WecomWorkbenchRobotRegion
    }

    pub fn action(self) -> Option<&'static str> {
        match self {
            Self::WecomWorkbenchRobot => Some("navigation_click"),
            Self::WecomWorkbenchRobotOnly => Some("navigation_click_bot"),
            Self::WecomWorkbenchRobotRegion => None,
            Self::WecomWorkbenchRobotAuto => Some("workbench_auto_open"),
            Self::WecomWorkbenchRail => Some("workbench_rail_open"),
            Self::WecomWorkbenchPanel => Some("workbench_panel_open"),
        }
    }

    pub fn permits_executable(self, name: &str) -> bool {
        match self {
            Self::WecomWorkbenchRobot => ["WXWork.exe", "WeCom.exe"]
                .iter()
                .any(|n| name.eq_ignore_ascii_case(n)),
            Self::WecomWorkbenchRobotOnly
            | Self::WecomWorkbenchRobotRegion
            | Self::WecomWorkbenchRail
            | Self::WecomWorkbenchPanel
            | Self::WecomWorkbenchRobotAuto => name.eq_ignore_ascii_case("WXWork.exe"),
        }
    }

    pub fn targets(self) -> Vec<GuideTarget> {
        use GuideRole::*;
        let names: &[&str] = match self {
            Self::WecomWorkbenchRail => &["工作台"],
            Self::WecomWorkbenchRobot
            | Self::WecomWorkbenchPanel
            | Self::WecomWorkbenchRobotOnly
            | Self::WecomWorkbenchRobotRegion
            | Self::WecomWorkbenchRobotAuto => &["工作台", "智能机器人"],
        };
        names
            .iter()
            .copied()
            .map(|name| GuideTarget {
                name: name.into(),
                roles: vec![Button, TabItem, ListItem, Hyperlink, MenuItem, TreeItem],
            })
            .collect()
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NavigationObserve {
    pub index: u8,
    #[serde(default)]
    pub host_diagnostics: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NavigationClick {
    pub index: u8,
    pub target_ref: String,
}

pub fn navigation_methods(methods: &[String]) -> bool {
    methods.len() == 2
        && ["navigation_observe", "navigation_click"]
            .iter()
            .all(|expected| methods.iter().any(|m| m == expected))
}

pub fn region_methods(methods: &[String]) -> bool {
    methods.len() == 2
        && ["workbench_region_prepare", "workbench_region_locate"]
            .iter()
            .all(|expected| methods.iter().any(|m| m == expected))
}

pub const AUTO_METHODS: [&str; 3] = [
    "workbench_auto_observe",
    "workbench_auto_presented",
    "workbench_auto_open",
];
pub const CONSENT_METHODS: [&str; 4] = [
    "workbench_auto_observe",
    "workbench_auto_confirm",
    "workbench_auto_presented",
    "workbench_auto_open",
];
pub fn auto_methods(methods: &[String]) -> bool {
    [AUTO_METHODS.as_slice(), CONSENT_METHODS.as_slice()]
        .iter()
        .any(|allowed| {
            methods.len() == allowed.len()
                && allowed
                    .iter()
                    .all(|expected| methods.iter().any(|m| m == expected))
        })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Confirm {
    pub proposal_ref: String,
    pub cue_hwnd: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Presented {
    pub target_ref: String,
    pub cue_hwnd: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Open {
    pub target_ref: String,
    pub presentation_ref: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct RegionBounds {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegionSelection {
    pub region_ref: String,
    pub user_confirmed: bool,
    pub bounds: RegionBounds,
}
