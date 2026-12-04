//! Fire-and-forget JSONL Swarm Cursor overlay service (`dcc-cua swarm-cursors`).
//!
//! Reads newline-delimited `SwarmCursorCommand` JSON from stdin and pushes
//! updates into `dcc_cua_indicator::swarm_cursors::SwarmOverlayHandle` without
//! blocking the caller on animations or rendering.
//!
//! CLI flags:
//! - `--window-id <HWND>` (required): exact target native window handle
//! - `--capture-visible`: expose overlay to screen capture / OBS (`WDA_NONE`)
//! - `--cursor-style voxy|hexie|nody|goop|classic`: renderer style (default `voxy`, or `DCC_CUA_CURSOR_STYLE`)
//! - `--skin <preset|path|json>`: override `dcc-cua.skin.v1` pack (also reads `DCC_CUA_SKIN_JSON`, `DCC_CUA_SKIN_PATH`, `DCC_CUA_SKIN`, `.dcc-mcp/cua-skin.json`, `~/.dcc-mcp/cua-skin.json`)
//! - `--lod auto|full|compact|hive`: density level-of-detail (default `auto`)
//! - `--dock frame|off|hud|feed`: skin-colored breathing target border (`frame`, default), off, or HUD pill/feed
//! - `--hud-title <TEXT>`: custom HUD title banner
//! - `--export-frame <PATH>`: optional BGRA frame export for non-DWM compositors

use std::io::{self, BufRead, Write};

use dcc_cua_indicator::swarm_cursors::{
    SwarmOverlayConfig, SwarmOverlayHandle, resolve_cua_config, resolve_skin_from_config,
};
use dcc_cua_protocol::swarm_cursors::{
    SWARM_CURSOR_SCHEMA, SwarmBodyShape, SwarmControlVerb, SwarmCursorCommand, SwarmCursorStyle,
    SwarmOverlaySettings, SwarmSkinSpec,
};
use serde_json::json;

use crate::cli_args::{flag_value, has_flag};
use crate::cua_config::parse_cli_config_overrides;

