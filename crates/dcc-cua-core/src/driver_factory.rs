use std::sync::Arc;

use cua_driver_sdk::{
    CuaDriver, DriverAuthorizationHost, DriverError, DriverHostOptions, PrivateWorkerOptions,
};
use cursor_overlay::CursorConfig;

use crate::contracts::{
    ComputerUseError, ComputerUseErrorCode, ComputerUseResult, ConfiguredDriverOptions,
    MOUSE_CURSOR_THEME, RuntimeAuthorizationOptions, SessionPermissionMode,
};
use crate::platform_process::prepare_platform_process;

pub(crate) const UPSTREAM_CURSOR_RENDERER_ENABLED: bool = cfg!(any(windows, target_os = "linux"));
pub(crate) const BUNDLED_CURSOR_THEME: &[u8] =
    include_bytes!("../../../assets/cursor-theme/dcc-cua.cua-theme");

#[cfg(target_os = "linux")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LinuxRuntimeMode {
    General,
    ReadOnlyPixels,
}

#[cfg(target_os = "linux")]
static LINUX_RUNTIME_MODE: std::sync::OnceLock<LinuxRuntimeMode> = std::sync::OnceLock::new();

#[cfg(target_os = "linux")]
pub(crate) fn claim_linux_runtime_mode(
    slot: &std::sync::OnceLock<LinuxRuntimeMode>,
    requested: LinuxRuntimeMode,
) -> Result<(), DriverError> {
    // The SDK's Wayland cursor template is a process-lifetime OnceLock even
    // after runtime shutdown. Mixing modes could disable an existing overlay
    // or seed a disabled template for a later interactive runtime.
    if *slot.get_or_init(|| requested) != requested {
        return Err(DriverError::Configuration {
            reason: "read-only X11 pixels and general CUA runtimes require separate processes"
                .into(),
        });
    }
    Ok(())
}

fn require_general_runtime_mode() -> Result<(), DriverError> {
    #[cfg(target_os = "linux")]
    claim_linux_runtime_mode(&LINUX_RUNTIME_MODE, LinuxRuntimeMode::General)?;
    Ok(())
}

pub(crate) fn ensure_bundled_cursor_theme() -> ComputerUseResult<()> {
    require_general_runtime_mode().map_err(|error| {
        ComputerUseError::new(ComputerUseErrorCode::BackendUnavailable, error.to_string())
    })?;
    let theme = cursor_overlay::decode_theme(BUNDLED_CURSOR_THEME).map_err(|error| {
        ComputerUseError::new(
            ComputerUseErrorCode::BackendUnavailable,
            format!("decode bundled cursor theme: {error}"),
        )
    })?;
    if theme.id != MOUSE_CURSOR_THEME {
        return Err(ComputerUseError::new(
            ComputerUseErrorCode::BackendUnavailable,
            "bundled cursor theme does not match the runtime contract",
        ));
    }

    let root = cursor_overlay::theme_store_root().map_err(|error| {
        ComputerUseError::new(
            ComputerUseErrorCode::BackendUnavailable,
            format!("resolve CUA cursor theme store: {error}"),
        )
    })?;
    std::fs::create_dir_all(&root).map_err(|error| {
        ComputerUseError::new(
            ComputerUseErrorCode::BackendUnavailable,
            format!("create CUA cursor theme store {}: {error}", root.display()),
        )
    })?;
    let path = root.join(format!("{MOUSE_CURSOR_THEME}.cua-theme"));
    if std::fs::read(&path).is_ok_and(|installed| installed == BUNDLED_CURSOR_THEME) {
        return Ok(());
    }
    std::fs::write(&path, BUNDLED_CURSOR_THEME).map_err(|error| {
        ComputerUseError::new(
            ComputerUseErrorCode::BackendUnavailable,
            format!("install bundled cursor theme {}: {error}", path.display()),
        )
    })
}

pub(crate) fn create_embedded() -> Result<(Arc<CuaDriver>, bool), DriverError> {
    require_general_runtime_mode()?;
    prepare_platform_process();
    CuaDriver::try_create_for_host(driver_host_options())
        .map(|driver| (driver, UPSTREAM_CURSOR_RENDERER_ENABLED))
}

#[cfg(target_os = "linux")]
pub(crate) fn read_only_pixels_host_options(
    nested_session_requested: bool,
) -> Result<DriverHostOptions, DriverError> {
    // The pinned Linux registry starts an environment-selected nested
    // compositor independently of prepare_desktop_environment. Never enter
    // that constructor for this read-only route when nesting is requested.
    if nested_session_requested {
        return Err(DriverError::Configuration {
            reason: "read-only X11 pixels cannot initialize a nested Wayland session".into(),
        });
    }
    let mut options = driver_host_options();
    options.cursor.enabled = false;
    options.prepare_desktop_environment = false;
    // Keep the official native SDK lifecycle, but expose no upstream action
    // or semantic tools. Exact pixels are provided by our retained X11
    // connection, so an accidental semantic dispatch must fail closed.
    options.register_host_tools = Some(|registry| *registry = Default::default());
    Ok(options)
}

