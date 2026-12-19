//! Command-line argument helpers and stable help text.

use dcc_cua_core::{COMPUTER_USE_ESCALATION_REASONS, MAX_ESCALATION_DETAIL_CHARS};
use std::fmt;
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CliUsageError {
    PixelsOnlyRequiresExactWindow,
    PixelsOnlyConflictsWithEscalation,
}

impl CliUsageError {
    pub(super) fn code(self) -> &'static str {
        match self {
            Self::PixelsOnlyRequiresExactWindow => "missing_required_arguments",
            Self::PixelsOnlyConflictsWithEscalation => "invalid_argument_combination",
        }
    }

    pub(super) fn message(self) -> &'static str {
        match self {
            Self::PixelsOnlyRequiresExactWindow => {
                "snapshot --pixels-only requires both --pid and --window-id"
            }
            Self::PixelsOnlyConflictsWithEscalation => {
                "snapshot --pixels-only skips accessibility and cannot be combined with --escalate"
            }
        }
    }
}

impl fmt::Display for CliUsageError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.message())
    }
}

impl std::error::Error for CliUsageError {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SnapshotMode {
    AccessibilityPreferred,
    PixelsOnly,
}

pub(super) fn snapshot_mode(flags: &[String]) -> Result<SnapshotMode, CliUsageError> {
    if !has_flag(flags, "--pixels-only") {
        return Ok(SnapshotMode::AccessibilityPreferred);
    }
    if flag_value(flags, "--pid").is_none() || flag_value(flags, "--window-id").is_none() {
        return Err(CliUsageError::PixelsOnlyRequiresExactWindow);
    }
    if has_flag(flags, "--escalate") {
        return Err(CliUsageError::PixelsOnlyConflictsWithEscalation);
    }
    Ok(SnapshotMode::PixelsOnly)
}

pub(super) fn read_only_pixels_runtime_requested(
    command: &str,
    flags: &[String],
) -> Result<bool, CliUsageError> {
    Ok(cfg!(target_os = "linux")
        && command == "snapshot"
        && snapshot_mode(flags)? == SnapshotMode::PixelsOnly)
}

const KNOWN_FLAG_NAMES: &[&str] = &[
    "--action",
    "--action-json",
    "--activate",
    "--adaptive-resolution",
    "--agent-name",
    "--allow-external",
    "--app",
    "--apply",
    "--arg",
    "--aumid",
    "--bundle-id",
    "--button",
    "--browser",
    "--by",
    "--capture-visible",
    "--check",
    "--config",
    "--confirm",
    "--cdp-state",
    "--cursor-scale",
    "--delay-ms",
    "--delivery-mode",
    "--diagnostics-dir",
    "--diagnostics-only",
    "--context-only",
    "--duration-ms",
    "--element-index",
    "--element-token",
    "--endpoint",
    "--escalate",
    "--escalation-detail",
    "--escalation-reason",
    "--discover",
    "--expect-filter",
    "--etag",
    "--export-frame",
    "--extension-id",
    "--expect-json",
    "--file-path",
    "--focused",
    "--font-scale",
    "--force",
    "--from-x",
    "--from-y",
    "--generation",
    "--grant",
    "--height",
    "--help",
    "--id",
    "--identity",
    "--image-path",
    "--include-text",
    "--intent",
    "--json",
    "--json-file",
    "--keep-awake",
    "--key",
    "--knowledge-root",
    "--launch-path",
    "--max-depth",
    "--max-elements",
    "--max-updates",
    "--memory-file",
    "--menu",
    "--method",
    "--metrics-output",
    "--modifier",
    "--name",
    "--new-instance",
    "--no-adaptive-resolution",
    "--no-start",
    "--observation-height",
    "--observation-width",
    "--on-screen",
    "--output",
    "--output-dir",
    "--parallel-discovery",
    "--path",
    "--pid",
    "--pixels-only",
    "--poll-ms",
    "--procedure-id",
    "--profile-file",
    "--profile-store",
    "--query",
    "--reference-height",
    "--register-native-host",
    "--replace",
    "--response-format",
    "--route",
    "--scroll-x",
    "--scroll-y",
    "--selector",
    "--session",
    "--showcase",
    "--showcase-dir",
    "--snapshot-transport",
    "--source",
    "--source-dir",
    "--spawn",
    "--stable-samples",
    "--start-minimized",
    "--state",
    "--stdio",
    "--steps",
    "--surface",
    "--tag",
    "--target-dir",
    "--text",
    "--timeout-ms",
    "--title",
    "--tool",
    "--to-x",
    "--to-y",
    "--url",
    "--value",
    "--via",
    "--watch",
    "--width",
    "--window-id",
    "--workspace-tag",
    "--x",
    "--x1",
    "--x2",
    "--y",
    "--y1",
    "--y2",
    "--yes",
    "-h",
];

const LAUNCH_VALUE_FLAG_NAMES: &[&str] = &[
    "--aumid",
    "--bundle-id",
    "--launch-path",
    "--name",
    "--path",
    "--url",
];

pub(super) fn reject_unknown_flags(command: &str, flags: &[String]) -> Result<(), String> {
    for index in flag_indices_for_command(command, flags) {
        let argument = &flags[index];
        let Some(name) = (argument.starts_with("--") || argument == "-h").then(|| {
            argument
                .split_once('=')
                .map_or(argument.as_str(), |(name, _)| name)
        }) else {
            continue;
        };
        if command == "history"
            && matches!(
                name,
                "--days" | "--recent" | "--traffic" | "--current" | "--session-tag"
            )
        {
            continue;
        }
        if !KNOWN_FLAG_NAMES.contains(&name) {
            return Err("unknown option; use `help` to list supported options".into());
        }
        if command == "launch" && argument == "--arg" && index + 1 == flags.len() {
            return Err("--arg requires a value".into());
        }
    }
    Ok(())
}

fn flag_indices(flags: &[String]) -> Vec<usize> {
    flag_indices_with_consumed_values(flags, &[], false)
}

fn launch_flag_indices(flags: &[String]) -> Vec<usize> {
    flag_indices_with_consumed_values(flags, LAUNCH_VALUE_FLAG_NAMES, true)
}

fn flag_indices_for_command(command: &str, flags: &[String]) -> Vec<usize> {
    if command == "launch" {
        launch_flag_indices(flags)
    } else {
        flag_indices(flags)
    }
}

fn flag_indices_with_consumed_values(
    flags: &[String],
    value_flag_names: &[&str],
    opaque_launch_arguments: bool,
) -> Vec<usize> {
    let mut indices = Vec::new();
    let mut index = 0;
    while index < flags.len() {
        if is_flag_token(&flags[index]) {
            indices.push(index);
            // A typed launch argument is opaque even when it begins with `--`.
            let name = flag_name(&flags[index]);
            let has_inline_value = flags[index].contains('=');
            let next_is_consumed_value = !has_inline_value
                && flags.get(index + 1).is_some_and(|next| {
                    value_flag_names.contains(&name)
                        && (!is_flag_token(next) || is_known_flag_token(next))
                });
            let consumes_next =
                (opaque_launch_arguments && flags[index] == "--arg") || next_is_consumed_value;
            index += if consumes_next { 2 } else { 1 };
        } else {
            index += 1;
        }
    }
    indices
}

fn is_flag_token(argument: &str) -> bool {
    argument.starts_with("--") || argument == "-h"
}

fn is_known_flag_token(argument: &str) -> bool {
    is_flag_token(argument) && KNOWN_FLAG_NAMES.contains(&flag_name(argument))
}

fn flag_name(argument: &str) -> &str {
    argument.split_once('=').map_or(argument, |(name, _)| name)
}

pub(super) fn diagnostics_only_requested(command: &str, flags: &[String]) -> Result<bool, String> {
    local_doctor_mode_requested(command, flags, "--diagnostics-only")
}

pub(super) fn context_only_requested(command: &str, flags: &[String]) -> Result<bool, String> {
    local_doctor_mode_requested(command, flags, "--context-only")
}

fn local_doctor_mode_requested(
    command: &str,
    flags: &[String],
    option: &str,
) -> Result<bool, String> {
    let supplied =
        |argument: &str| argument.split_once('=').map_or(argument, |(name, _)| name) == option;
    let flag_indices = if command == "launch" {
        launch_flag_indices(flags)
    } else {
        (0..flags.len()).collect()
    };
    if !supplied(command)
        && !flag_indices
            .into_iter()
            .any(|index| supplied(&flags[index]))
    {
        return Ok(false);
    }
    if command != "doctor" {
        return Err(format!("{option} is supported only by local doctor"));
    }
    if flags.len() != 1 || flags[0] != option {
        return Err(format!(
            "local doctor accepts {option} once, without a value or other arguments"
        ));
    }
    Ok(true)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum HostRouteMode {
    #[default]
    Auto,
    Host,
    Local,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct HostRouteConfig {
    pub(crate) via: HostRouteMode,
    pub(crate) endpoint: Option<String>,
}

pub(crate) fn parse_host_route_config(flags: &[String]) -> Result<HostRouteConfig, String> {
    let via = if has_flag(flags, "--via") {
        let raw = flag_value(flags, "--via")
            .ok_or_else(|| "--via requires a value: auto, host, or local".to_owned())?;
        match raw.as_str() {
            "auto" => HostRouteMode::Auto,
            "host" => HostRouteMode::Host,
            "local" => HostRouteMode::Local,
            _ => return Err("--via must be auto, host, or local".to_owned()),
        }
    } else {
        HostRouteMode::Auto
    };
    let endpoint = if has_flag(flags, "--endpoint") {
        let value = flag_value(flags, "--endpoint")
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| "--endpoint requires a non-empty value".to_owned())?;
        Some(value)
    } else {
        None
    };
    if via == HostRouteMode::Local && endpoint.is_some() {
        return Err("--via local cannot be combined with --endpoint".to_owned());
    }
    Ok(HostRouteConfig { via, endpoint })
}

pub(super) fn flag_value(flags: &[String], name: &str) -> Option<String> {
    flag_value_from_indices(flags, flag_indices(flags), name)
}

pub(super) fn launch_flag_value(flags: &[String], name: &str) -> Option<String> {
    flag_value_from_indices(flags, launch_flag_indices(flags), name)
}

fn flag_value_from_indices(flags: &[String], indices: Vec<usize>, name: &str) -> Option<String> {
    indices.into_iter().find_map(|index| {
        let flag = &flags[index];
        if flag == name {
            flags.get(index + 1).cloned()
        } else {
            inline_flag_value(flag, name).map(str::to_owned)
        }
    })
}

pub(super) fn application_label(flags: &[String]) -> String {
    flag_value(flags, "--app")
        .or_else(|| flag_value(flags, "--title"))
        .unwrap_or_else(|| "Application".into())
}

pub(super) fn flag_values(flags: &[String], name: &str) -> Vec<String> {
    flag_values_from_indices(flags, flag_indices(flags), name)
}

pub(super) fn launch_flag_values(flags: &[String], name: &str) -> Vec<String> {
    flag_values_from_indices(flags, launch_flag_indices(flags), name)
}

fn flag_values_from_indices(flags: &[String], indices: Vec<usize>, name: &str) -> Vec<String> {
    indices
        .into_iter()
        .filter_map(|index| {
            let flag = &flags[index];
            if flag == name {
                flags.get(index + 1).cloned()
            } else {
                inline_flag_value(flag, name).map(str::to_owned)
            }
        })
        .collect()
}

pub(super) fn checked_flag_values(flags: &[String], name: &str) -> Result<Vec<String>, String> {
    let mut values = Vec::new();
    for index in flag_indices(flags) {
        let flag = &flags[index];
        let value = if flag == name {
            let value = flags
                .get(index + 1)
                .ok_or_else(|| format!("{name} requires a value"))?;
            if is_known_flag(value) {
                return Err(format!("{name} requires a value"));
            }
            value.as_str()
        } else if let Some(value) = inline_flag_value(flag, name) {
            value
        } else {
            continue;
        };
        if value.is_empty() {
            return Err(format!("{name} requires a value"));
        }
        values.push(value.to_owned());
    }
    Ok(values)
}

pub(super) fn diagnostics_directory(flags: &[String]) -> Result<Option<PathBuf>, String> {
    let values = checked_flag_values(flags, "--diagnostics-dir")?;
    if values.len() > 1 {
        return Err("--diagnostics-dir must be supplied at most once".into());
    }
    let directory = values.into_iter().next().map(PathBuf::from);
    if directory.as_ref().is_some_and(|path| !path.is_absolute()) {
        return Err("--diagnostics-dir requires an absolute path".into());
    }
    Ok(directory)
}

fn is_known_flag(argument: &str) -> bool {
    let name = argument.split_once('=').map_or(argument, |(name, _)| name);
    KNOWN_FLAG_NAMES.contains(&name)
}

fn inline_flag_value<'a>(argument: &'a str, name: &str) -> Option<&'a str> {
    argument
        .split_once('=')
        .and_then(|(candidate, value)| (candidate == name).then_some(value))
}

