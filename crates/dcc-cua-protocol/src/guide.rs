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
}

impl NavigationProfile {
    pub fn first_index(self) -> u8 {
        match self {
            Self::WecomWorkbenchRobot => 0,
            Self::WecomWorkbenchRobotOnly | Self::WecomWorkbenchRobotRegion => 1,
        }
    }

    pub fn permits_index(self, index: u8) -> bool {
        !self.is_region() && (self.first_index()..=1).contains(&index)
    }

    pub fn is_region(self) -> bool {
        self == Self::WecomWorkbenchRobotRegion
    }

    pub fn action(self) -> Option<&'static str> {
        match self {
            Self::WecomWorkbenchRobot => Some("navigation_click"),
            Self::WecomWorkbenchRobotOnly => Some("navigation_click_bot"),
            Self::WecomWorkbenchRobotRegion => None,
        }
    }

    pub fn permits_executable(self, name: &str) -> bool {
        match self {
            Self::WecomWorkbenchRobot => ["WXWork.exe", "WeCom.exe"]
                .iter()
                .any(|n| name.eq_ignore_ascii_case(n)),
            Self::WecomWorkbenchRobotOnly | Self::WecomWorkbenchRobotRegion => {
                name.eq_ignore_ascii_case("WXWork.exe")
            }
        }
    }

    pub fn targets(self) -> Vec<GuideTarget> {
        use GuideRole::*;
        let names = match self {
            Self::WecomWorkbenchRobot
            | Self::WecomWorkbenchRobotOnly
            | Self::WecomWorkbenchRobotRegion => ["工作台", "智能机器人"],
        };
        names
            .into_iter()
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
