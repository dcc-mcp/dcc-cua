//! Conservative English startup signatures on an authenticated, exact-window image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Screen {
    BlenderSetup,
    BlenderSplash,
    MayaHome,
    HoudiniStart,
    UnrealTutorial,
}

impl Screen {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::BlenderSetup => "blender_quick_setup",
            Self::BlenderSplash => "blender_splash",
            Self::MayaHome => "maya_application_home",
            Self::HoudiniStart => "houdini_start_here",
            Self::UnrealTutorial => "unreal_editor_tutorial",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Gesture {
    Click(f64, f64),
    Escape,
    TutorialClose,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Decision {
    Act(Screen, Gesture),
    Workspace,
    Unknown,
    Handoff,
}

pub(super) struct Line {
    pub(super) words: String,
    pub(super) x: f64,
    pub(super) y: f64,
}

pub(super) fn normalize(text: &str) -> String {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect::<Vec<_>>()
        .join(" ")
}

pub(super) struct ImageText {
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) lines: Vec<Line>,
}

impl ImageText {
    fn unique(&self, phrase: &str) -> Option<&Line> {
        let mut lines = self.lines.iter().filter(|line| line.words == phrase);
        let one = lines.next()?;
        lines.next().is_none().then_some(one)
    }

    fn has(&self, phrase: &str) -> bool {
        let parts: Vec<_> = phrase.split_whitespace().collect();
        self.lines.iter().any(|line| {
            line.words
                .split_whitespace()
                .collect::<Vec<_>>()
                .windows(parts.len())
                .any(|w| w == parts.as_slice())
        })
    }

    fn all(&self, phrases: &[&str]) -> bool {
        phrases.iter().all(|s| self.has(s))
    }

    fn protected(&self) -> bool {
        [
            "license",
            "licensing",
            "sign in",
            "login",
            "log in",
            "password",
            "unsaved",
            "save changes",
            "discard",
            "cancel",
            "do you want",
            "terms of",
            "privacy policy",
            "anonymous usage",
            "crash recovery",
            "recover files",
            "are you sure",
            "do not save",
            "don t save",
            "agreement",
            "save as",
            "licence",
            "authentication",
            "confirm",
            "confirmation",
            "error",
            "warning",
        ]
        .iter()
        .any(|s| self.has(s))
    }

    fn blender(&self) -> Decision {
        let (w, h) = (f64::from(self.width), f64::from(self.height));
        if self.has("quick setup") || self.has("continue") {
            if let (
                Some(title),
                Some(language),
                Some(theme),
                Some(keymap),
                Some(space),
                Some(button),
            ) = (
                self.unique("quick setup"),
                self.unique("language"),
                self.unique("theme"),
                self.unique("keymap"),
                self.unique("spacebar action"),
                self.unique("continue"),
            ) && title.y < language.y
                && language.y < theme.y
                && theme.y < keymap.y
                && keymap.y < space.y
                && space.y < button.y
                && button.y - title.y < 0.5 * h
                && title.x < language.x
                && language.x < button.x
                && (button.x / w - 0.5).abs() < 0.22
                && (language.x - theme.x).abs() < w * 0.08
                && (keymap.x - language.x).abs() < w * 0.08
                && self.all(&["layout", "modeling"])
            {
                return Decision::Act(Screen::BlenderSetup, Gesture::Click(button.x, button.y));
            }
            return Decision::Unknown;
        }
        if self.has("new file") || self.has("recent files") {
            if let (Some(new), Some(recent)) =
                (self.unique("new file"), self.unique("recent files"))
                && new.x < recent.x
                && (new.y - recent.y).abs() < h * 0.04
                && self.all(&[
                    "general",
                    "2d animation",
                    "sculpting",
                    "video editing",
                    "layout",
                    "modeling",
                ])
            {
                return Decision::Act(Screen::BlenderSplash, Gesture::Escape);
            }
            return Decision::Unknown;
        }
        if self.all(&["layout", "modeling", "object mode"]) {
            Decision::Workspace
        } else {
            Decision::Unknown
        }
    }

    pub(super) fn decide(&self, profile: &str) -> Decision {
        if self.protected() {
            return Decision::Handoff;
        }
        match profile {
            "blender" => self.blender(),
            "maya" if self.all(&["recent files", "getting started", "learning", "community"]) => {
                // Autodesk documents Go to Maya as the non-destructive way out of Home.
                self.unique("go to maya")
                    .filter(|b| b.x > f64::from(self.width) * 0.5)
                    .map_or(Decision::Handoff, |b| {
                        Decision::Act(Screen::MayaHome, Gesture::Click(b.x, b.y))
                    })
            }
            // SideFX's Start Here screen presents these named cards and a
            // textual Close control. A lone Close or title-bar X is insufficient.
            "houdini"
                if self.all(&[
                    "houdini foundations",
                    "learning paths",
                    "content library",
                    "sidefx labs",
                ]) =>
            {
                self.unique("close").map_or(Decision::Handoff, |b| {
                    Decision::Act(Screen::HoudiniStart, Gesture::Click(b.x, b.y))
                })
            }
            "houdini" if self.has("start here") => Decision::Handoff,
            "ue" if self.has("unreal project browser")
                || self.all(&["recent projects", "new project"]) =>
            {
                Decision::Handoff
            }
            "ue" if self.all(&["welcome to unreal editor", "tutorial"]) => {
                Decision::Act(Screen::UnrealTutorial, Gesture::TutorialClose)
            }
            "maya" if self.all(&["outliner", "attribute editor", "persp"]) => Decision::Workspace,
            "houdini" if self.all(&["scene view", "network view", "parameters"]) => {
                Decision::Workspace
            }
            "ue" if self.all(&["outliner", "details", "content drawer"]) => Decision::Workspace,
            _ => Decision::Unknown,
        }
    }
}

/// Re-observe after each action; a repeat of an uncertain effect never
/// authorizes another input, even in a later call on the same task.
pub(super) fn next(
    decision: Decision,
    pending: Option<Screen>,
    actions: usize,
) -> Result<(Screen, Gesture), &'static str> {
    match decision {
        Decision::Workspace if actions > 0 || pending.is_some() => Err("dismissed"),
        Decision::Workspace => Err("workspace_observed"),
        Decision::Unknown => Err("unrecognized"),
        Decision::Handoff => Err("requires_operator"),
        Decision::Act(screen, _) if pending == Some(screen) => Err("transition_unverified"),
        Decision::Act(_, _) if actions >= 2 => Err("budget_exhausted"),
        Decision::Act(screen, gesture) => Ok((screen, gesture)),
    }
}