pub(super) fn bounded_u32(
    flags: &[String],
    name: &str,
    default: u32,
    maximum: u32,
) -> Result<u32, Box<dyn std::error::Error>> {
    let value = flag_value(flags, name)
        .map(|value| value.parse::<u32>())
        .transpose()?
        .unwrap_or(default);
    if !(1..=maximum).contains(&value) {
        return Err(format!("{name} must be between 1 and {maximum}").into());
    }
    Ok(value)
}

pub(super) fn has_flag(flags: &[String], name: &str) -> bool {
    has_flag_from_indices(flags, flag_indices(flags), name)
}

pub(super) fn launch_has_flag(flags: &[String], name: &str) -> bool {
    has_flag_from_indices(flags, launch_flag_indices(flags), name)
}

fn has_flag_from_indices(flags: &[String], indices: Vec<usize>, name: &str) -> bool {
    indices
        .into_iter()
        .any(|index| flags[index] == name || inline_flag_value(&flags[index], name).is_some())
}

pub(super) fn is_help_request(command: &str, flags: &[String]) -> bool {
    matches!(command, "help" | "--help" | "-h")
        || has_flag_from_indices(flags, flag_indices_for_command(command, flags), "--help")
        || has_flag_from_indices(flags, flag_indices_for_command(command, flags), "-h")
}

