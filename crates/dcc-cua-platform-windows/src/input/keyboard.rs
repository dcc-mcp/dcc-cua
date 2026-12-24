//! The Windows foreground input vocabulary. Only names are exposed to callers.
//! Input grants, focus and interruption checks apply independently.
use serde::Serialize;
use std::sync::OnceLock;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;

#[derive(Serialize)]
pub struct Binding {
    name: String,
    aliases: &'static [&'static str],
    #[serde(skip)]
    code: u16,
}

impl Binding {
    fn new(name: impl Into<String>, aliases: &'static [&'static str], code: u16) -> Self {
        Self {
            name: name.into(),
            aliases,
            code,
        }
    }
    fn matches(&self, key: &str) -> bool {
        self.name.eq_ignore_ascii_case(key)
            || self.aliases.iter().any(|a| a.eq_ignore_ascii_case(key))
    }
}

// Both Enter keys have VK_RETURN. Keep the E0 discriminator until encoding,
// including the cleanup path, then pass only the low byte to MapVirtualKeyW.
pub(super) const KEYPAD_ENTER: u16 = 0x100 | VK_RETURN;
pub(crate) const MODIFIER_LIMIT: usize = 4;

#[derive(Serialize)]
pub struct WindowsKeyboardCatalog {
    schema: &'static str,
    pub(super) modifiers: Vec<Binding>,
    pub(super) keys: Vec<Binding>,
    sequence_max_modifiers: usize,
    layout: &'static str,
    scope: &'static str,
}
pub fn windows_keyboard_catalog() -> &'static WindowsKeyboardCatalog {
    static CATALOG: OnceLock<WindowsKeyboardCatalog> = OnceLock::new();
    CATALOG.get_or_init(|| {
        let modifiers = vec![
            Binding::new("Ctrl", &["control", "ctl"], VK_CONTROL),
            Binding::new("Shift", &[], VK_SHIFT),
            Binding::new("Alt", &["menu", "option"], VK_MENU),
            Binding::new(
                "Win",
                &[
                    "meta", "windows", "cmd", "command", "super", "lwin", "leftwin",
                ],
                VK_LWIN,
            ),
            Binding::new(
                "RCtrl",
                &["rcontrol", "rightctrl", "rightcontrol"],
                VK_RCONTROL,
            ),
            Binding::new(
                "LCtrl",
                &["lcontrol", "leftctrl", "leftcontrol"],
                VK_LCONTROL,
            ),
            Binding::new("RShift", &["rightshift"], VK_RSHIFT),
            Binding::new("LShift", &["leftshift"], VK_LSHIFT),
            Binding::new("RAlt", &["rightalt", "altgr", "rmenu"], VK_RMENU),
            Binding::new("LAlt", &["leftalt", "lmenu"], VK_LMENU),
            Binding::new("RWin", &["rightwin", "rightwindows"], VK_RWIN),
        ];
        let mut keys = Vec::new();
        for code in (b'A'..=b'Z').chain(b'0'..=b'9') {
            keys.push(Binding::new(char::from(code), &[], code.into()));
        }
        for n in 1..=24 {
            keys.push(Binding::new(format!("F{n}"), &[], VK_F1 + n - 1));
        }
        const ALIASES: [&[&str]; 10] = [
            &["num0"],
            &["num1"],
            &["num2"],
            &["num3"],
            &["num4"],
            &["num5"],
            &["num6"],
            &["num7"],
            &["num8"],
            &["num9"],
        ];
        for (i, alias) in ALIASES.into_iter().enumerate() {
            keys.push(Binding::new(
                format!("Numpad{i}"),
                alias,
                VK_NUMPAD0 + i as u16,
            ));
        }
        keys.extend([
            Binding::new("Enter", &["return"], VK_RETURN),
            Binding::new("Tab", &[], VK_TAB),
            Binding::new("Escape", &["esc"], VK_ESCAPE),
            Binding::new("Space", &["spacebar", " "], VK_SPACE),
            Binding::new("Backspace", &["back"], VK_BACK),
            Binding::new("Delete", &["del"], VK_DELETE),
            Binding::new("Insert", &["ins"], VK_INSERT),
            Binding::new("Home", &[], VK_HOME),
            Binding::new("End", &[], VK_END),
            Binding::new("PageUp", &["pgup", "prior"], VK_PRIOR),
            Binding::new("PageDown", &["pgdn", "next"], VK_NEXT),
            Binding::new("Left", &["arrowleft"], VK_LEFT),
            Binding::new("Right", &["arrowright"], VK_RIGHT),
            Binding::new("Up", &["arrowup"], VK_UP),
            Binding::new("Down", &["arrowdown"], VK_DOWN),
            Binding::new("CapsLock", &["caps"], VK_CAPITAL),
            Binding::new("ScrollLock", &["scrlk"], VK_SCROLL),
            Binding::new("NumLock", &[], VK_NUMLOCK),
            Binding::new("PrintScreen", &["prtsc", "prtscr", "snapshot"], VK_SNAPSHOT),
            Binding::new("Pause", &["pausebreak"], VK_PAUSE),
            Binding::new("Break", &["cancel"], VK_CANCEL),
            Binding::new("ContextMenu", &["apps", "application"], VK_APPS),
            Binding::new("Clear", &[], VK_CLEAR),
            Binding::new("Help", &[], VK_HELP),
            Binding::new("NumpadEnter", &["num_enter", "numpad_enter"], KEYPAD_ENTER),
            Binding::new(
                "NumpadDecimal",
                &["numpad.", "numpad_decimal", "decimal", "num."],
                VK_DECIMAL,
            ),
            Binding::new(
                "NumpadAdd",
                &["numpad+", "numpad_add", "numadd", "add"],
                VK_ADD,
            ),
            Binding::new(
                "NumpadSubtract",
                &["numpad-", "numpad_subtract", "numsub", "subtract"],
                VK_SUBTRACT,
            ),
            Binding::new(
                "NumpadMultiply",
                &["numpad*", "numpad_multiply", "nummul", "multiply"],
                VK_MULTIPLY,
            ),
            Binding::new(
                "NumpadDivide",
                &["numpad/", "numpad_divide", "numdiv", "divide"],
                VK_DIVIDE,
            ),
            Binding::new("Separator", &["numpadseparator"], VK_SEPARATOR),
            Binding::new("Comma", &[",", "oem_comma"], VK_OEM_COMMA),
            Binding::new("Period", &[".", "dot", "oem_period"], VK_OEM_PERIOD),
            Binding::new("Minus", &["-", "hyphen", "oem_minus"], VK_OEM_MINUS),
            Binding::new(
                "Equal",
                &["=", "equals", "plus", "+", "oem_plus"],
                VK_OEM_PLUS,
            ),
            Binding::new("Semicolon", &[";", "oem_1"], VK_OEM_1),
            Binding::new("Slash", &["/", "oem_2"], VK_OEM_2),
            Binding::new("Backquote", &["`", "grave", "oem_3"], VK_OEM_3),
            Binding::new("BracketLeft", &["[", "leftbracket", "oem_4"], VK_OEM_4),
            Binding::new("Backslash", &["\\", "oem_5"], VK_OEM_5),
            Binding::new("BracketRight", &["]", "rightbracket", "oem_6"], VK_OEM_6),
            Binding::new("Quote", &["'", "apostrophe", "oem_7"], VK_OEM_7),
            Binding::new("OEM8", &["oem_8"], VK_OEM_8),
            Binding::new("IntlBackslash", &["oem_102"], VK_OEM_102),
            Binding::new("Kana", &["hangul"], VK_KANA),
            Binding::new("Kanji", &["hanja"], VK_KANJI),
            Binding::new("Convert", &[], VK_CONVERT),
            Binding::new("NonConvert", &[], VK_NONCONVERT),
            Binding::new("ModeChange", &[], VK_MODECHANGE),
            Binding::new("BrowserBack", &[], VK_BROWSER_BACK),
            Binding::new("BrowserForward", &[], VK_BROWSER_FORWARD),
            Binding::new("BrowserRefresh", &[], VK_BROWSER_REFRESH),
            Binding::new("BrowserStop", &[], VK_BROWSER_STOP),
            Binding::new("BrowserSearch", &[], VK_BROWSER_SEARCH),
            Binding::new("BrowserFavorites", &[], VK_BROWSER_FAVORITES),
            Binding::new("BrowserHome", &[], VK_BROWSER_HOME),
            Binding::new("VolumeMute", &["mute"], VK_VOLUME_MUTE),
            Binding::new("VolumeDown", &[], VK_VOLUME_DOWN),
            Binding::new("VolumeUp", &[], VK_VOLUME_UP),
            Binding::new("MediaNext", &["medianexttrack"], VK_MEDIA_NEXT_TRACK),
            Binding::new("MediaPrevious", &["mediaprevtrack"], VK_MEDIA_PREV_TRACK),
            Binding::new("MediaStop", &[], VK_MEDIA_STOP),
            Binding::new("MediaPlayPause", &["playpause"], VK_MEDIA_PLAY_PAUSE),
            Binding::new("MediaSelect", &[], VK_LAUNCH_MEDIA_SELECT),
        ]);
        WindowsKeyboardCatalog {
            schema: "dcc-cua/windows-keyboard/v1",
            modifiers,
            keys,
            sequence_max_modifiers: MODIFIER_LIMIT,
            layout: "active_windows_layout",
            scope: "foreground_exact_window",
        }
    })
}
fn resolve(list: &[Binding], raw: &str) -> Option<u16> {
    let name = if raw == " " { raw } else { raw.trim() };
    list.iter().find(|k| k.matches(name)).map(|b| b.code)
}
pub(super) fn key(name: &str) -> Option<u16> {
    resolve(&windows_keyboard_catalog().keys, name)
}
pub(super) fn modifier(name: &str) -> Option<u16> {
    resolve(&windows_keyboard_catalog().modifiers, name)
}