pub(crate) fn run(flags: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let raw_hwnd = flag_value(flags, "--window-id")
        .ok_or("swarm-cursors requires --window-id <native-window-handle>")?;
    let window_handle = parse_window_handle(&raw_hwnd)?;
    let capture_visible = has_flag(flags, "--capture-visible");
    let export_frame_path = flag_value(flags, "--export-frame").map(std::path::PathBuf::from);
    let overrides = parse_cli_config_overrides(flags)?;
    let resolved_cfg = resolve_cua_config(&overrides)
        .map_err(|msg| io::Error::new(io::ErrorKind::InvalidData, msg))?;
    let (mut resolved_skin, skin_source, has_configured_skin) =
        resolve_skin_from_config(&resolved_cfg)
            .map_err(|msg| io::Error::new(io::ErrorKind::InvalidData, msg))?;

    let explicit_style = overrides.cursor_style.or_else(|| {
        resolved_cfg
            .sources
            .get("cursor_style")
            .filter(|src| src.as_str() != "default")
            .and(resolved_cfg.effective.cursor_style)
    });
    let cursor_style = match explicit_style {
        None => Some(match resolved_skin.body_shape {
            SwarmBodyShape::VoxySubd
            | SwarmBodyShape::OrbBot
            | SwarmBodyShape::DiamondPrism
            | SwarmBodyShape::CustomSprite
            | SwarmBodyShape::SpriteAtlas => SwarmCursorStyle::Voxy,
            SwarmBodyShape::HexieProtocol => SwarmCursorStyle::Hexie,
            SwarmBodyShape::NodyBezier => SwarmCursorStyle::Nody,
            SwarmBodyShape::GoopCat => SwarmCursorStyle::Goop,
            SwarmBodyShape::ClassicPointer => SwarmCursorStyle::Classic,
        }),
        Some(SwarmCursorStyle::Voxy) => {
            if !has_configured_skin {
                resolved_skin = SwarmSkinSpec::voxy_default();
            }
            Some(SwarmCursorStyle::Voxy)
        }
        Some(SwarmCursorStyle::Hexie) => {
            if !has_configured_skin {
                resolved_skin = SwarmSkinSpec::hexie_preset();
            }
            Some(SwarmCursorStyle::Hexie)
        }
        Some(SwarmCursorStyle::Nody) => {
            if !has_configured_skin {
                resolved_skin = SwarmSkinSpec::nody_preset();
            }
            Some(SwarmCursorStyle::Nody)
        }
        Some(SwarmCursorStyle::Goop) => {
            if !has_configured_skin {
                resolved_skin = SwarmSkinSpec::goop_preset();
            }
            Some(SwarmCursorStyle::Goop)
        }
        Some(SwarmCursorStyle::Classic) => Some(SwarmCursorStyle::Classic),
    };
    let lod = resolved_cfg.effective.lod;
    let dock = resolved_cfg.effective.dock;
    let hud_title = resolved_cfg.effective.hud_title.clone();
    let cursor_scale = resolved_cfg.effective.cursor_scale;
    let font_scale = resolved_cfg.effective.font_scale;
    let adaptive_resolution = resolved_cfg.effective.adaptive_resolution;
    let reference_height = resolved_cfg.effective.reference_height;
    let skin_id = resolved_skin.id.clone();
    let body_shape = resolved_skin.body_shape;

    let mut overlay = SwarmOverlayHandle::start(SwarmOverlayConfig {
        target_window_handle: window_handle,
        capture_visible,
        export_frame_path,
        initial_settings: SwarmOverlaySettings {
            cursor_style,
            skin_name: Some(skin_id.clone()),
            skin: Some(resolved_skin),
            lod,
            dock,
            hud_title,
            metrics_text: None,
            cursor_scale,
            font_scale,
            adaptive_resolution,
            reference_height,
            safe_zone_patrol: None,
        },
    })
    .map_err(io::Error::other)?;

    {
        let mut stdout = io::stdout().lock();
        writeln!(
            stdout,
            "{}",
            json!({
                "type": "swarm_cursors_ready",
                "schema": SWARM_CURSOR_SCHEMA,
                "window_handle": window_handle,
                "overlay_window_handle": overlay.overlay_window_handle(),
                "overlay_window_title": overlay.overlay_window_title(),
                "capture_visible": capture_visible,
                "cursor_style": cursor_style,
                "skin_id": skin_id,
                "skin_source": skin_source,
                "body_shape": body_shape,
                "lod": lod,
                "dock": dock,
                "cursor_scale": cursor_scale,
                "font_scale": font_scale,
                "adaptive_resolution": adaptive_resolution,
                "reference_height": reference_height,
                "pid": std::process::id(),
            })
        )?;
        stdout.flush()?;
    }

    let stdin = io::stdin();
    let mut line = String::new();
    let mut reader = stdin.lock();
    loop {
        line.clear();
        let read = reader.read_line(&mut line)?;
        if read == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let command: SwarmCursorCommand = match serde_json::from_str(trimmed) {
            Ok(command) => command,
            Err(error) => {
                let _ = writeln!(
                    io::stderr().lock(),
                    "{}",
                    json!({"type": "swarm_cursor_error", "error": error.to_string()})
                );
                continue;
            }
        };
        match command {
            SwarmCursorCommand::Control {
                cmd: SwarmControlVerb::Quit,
            } => break,
            SwarmCursorCommand::Control {
                cmd: SwarmControlVerb::Clear,
            } => overlay.clear(),
            SwarmCursorCommand::Configure { configure } => overlay.configure(*configure),
            SwarmCursorCommand::Batch { batch } => {
                for event in batch {
                    let _ = overlay.push_event(event);
                }
            }
            SwarmCursorCommand::Event(event) => {
                let _ = overlay.push_event(*event);
            }
        }
    }

    overlay.stop();
    Ok(())
}

fn parse_window_handle(raw: &str) -> Result<u64, String> {
    let trimmed = raw.trim();
    if let Some(hex) = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
    {
        u64::from_str_radix(hex, 16).map_err(|_| format!("invalid hex --window-id: {raw}"))
    } else {
        trimmed
            .parse::<u64>()
            .map_err(|_| format!("invalid integer --window-id: {raw}"))
    }
}