pub(super) fn print_help_for(command: &str, flags: &[String]) -> std::io::Result<()> {
    stdoutln!("{}", help_text_for(command, flags));
    Ok(())
}

pub(super) fn help_text_for(command: &str, flags: &[String]) -> String {
    let target = if command == "help" {
        flags.first().map(String::as_str)
    } else {
        Some(command)
    };
    if let Some(help) = target.and_then(action_help) {
        return help;
    }
    global_help_text()
}

pub(super) fn action_help(action: &str) -> Option<String> {
    ACTION_HELP_SPECS
        .iter()
        .find(|spec| spec.name == action)
        .map(ActionHelpSpec::render)
}

struct ActionHelpSpec {
    name: &'static str,
    usage: &'static str,
    action_flags: &'static [&'static str],
    target_selectors: &'static str,
    coordinate_rules: &'static str,
    example: &'static str,
}

impl ActionHelpSpec {
    fn render(&self) -> String {
        let mut lines = vec![
            format!("dcc-cua {}", self.name),
            String::new(),
            "Usage:".to_owned(),
            format!("  {}", self.usage),
        ];
        if !self.action_flags.is_empty() {
            lines.push(String::new());
            lines.push("Action flags:".to_owned());
            for flag in self.action_flags {
                lines.push(format!("  {flag}"));
            }
        }
        lines.extend([
            String::new(),
            "Target selectors:".to_owned(),
            format!("  {}", self.target_selectors),
            format!("  {ACTION_WINDOW_SCOPE_HELP}"),
            String::new(),
            "Coordinate space rules:".to_owned(),
            format!("  {}", self.coordinate_rules),
            String::new(),
            "Delivery modes:".to_owned(),
            format!("  {ACTION_DELIVERY_MODE_HELP}"),
            String::new(),
            "Example:".to_owned(),
            format!("  {}", self.example),
        ]);
        lines.join("\n")
    }
}