pub(crate) fn modifier_family(code: u16) -> u16 {
    match code {
        VK_LCONTROL | VK_RCONTROL => VK_CONTROL,
        VK_LSHIFT | VK_RSHIFT => VK_SHIFT,
        VK_LMENU | VK_RMENU => VK_MENU,
        VK_RWIN => VK_LWIN,
        k => k,
    }
}

/// Canonical catalog name for an inserted modifier virtual key. Match the
/// exact virtual key first so left/right diagnostics keep their side; generic
/// family codes fall back to family matching.
pub(crate) fn modifier_name(code: u16) -> Option<&'static str> {
    let modifiers = &windows_keyboard_catalog().modifiers;
    let family = modifier_family(code);
    modifiers
        .iter()
        .find(|binding| binding.code == code)
        .or_else(|| {
            (family != code)
                .then(|| {
                    modifiers
                        .iter()
                        .find(|binding| modifier_family(binding.code) == family)
                })
                .flatten()
        })
        .map(|binding| binding.name.as_str())
}

/// Canonical lowercase modifier name for a recorded input timeline.
/// The catalog owns all accepted Windows modifier aliases, including
/// side-specific names such as `LShift` and `RWin`.
pub fn timeline_modifier(name: &str) -> Option<&'static str> {
    let name = if name == " " { name } else { name.trim() };
    let binding = windows_keyboard_catalog()
        .modifiers
        .iter()
        .find(|binding| binding.matches(name))?;
    match binding.name.as_str() {
        "Ctrl" | "LCtrl" | "RCtrl" => Some("ctrl"),
        "Shift" | "LShift" | "RShift" => Some("shift"),
        "Alt" | "LAlt" | "RAlt" => Some("alt"),
        "Win" | "RWin" => Some("win"),
        _ => None,
    }
}
#[cfg(test)]
mod tests;
