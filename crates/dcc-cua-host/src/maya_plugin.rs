//! Host-verified identity for the DCC-MCP Maya entry point.
use crate::HostError;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::path::{Path, PathBuf};

pub(crate) const PLUGIN: &str = "dcc_mcp_maya_plugin.py";
pub(crate) const TITLE: &str = "不受信任的插件加载 - 安全警告";

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct MayaPluginPin {
    pub(crate) maya_executable: PathBuf,
    pub(crate) plugin_file: PathBuf,
    pub(crate) sha256: String,
}

impl MayaPluginPin {
    pub(crate) fn valid(&self) -> bool {
        self.maya_executable.is_absolute()
            && self
                .maya_executable
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.eq_ignore_ascii_case("maya.exe"))
            && self.plugin_file.is_absolute()
            && self
                .plugin_file
                .file_name()
                .is_some_and(|name| name == PLUGIN)
            && self.sha256.len() == 64
            && self.sha256.bytes().all(|ch| ch.is_ascii_hexdigit())
    }

    pub(crate) fn same_location(&self, other: &Self) -> bool {
        same_path(&self.maya_executable, &other.maya_executable)
            && same_path(&self.plugin_file, &other.plugin_file)
    }

    pub(crate) fn matches(&self, other: &Self) -> bool {
        self.valid()
            && other.valid()
            && self.same_location(other)
            && self.sha256.eq_ignore_ascii_case(&other.sha256)
    }
}

pub(crate) fn declined() -> HostError {
    HostError::Protocol("maya_plugin_approval_required: the exact plug-in, window or unchecked directory option could not be verified".into())
}

pub(crate) fn same_path(left: &Path, right: &Path) -> bool {
    left == right
        || std::fs::canonicalize(left)
            .ok()
            .zip(std::fs::canonicalize(right).ok())
            .is_some_and(|(left, right)| left == right)
}

#[cfg(windows)]
pub(crate) fn executable(pid: u32) -> Result<PathBuf, HostError> {
    use std::{
        ffi::OsString,
        os::windows::{
            ffi::OsStringExt,
            io::{AsRawHandle, FromRawHandle, OwnedHandle},
        },
    };
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    };
    // SAFETY: query-only process access. OwnedHandle closes the checked handle.
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        return Err(declined());
    }
    // SAFETY: OpenProcess returned an owned non-null handle above.
    let process = unsafe { OwnedHandle::from_raw_handle(handle) };
    let mut wide = vec![0u16; 32768];
    let mut count = wide.len() as u32;
    // SAFETY: the output length is in UTF-16 units and bounded by the allocation.
    if unsafe {
        QueryFullProcessImageNameW(process.as_raw_handle(), 0, wide.as_mut_ptr(), &mut count)
    } == 0
    {
        return Err(declined());
    }
    Ok(PathBuf::from(OsString::from_wide(&wide[..count as usize])))
}

#[cfg(not(windows))]
pub(crate) fn executable(_: u32) -> Result<PathBuf, HostError> {
    Err(declined())
}

pub(crate) fn open_verified(
    image: &Path,
    plugin_file: &Path,
) -> Result<(MayaPluginPin, File), HostError> {
    if !image.is_absolute()
        || !image
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.eq_ignore_ascii_case("maya.exe"))
        || !plugin_file.is_absolute()
        || plugin_file.file_name().is_none_or(|name| name != PLUGIN)
        || !image.is_file()
        || plugin_file
            .components()
            .any(|part| matches!(part, std::path::Component::ParentDir))
    {
        return Err(declined());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // Refuse network paths, device paths and reparse points before opening anything.
        if !matches!(plugin_file.components().next(), Some(std::path::Component::Prefix(p)) if matches!(p.kind(), std::path::Prefix::Disk(_)))
        {
            return Err(declined());
        }
        for parent in plugin_file
            .ancestors()
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
        {
            if std::fs::symlink_metadata(parent)?.file_attributes() & 0x400 != 0 {
                return Err(declined());
            }
        }
    }
    let mut opts = File::options();
    opts.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        opts.share_mode(1);
    }
    let mut file = opts.open(plugin_file)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.len() == 0 || metadata.len() > 16 * 1024 * 1024 {
        return Err(declined());
    }
    let mut digest = Sha256::new();
    std::io::copy(&mut file, &mut digest)?;
    Ok((
        MayaPluginPin {
            maya_executable: image.to_owned(),
            plugin_file: plugin_file.to_owned(),
            sha256: format!("{:x}", digest.finalize()),
        },
        file,
    ))
}