const ACTION_WINDOW_SCOPE_HELP: &str = "Window scope: --app APP | --pid PID --window-id ID | --title TITLE [--on-screen] [--activate] [--session ID] [--output FILE]";
const ACTION_DELIVERY_MODE_HELP: &str = "--delivery-mode background|foreground (--activate defaults an omitted delivery mode to foreground)";
const COORD_OPTIONAL_SEMANTIC_RULES: &str = "--x/--y are non-negative pixel coordinates in the latest exact-window screenshot (not UIA virtual-desktop bounds). Coordinate actions require --observation-width W and --observation-height H from snapshot.coordinate_space; element selectors do not.";
const COORD_ONLY_XY_RULES: &str = "--x/--y are non-negative pixel coordinates in the latest exact-window screenshot (not UIA virtual-desktop bounds). Requires --observation-width W and --observation-height H from snapshot.coordinate_space.";
const COORD_ONLY_DRAG_RULES: &str = "--from-x/--from-y and --to-x/--to-y are non-negative pixel coordinates in the latest exact-window screenshot (not UIA virtual-desktop bounds). Requires --observation-width W and --observation-height H from snapshot.coordinate_space.";
const SEMANTIC_ONLY_RULES: &str = "Semantic-only action: targets an accessibility element via --element-index or --element-token; --x/--y and --observation-width/--observation-height are not accepted.";