#[cfg(target_os = "linux")]
pub(crate) fn create_read_only_pixels() -> Result<(Arc<CuaDriver>, bool), DriverError> {
    let options = read_only_pixels_host_options(std::env::var_os("CUA_WAYLAND_NEST").is_some())?;
    claim_linux_runtime_mode(&LINUX_RUNTIME_MODE, LinuxRuntimeMode::ReadOnlyPixels)?;
    CuaDriver::try_create_for_host(options).map(|driver| (driver, false))
}

pub(crate) fn create_external_process_termination() -> Result<(Arc<CuaDriver>, bool), DriverError> {
    require_general_runtime_mode()?;
    prepare_platform_process();
    CuaDriver::try_create_configured_for_host(
        external_process_termination_options(),
        driver_host_options(),
    )
    .map(|driver| (driver, UPSTREAM_CURSOR_RENDERER_ENABLED))
}

pub(crate) fn external_process_termination_options() -> ConfiguredDriverOptions {
    ConfiguredDriverOptions {
        claude_code_compatibility: false,
        authorization: RuntimeAuthorizationOptions {
            allowed_modes: vec![SessionPermissionMode::Unrestricted],
            compatibility_mode: SessionPermissionMode::Unrestricted,
            compatibility_bounded_manifest_path: None,
            compatibility_capability_manifest_path: None,
            unrestricted_acknowledged: true,
            max_session_ttl_seconds: 60,
            max_idle_ttl_seconds: 30,
        },
    }
}

pub(crate) fn create_private_worker(
    options: PrivateWorkerOptions,
) -> Result<(Arc<CuaDriver>, bool), DriverError> {
    require_general_runtime_mode()?;
    prepare_platform_process();
    CuaDriver::create_private_worker(options).map(|driver| (driver, true))
}

pub(crate) fn create_authorized(
    options: ConfiguredDriverOptions,
    host: Arc<dyn DriverAuthorizationHost>,
) -> Result<(Arc<CuaDriver>, bool), DriverError> {
    require_general_runtime_mode()?;
    prepare_platform_process();
    let mut host_options = driver_host_options();
    host_options.authorization_host = Some(host);
    CuaDriver::try_create_configured_for_host(options, host_options)
        .map(|driver| (driver, UPSTREAM_CURSOR_RENDERER_ENABLED))
}

#[cfg(windows)]
pub(crate) fn create_with_buddy_cursor() -> Result<(Arc<CuaDriver>, bool), DriverError> {
    require_general_runtime_mode()?;
    prepare_platform_process();
    CuaDriver::try_create_for_host(host_options_with_marker(false)).map(|driver| (driver, false))
}

pub(crate) fn driver_host_options() -> DriverHostOptions {
    host_options_with_marker(UPSTREAM_CURSOR_RENDERER_ENABLED)
}

fn host_options_with_marker(enabled: bool) -> DriverHostOptions {
    // Upstream's native renderer is a process-lifetime singleton. Its opaque
    // title token lets our presenter adopt only this configured local instance.
    #[cfg(windows)]
    static CURSOR_ID: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    #[cfg(windows)]
    let cursor_id = enabled.then(|| {
        CURSOR_ID
            .get_or_init(|| {
                crate::execution_fence::register_cursor_renderer_id(format!(
                    "dcc-cua-{}",
                    uuid::Uuid::new_v4()
                ))
            })
            .clone()
    });
    DriverHostOptions {
        cursor: CursorConfig {
            // Embedded Windows and Linux use CUA's native theme renderer;
            // packaged macOS uses the same renderer through a private worker.
            enabled,
            theme_id: MOUSE_CURSOR_THEME.into(),
            #[cfg(windows)]
            cursor_id: cursor_id.unwrap_or_default(),
            ..CursorConfig::default()
        },
        host_owns_permission_ux: true,
        host_bundle_id: None,
        claude_code_compatibility: false,
        prepare_desktop_environment: true,
        register_host_tools: None,
        authorization_host: None,
        activity_observer: None,
    }
}

#[cfg(all(windows, test))]
mod tests {
    use super::*;

    #[test]
    fn buddy_cursor_does_not_claim_or_replace_the_default_marker() {
        let default = driver_host_options();
        assert!(default.cursor.enabled);
        assert!(!default.cursor.cursor_id.is_empty());

        let buddy = host_options_with_marker(false);
        assert!(!buddy.cursor.enabled);
        assert!(buddy.cursor.cursor_id.is_empty());
        assert_eq!(
            default.cursor.cursor_id,
            driver_host_options().cursor.cursor_id
        );
    }
}
