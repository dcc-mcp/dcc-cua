//! Non-blocking, 60fps multi-agent Swarm Cursor overlay engine.
//!
//! Renders arbitrary parallel agent cursors with distinct theme colors, vector
//! bot avatars, tool-specific pointer shapes, progress arcs/bars (`Smooth 50%`),
//! auto-fading action comment toasts (`Moved to (x, y)` / `Clicked X`), click
//! pulse ripples, motion trails, and rubber-band guides — with zero blocking on
//! the caller's execution hot path.

#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) mod canvas;
pub mod config;
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) mod dynamics;
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) mod goop;
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) mod sprites;
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) mod state;
#[cfg(windows)]
mod windows_overlay;
#[cfg(windows)]
pub(crate) use windows_overlay::{SwarmOverlaySuppressionGuard, SwarmOverlaySuppressionSource};

use std::path::PathBuf;

use dcc_cua_protocol::swarm_cursors::{SwarmCursorEvent, SwarmOverlaySettings, SwarmSkinSpec};

pub use config::{
    CliConfigOverrides, DiscoveredSkin, ResolvedCuaConfig, ResolvedOverlayScales,
    compute_adaptive_scales, default_home_config_path, discover_available_skins,
    load_skin_spec_with_paths, parse_companion_mode_str, resolve_cua_config, resolve_cua_home_dir,
    resolve_skin_from_config, write_config_file,
};

/// Window title used by the native Swarm Cursor overlay window.
pub const OVERLAY_WINDOW_TITLE: &str = "DCC-CUA Swarm Cursors Overlay";

/// Configuration for one window-bound Swarm Cursor overlay instance.
#[derive(Debug, Clone, PartialEq)]
pub struct SwarmOverlayConfig {
    /// Exact native target window handle (HWND on Windows).
    pub target_window_handle: u64,
    /// When `false` (default for VLM capture), sets `WDA_EXCLUDEFROMCAPTURE` so
    /// screenshots stay clean with zero hide/restore locking overhead.
    /// When `true` (e.g. OBS showcase recording), keeps cursors visible to capture.
    pub capture_visible: bool,
    /// Optional path where the overlay writes its latest rendered premultiplied
    /// BGRA32 frame (`b"SWMR" + width:u32le + height:u32le + bgra`) for
    /// non-DWM / isolated-desktop compositors and verification harnesses.
    pub export_frame_path: Option<PathBuf>,
    /// Initial LOD, Swarm Command Dock mode, and HUD title settings.
    pub initial_settings: SwarmOverlaySettings,
}

/// Fire-and-forget handle to a live 60fps Swarm Cursor overlay.
pub struct SwarmOverlayHandle {
    #[cfg(windows)]
    inner: windows_overlay::WindowsSwarmOverlay,
    #[cfg(not(windows))]
    _config: SwarmOverlayConfig,
}

impl SwarmOverlayHandle {
    /// Start a non-activating, click-through Swarm Cursor overlay bound to
    /// `config.target_window_handle`.
    pub fn start(config: SwarmOverlayConfig) -> Result<Self, String> {
        #[cfg(windows)]
        {
            Ok(Self {
                inner: windows_overlay::WindowsSwarmOverlay::start(config)?,
            })
        }
        #[cfg(not(windows))]
        {
            Ok(Self { _config: config })
        }
    }

    /// Native window handle (HWND on Windows) of the overlay window itself.
    pub fn overlay_window_handle(&self) -> u64 {
        #[cfg(windows)]
        {
            self.inner.hwnd_raw()
        }
        #[cfg(not(windows))]
        {
            0
        }
    }

    #[cfg(windows)]
    pub(crate) fn suppression_source(&self) -> SwarmOverlaySuppressionSource {
        self.inner.suppression_source()
    }

    /// Window title of the overlay window itself.
    pub fn overlay_window_title(&self) -> &'static str {
        OVERLAY_WINDOW_TITLE
    }

    /// Push one cursor telemetry update without blocking (< 5µs).
    pub fn push_event(&self, event: SwarmCursorEvent) -> Result<(), String> {
        let normalized = event.normalized()?;
        #[cfg(windows)]
        self.inner.push_event(normalized);
        #[cfg(not(windows))]
        let _ = normalized;
        Ok(())
    }

    /// Update LOD, Command Dock mode, or HUD telemetry title without blocking.
    pub fn configure(&self, settings: SwarmOverlaySettings) {
        let normalized = settings.normalized();
        #[cfg(windows)]
        self.inner.configure(normalized);
        #[cfg(not(windows))]
        let _ = normalized;
    }

    /// Clear all active cursors immediately.
    pub fn clear(&self) {
        #[cfg(windows)]
        self.inner.clear();
    }

    /// Stop the overlay cleanly and release its native window and render thread.
    pub fn stop(&mut self) {
        #[cfg(windows)]
        self.inner.stop();
    }
}

/// Resolve a `dcc-cua.skin.v1` skin pack with full layered config precedence:
///
/// 1. Explicit CLI `--skin <preset|id|codex:id|path|json>` argument
/// 2. `DCC_CUA_SKIN_JSON` / `DCC_CUA_SKIN_PATH` / `DCC_CUA_SKIN` env vars
/// 3. Workspace `.dcc-mcp/cua-config.json` / `.dcc-mcp/cua-skin.json`
/// 4. User Home `$DCC_CUA_HOME/config.json` (default `~/.dcc-cua/config.json`) / `~/.dcc-mcp/cua-skin.json`
/// 5. Built-in default: **Voxy** (`SwarmSkinSpec::voxy_default()`)
pub fn resolve_skin_spec(cli_skin: Option<&str>) -> Result<SwarmSkinSpec, String> {
    resolve_skin_spec_with_source(cli_skin).map(|(skin, _)| skin)
}

/// Same precedence as [`resolve_skin_spec`], also returning whether an explicit CLI,
/// environment variable, or config/skin file was matched (`true`) versus falling back
/// to the built-in default Voxy skin (`false`).
pub fn resolve_skin_spec_with_source(
    cli_skin: Option<&str>,
) -> Result<(SwarmSkinSpec, bool), String> {
    let overrides = CliConfigOverrides {
        skin: cli_skin.map(str::to_owned),
        ..CliConfigOverrides::default()
    };
    let resolved = resolve_cua_config(&overrides)?;
    let (skin, _source, explicit) = resolve_skin_from_config(&resolved)?;
    Ok((skin, explicit))
}

/// Load a skin pack from a built-in preset name, `codex:<pet-id>` shorthand,
/// inline JSON object, skin slug in default search paths, or file/folder path.
pub fn load_skin_spec_source(spec: &str) -> Result<SwarmSkinSpec, String> {
    let resolved = resolve_cua_config(&CliConfigOverrides::default())?;
    load_skin_spec_with_paths(spec, &resolved.skin_search_paths, &resolved.codex_pet_paths)
}