const ACTION_HELP_SPECS: &[ActionHelpSpec] = &[
    ActionHelpSpec {
        name: "click",
        usage: "dcc-cua click (--x X --y Y --observation-width W --observation-height H | --element-index N | --element-token TOKEN) [--button left|middle|right] [--duration-ms N] [--delivery-mode background|foreground] [WINDOW_FLAGS]",
        action_flags: &[
            "--button left|middle|right   Mouse button to click",
            "--duration-ms N              Hold duration in milliseconds",
        ],
        target_selectors: "--x X --y Y | --element-index N | --element-token TOKEN (mutually exclusive)",
        coordinate_rules: COORD_OPTIONAL_SEMANTIC_RULES,
        example: "dcc-cua click --app chrome.exe --x 100 --y 100 --observation-width 1568 --observation-height 931",
    },
    ActionHelpSpec {
        name: "double-click",
        usage: "dcc-cua double-click (--x X --y Y --observation-width W --observation-height H | --element-index N | --element-token TOKEN) [--button left|middle|right] [--delivery-mode background|foreground] [WINDOW_FLAGS]",
        action_flags: &["--button left|middle|right   Mouse button to double-click"],
        target_selectors: "--x X --y Y | --element-index N | --element-token TOKEN (mutually exclusive)",
        coordinate_rules: COORD_OPTIONAL_SEMANTIC_RULES,
        example: "dcc-cua double-click --app chrome.exe --x 100 --y 100 --observation-width 1568 --observation-height 931",
    },
    ActionHelpSpec {
        name: "right-click",
        usage: "dcc-cua right-click (--x X --y Y --observation-width W --observation-height H | --element-index N | --element-token TOKEN) [--button left|middle|right] [--delivery-mode background|foreground] [WINDOW_FLAGS]",
        action_flags: &["--button left|middle|right   Mouse button override (default: right)"],
        target_selectors: "--x X --y Y | --element-index N | --element-token TOKEN (mutually exclusive)",
        coordinate_rules: COORD_OPTIONAL_SEMANTIC_RULES,
        example: "dcc-cua right-click --app chrome.exe --x 100 --y 100 --observation-width 1568 --observation-height 931",
    },
    ActionHelpSpec {
        name: "toggle",
        usage: "dcc-cua toggle (--x X --y Y --observation-width W --observation-height H | --element-index N | --element-token TOKEN) [--button left|middle|right] [--delivery-mode background|foreground] [WINDOW_FLAGS]",
        action_flags: &["--button left|middle|right   Mouse button when toggling coordinates"],
        target_selectors: "--x X --y Y | --element-index N | --element-token TOKEN (mutually exclusive)",
        coordinate_rules: COORD_OPTIONAL_SEMANTIC_RULES,
        example: "dcc-cua toggle --app chrome.exe --element-index 14",
    },
    ActionHelpSpec {
        name: "drag",
        usage: "dcc-cua drag --from-x X --from-y Y --to-x X --to-y Y --observation-width W --observation-height H [--button B] [--modifier M ...] [--duration-ms N] [--steps N] [--delivery-mode background|foreground] [WINDOW_FLAGS]",
        action_flags: &[
            "--from-x X --from-y Y        Drag start coordinates (required)",
            "--to-x X --to-y Y            Drag end coordinates (required)",
            "--button B                   Mouse button to hold during drag",
            "--modifier M                 Repeatable modifier key (e.g. CTRL, SHIFT, ALT)",
            "--duration-ms N              Total drag duration in milliseconds",
            "--steps N                    Number of intermediate move steps",
        ],
        target_selectors: "--from-x X --from-y Y --to-x X --to-y Y (coordinate-only; element selectors are not accepted)",
        coordinate_rules: COORD_ONLY_DRAG_RULES,
        example: "dcc-cua drag --app chrome.exe --from-x 100 --from-y 100 --to-x 300 --to-y 200 --observation-width 1568 --observation-height 931 --duration-ms 750 --steps 32",
    },
    ActionHelpSpec {
        name: "type",
        usage: "dcc-cua type --text TEXT (--focused | --x X --y Y --observation-width W --observation-height H | --element-index N | --element-token TOKEN) [--delay-ms N] [--delivery-mode background|foreground] [WINDOW_FLAGS]",
        action_flags: &[
            "--text TEXT                  Text to type (required)",
            "--focused                    Type into the currently focused control",
            "--delay-ms N                 Inter-character delay in ms (not supported with --x/--y)",
        ],
        target_selectors: "--focused | --x X --y Y | --element-index N | --element-token TOKEN (mutually exclusive; one required)",
        coordinate_rules: COORD_OPTIONAL_SEMANTIC_RULES,
        example: "dcc-cua type --app chrome.exe --text \"hello\" --focused",
    },
    ActionHelpSpec {
        name: "set-text",
        usage: "dcc-cua set-text --text TEXT (--element-index N | --element-token TOKEN) [--delivery-mode background|foreground] [WINDOW_FLAGS]",
        action_flags: &[
            "--text TEXT                  Text to assign to the target element (required)",
        ],
        target_selectors: "--element-index N | --element-token TOKEN (mutually exclusive; one required)",
        coordinate_rules: SEMANTIC_ONLY_RULES,
        example: "dcc-cua set-text --app chrome.exe --element-index 15 --text \"Published\"",
    },
    ActionHelpSpec {
        name: "set-value",
        usage: "dcc-cua set-value --value VALUE (--element-index N | --element-token TOKEN) [--delivery-mode background|foreground] [WINDOW_FLAGS]",
        action_flags: &[
            "--value VALUE                Value to assign to the target element (required)",
        ],
        target_selectors: "--element-index N | --element-token TOKEN (mutually exclusive; one required)",
        coordinate_rules: SEMANTIC_ONLY_RULES,
        example: "dcc-cua set-value --app chrome.exe --element-index 15 --value Published",
    },
    ActionHelpSpec {
        name: "press",
        usage: "dcc-cua press --key K [--modifier M ...] [--x X --y Y --observation-width W --observation-height H | --element-index N | --element-token TOKEN] [--delivery-mode background|foreground] [WINDOW_FLAGS]",
        action_flags: &[
            "--key K                      Key name to press (required)",
            "--modifier M                 Repeatable modifier key (e.g. CTRL, SHIFT, ALT)",
        ],
        target_selectors: "optional [--x X --y Y | --element-index N | --element-token TOKEN] (mutually exclusive)",
        coordinate_rules: COORD_OPTIONAL_SEMANTIC_RULES,
        example: "dcc-cua press --app chrome.exe --key S --modifier CTRL",
    },
    ActionHelpSpec {
        name: "hotkey",
        usage: "dcc-cua hotkey --key K --key K ... [--x X --y Y --observation-width W --observation-height H | --element-index N | --element-token TOKEN] [--delivery-mode background|foreground] [WINDOW_FLAGS]",
        action_flags: &[
            "--key K                      Key in the chord (repeat at least twice, e.g. --key CTRL --key L)",
        ],
        target_selectors: "optional [--x X --y Y | --element-index N | --element-token TOKEN] (mutually exclusive)",
        coordinate_rules: COORD_OPTIONAL_SEMANTIC_RULES,
        example: "dcc-cua hotkey --app chrome.exe --key CTRL --key L",
    },
    ActionHelpSpec {
        name: "scroll",
        usage: "dcc-cua scroll [--scroll-x N] [--scroll-y N] [--by line|page] [--x X --y Y --observation-width W --observation-height H | --element-index N | --element-token TOKEN] [--delivery-mode background|foreground] [WINDOW_FLAGS]",
        action_flags: &[
            "--scroll-x N                 Horizontal scroll ticks (negative=left, positive=right)",
            "--scroll-y N                 Vertical scroll ticks (negative=up, positive=down)",
            "--by line|page               Scroll unit granularity",
        ],
        target_selectors: "--x X --y Y | --element-index N | --element-token TOKEN (mutually exclusive; scroll requires --scroll-x/--scroll-y, coordinates, or an element selector)",
        coordinate_rules: COORD_OPTIONAL_SEMANTIC_RULES,
        example: "dcc-cua scroll --app UE5Editor.exe --scroll-x 4 --by page --x 600 --y 900 --observation-width 1568 --observation-height 931",
    },
    ActionHelpSpec {
        name: "move",
        usage: "dcc-cua move --x X --y Y --observation-width W --observation-height H [--delivery-mode background|foreground] [WINDOW_FLAGS]",
        action_flags: &[
            "--x X --y Y                  Target cursor coordinates in exact-window space (required)",
        ],
        target_selectors: "--x X --y Y (coordinate-only; element selectors are not accepted)",
        coordinate_rules: COORD_ONLY_XY_RULES,
        example: "dcc-cua move --app chrome.exe --x 100 --y 100 --observation-width 1568 --observation-height 931",
    },
];

