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