pub(super) fn global_help_text() -> String {
    [
        r#"dcc-cua

  version | --version | -V
  list [--app APP] [--pid PID] [--window-id ID] [--title TITLE] [--on-screen] [--workspace-tag TAG] [--via auto|host|local] [--endpoint PATH]
  wait-window --app APP|--pid PID|--window-id ID|--title TITLE [--on-screen] [--timeout-ms N] [--poll-ms N]
  apps [--via auto|host|local] [--endpoint PATH]
  tools                                      # list tools and their unscoped CLI call compatibility
  call --tool NAME [--json JSON|--json-file PATH] [--app APP|--pid PID --window-id ID] [--output FILE]
                                   # browser/launch tools require mcp-server start_task or the launch subcommand
  ping [--endpoint PATH|--spawn BINARY] [--agent-name NAME]
  interrupt-all [--endpoint PATH]
  host-call --method NAME [--json JSON|--json-file PATH] [--endpoint PATH|--spawn BINARY] [--agent-name NAME] [--snapshot-transport binary_frame|shared_memory] [--output FILE]
  host-batch --json JSON_ARRAY [--endpoint PATH|--spawn BINARY] [--agent-name NAME] [--snapshot-transport binary_frame|shared_memory] [--output-dir DIR]
  host-jsonl [--endpoint PATH|--spawn BINARY] [--agent-name NAME] [--parallel-discovery] [--showcase] [--showcase-dir DIR] [--snapshot-transport binary_frame|shared_memory] [--response-format host|mcp] [--output-dir DIR] [--metrics-output FILE]
  task-jsonl [--diagnostics-dir PATH] [--via auto|host|local] [--endpoint PATH]
                                   # one terminal task service connection; send id, name and arguments per line
  task-script (--json JSON|--json-file PATH|--json-file -) [--check] [--diagnostics-dir PATH] [--via auto|host|local] [--endpoint PATH]
                                   # declarative deterministic step macro over one bounded task session
  mcp-server [--diagnostics-dir PATH] [--via auto|host|local] [--endpoint PATH]
                                   # automation-first stdio MCP bridge; auto-routes to Resident Host on non-interactive desktops
  history [--days 1..30] [--recent 0..100] [--traffic user|benchmark|all] [--current|--session-tag TAG] [--diagnostics-dir PATH]
  connections [--diagnostics-dir PATH] # read-only local MCP connection records; no Host/UI startup
  host-ensure [--endpoint PATH] [--grant existing-profile]
  host-install [--endpoint PATH] [--no-start]
                                   # register Resident Host logon auto-start (Windows schtasks / macOS launchd / Linux systemd)
  host-uninstall                   # remove Resident Host logon auto-start service
  browser-extension plan|status|install-native-host --browser chrome|edge|firefox --extension-id PUBLISHED_ID [--cdp-state available|unavailable]
  browser-extension update --browser chrome|edge|firefox [--check|--apply] [--source-dir PATH] [--target-dir PATH] [--extension-id ID] [--register-native-host]
  config show|init|set [--config PATH] [--cursor-scale F] [--font-scale F] [--adaptive-resolution|--no-adaptive-resolution] [--reference-height PX]
  memory plan-list|plan-query|plan-forget [--procedure-id SCOPE_DIGEST] [--memory-file PATH]
  memory list|query|clear [--tag TAG] [--id PROFILE --surface SURFACE --intent INTENT] [--procedure-id ID] [--memory-file PATH]
  manifest
  profiles [--state valid|invalid|all] [--profile-store DIR]
                                   # default: list only usable built-in and installed profiles; invalid shows package diagnostics
  profile validate PACKAGE_DIR [--profile-store DIR]
  profile install PACKAGE_DIR [--replace] [--profile-store DIR]
  profile uninstall ID --confirm [--profile-store DIR]
  profile match --app APP [--title TITLE] [--version VERSION]
  profile context --id PROFILE [--identity NAMESPACE=VALUE]... [--selector KEY=VALUE]... [--profile-store DIR] [--knowledge-root DIR]
  profile --id ue|maya|3dsmax|blender|houdini|nuke|fab|outlook|... [--profile-file PATH] [--app APP] [--surface ID] [--query TARGET] [--action ACTION] [--activate] [--max-elements N] [--max-depth N]
  profile-state --id PROFILE|--profile-file PATH [--source ID] [--etag ETAG] [--watch] [--poll-ms N] [--max-updates N]
  update [check|apply|--check|--apply]
  update policy [show|set <ask|auto|off> [--yes]]
  desktop-snapshot [--output FILE]
  screen-size
  cursor-position
  launch --name NAME|--bundle-id ID|--aumid ID|--path PATH|--launch-path PATH [--url URL] [--arg ARG] [--new-instance] [--start-minimized]
  terminate --app APP|--pid PID|--window-id ID|--title TITLE --confirm [--allow-external]
  snapshot --app APP|--pid PID|--window-id ID|--title TITLE [--pixels-only] [--activate] [--escalate --escalation-reason REASON] [--escalation-detail NOTE] [--output FILE]
  capture-proof --pid PID --window-id ID (Windows; content-free native metadata only)
  restore-activate --pid PID --window-id ID
  set-window-frame --app APP|--pid PID --window-id ID --x N --y N --width N --height N
  invoke-menu --app APP|--pid PID --window-id ID --menu TOP [--menu CHILD ...]
  act --app APP|--pid PID|--window-id ID|--title TITLE --action-json JSON [--observation-width W --observation-height H] [--output FILE]
  verify --app APP|--pid PID|--window-id ID|--title TITLE --expect-json JSON [--timeout-ms N] [--stable-samples N]
  desktop-act --action-json JSON [--session ID] [--output FILE]
  clipboard-read --app APP|--pid PID|--window-id ID|--title TITLE [--include-text]
  clipboard-write --app APP|--pid PID|--window-id ID|--title TITLE --text TEXT|--image-path FILE|--file-path FILE
  file-dialog --window-id BROWSER_ID [--expect-filter TEXT] --file-path ABS_PATH   # fill + confirm #32770 picker
  file-dialog --window-id BROWSER_ID --discover                                    # read-only dialog discovery
  doctor [--route full|visual|semantic] [--via auto|host|local] [--endpoint PATH|--spawn BINARY]
  doctor --context-only            # borrowed current-executor metadata; no input-desktop/cursor/foreground queries
  doctor --diagnostics-only        # local diagnostics including cursor probes; no SDK startup
  host [--stdio|--endpoint PATH] [--grant existing-profile] [--keep-awake]

Connection lifetime: keep one mcp-server stdio connection open from start_task through stop_task. Task IDs and opaque observation refs cannot resume after reconnecting. Separate CLI/host-call invocations do not share sessions; host-ensure does not issue task grants. See manifest.connection_lifetime.

Host uses versioned big-endian JSON frames. Hello version 1 negotiates binary-frame or shared-memory snapshots and supports request_id correlation."#
            .to_owned(),
        "Profiles are built-in, installed from ~/.dcc-cua/profiles, or loaded explicitly from JSON; package installation copies declarative content only and never launches bundled code. snapshot --pid PID --window-id ID --pixels-only skips accessibility and captures only that exact native window; it never falls back to a whole-desktop screenshot. Add --activate to activate and then capture the same exact PID/HWND in one session; native identity, geometry, overlay-exclusion and occlusion proofs still apply. --pixels-only cannot combine with --escalate. Window snapshots/actions accept --escalate --escalation-reason REASON for legacy visual fallback routes.".to_owned(),
        "terminate defaults to runtime-owned processes. --allow-external is an explicit risk acknowledgement for terminating one externally launched exact target; it still requires --confirm and revalidates the live PID/window and process fingerprint immediately before termination.".to_owned(),
        escalation_reason_help(),
        "Zoom: zoom --app APP --x1 N --y1 N --x2 N --y2 N [--output FILE].".to_owned(),
        "Friendly window actions accept --delivery-mode background|foreground. x/y and drag paths are non-negative coordinates in the latest exact-window screenshot (not UIA virtual-desktop bounds). Coordinate actions require --observation-width and --observation-height from snapshot.coordinate_space. Desktop actions use signed virtual-desktop coordinates. Actions: click [--x X --y Y|--element-index N|--element-token TOKEN] [--button left|middle|right --duration-ms N], double-click/right-click/toggle [--x X --y Y|--element-index N|--element-token TOKEN] [--button left|middle|right], drag --from-x X --from-y Y --to-x X --to-y Y [--button B --modifier M --duration-ms N --steps N], type [--text TEXT] [--focused|--x X --y Y|--element-index N], set-text/set-value, press [--key K] [--modifier M] [--x X --y Y|--element-index N], hotkey [--key K ...] [--x X --y Y], scroll [--scroll-x N|--scroll-y N] [--by line|page] [--x X --y Y|--element-index N], move.".to_owned(),
        "Action help: run dcc-cua <action> --help (or dcc-cua help <action>) for action-specific flags, accepted target selectors, coordinate space rules, delivery modes, and an example.".to_owned(),
        "Coordinate mapping: list bounds, window-state bounds/visible_bounds, and snapshot.coordinate_space.source_rect are all in physical_desktop_pixels (device pixels; dpi and dpi_scale are reported when available). Do not apply screen-size scale_factor to them. snapshot.coordinate_space width/height are the encoded PNG pixel dimensions (exact_window_image_pixels). screen_x = bounds.x + x * bounds.width / observation_width; screen_y = bounds.y + y * bounds.height / observation_height (where bounds is source_rect). accessibility.elements[].bounds are raw virtual_desktop coordinates; bounds_observation and center_observation are pre-mapped into exact_window_image_pixels for --x/--y. When bounds_coordinate_mismatch is true (bounds_confidence=low), that subtree's accessibility scale disagrees with source_rect (for example a DPI-scaled embedded web view) — inspect the screenshot or use semantic selectors instead of trusting raw UIA bounds.".to_owned(),
        "Snapshot activation: when snapshot --activate receives foreground_activation_refused with background_delivery_viable=true, it preserves the exact PID/HWND session, captures without foreground activation, and reports activation.status=refused_fallback_background. Every other activation error remains fatal.".to_owned(),
        "Semantic tree: accessibility --app APP [--max-elements N] [--max-depth N]. no_accessibility_provider is permanent for that window class: do not retry accessibility; use snapshot --pixels-only plus OCR or another perception layer. Window: window-state|activate|restore-activate|set-window-frame|invoke-menu. restore-activate requires an exact --pid/--window-id pair.".to_owned(),
    ]
    .join("\n")
}

pub(super) fn escalation_reason_help() -> String {
    let values = COMPUTER_USE_ESCALATION_REASONS
        .iter()
        .map(|reason| format!("{} ({})", reason.value, reason.meaning))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "Escalation reasons: {values}. Use --escalation-detail NOTE for an optional audit note of at most {MAX_ESCALATION_DETAIL_CHARS} characters."
    )
}

#[cfg(test)]
mod tests;
