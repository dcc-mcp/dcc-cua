//! Offline Authenticode and installation boundaries. No certificate or path is published.
use std::{
    fs::File,
    os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::AsRawHandle},
    path::{Path, PathBuf},
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::*,
    Security::{Cryptography::*, WinTrust::*},
    Storage::FileSystem::*,
    System::{Diagnostics::ToolHelp::*, Threading::*},
    UI::Shell::*,
};

const PUBLISHER: &str = "Tencent Technology (Shenzhen) Company Limited";
const MAX_DEPTH: usize = 5;

struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}

pub(super) fn image(pid: u32) -> Option<(PathBuf, u64)> {
    if pid == 0 {
        return None;
    }
    // SAFETY: query-only handle, all buffers initialized, no process memory access.
    unsafe {
        let raw = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if raw.is_null() {
            return None;
        }
        let process = Handle(raw);
        let mut path = vec![0u16; 32768];
        let mut n = path.len() as u32;
        let [mut created, mut ended, mut kernel, mut user] = [FILETIME::default(); 4];
        if QueryFullProcessImageNameW(process.0, 0, path.as_mut_ptr(), &mut n) == 0
            || GetProcessTimes(process.0, &mut created, &mut ended, &mut kernel, &mut user) == 0
            || ended.dwLowDateTime != 0
            || ended.dwHighDateTime != 0
        {
            return None;
        }
        let time = ((created.dwHighDateTime as u64) << 32) | created.dwLowDateTime as u64;
        let path = PathBuf::from(String::from_utf16(&path[..n as usize]).ok()?);
        Some((path.canonicalize().ok()?, time))
    }
}

fn parents(pid: u32, root: u32) -> Option<Vec<u32>> {
    // Retain only the direct lineage of this one verified HWND, not an inventory.
    unsafe {
        let raw = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if raw == INVALID_HANDLE_VALUE {
            return None;
        }
        let table = Handle(raw);
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut ids = vec![pid];
        for _ in 0..MAX_DEPTH {
            let mut more = Process32FirstW(table.0, &mut entry);
            while more != 0 && entry.th32ProcessID != *ids.last()? {
                more = Process32NextW(table.0, &mut entry);
            }
            if more == 0
                || entry.th32ParentProcessID == 0
                || ids.contains(&entry.th32ParentProcessID)
            {
                return None;
            }
            if entry.th32ParentProcessID == root {
                return Some(ids);
            }
            ids.push(entry.th32ParentProcessID);
        }
    }
    None
}

fn installed_root(path: &Path) -> bool {
    [FOLDERID_ProgramFilesX86, FOLDERID_ProgramFiles]
        .into_iter()
        .any(|id| {
            // SAFETY: the known folder API owns a terminated path until CoTaskMemFree.
            unsafe {
                let mut p = null_mut();
                if SHGetKnownFolderPath(&id, 0, null_mut(), &mut p) < 0 || p.is_null() {
                    return false;
                }
                let folder = windows::core::PCWSTR(p).to_string();
                windows::Win32::System::Com::CoTaskMemFree(Some(p.cast()));
                let Some(base) = folder
                    .ok()
                    .and_then(|s| PathBuf::from(s).canonicalize().ok())
                else {
                    return false;
                };
                path == base.join("WXWork").join("WXWork.exe")
            }
        })
}

fn product_version(file: &[u16]) -> Option<String> {
    unsafe {
        let len = GetFileVersionInfoSizeW(file.as_ptr(), null_mut());
        if !(1..=2_097_152).contains(&len) {
            return None;
        }
        let mut bytes = vec![0u8; len as usize];
        if GetFileVersionInfoW(file.as_ptr(), 0, len, bytes.as_mut_ptr().cast()) == 0 {
            return None;
        }
        let mut value = null_mut();
        let mut size = 0;
        if VerQueryValueW(
            bytes.as_ptr().cast(),
            windows_sys::core::w!("\\"),
            &mut value,
            &mut size,
        ) == 0
            || size < size_of::<VS_FIXEDFILEINFO>() as u32
            || value.is_null()
        {
            return None;
        }
        let version = value.cast::<VS_FIXEDFILEINFO>().read_unaligned();
        if version.dwSignature != 0xFEEF04BD {
            return None;
        }
        let (hi, lo) = (version.dwFileVersionMS, version.dwFileVersionLS);
        Some(format!(
            "{}.{}.{}.{}",
            hi >> 16,
            hi & 65535,
            lo >> 16,
            lo & 65535
        ))
    }
}

fn signed(file: &File, path: &[u16]) -> bool {
    // Keep the file locked and use only WinTrust's verified signer chain.
    // Cache-only URL retrieval, no UI and no network repair.
    unsafe {
        let mut input = WINTRUST_FILE_INFO {
            cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32,
            pcwszFilePath: path.as_ptr(),
            hFile: file.as_raw_handle(),
            ..Default::default()
        };
        let mut data = WINTRUST_DATA {
            cbStruct: size_of::<WINTRUST_DATA>() as u32,
            dwUIChoice: WTD_UI_NONE,
            dwUnionChoice: WTD_CHOICE_FILE,
            Anonymous: WINTRUST_DATA_0 { pFile: &mut input },
            dwStateAction: WTD_STATEACTION_VERIFY,
            dwProvFlags: WTD_CACHE_ONLY_URL_RETRIEVAL,
            ..Default::default()
        };
        let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
        let result = WinVerifyTrust(
            INVALID_HANDLE_VALUE,
            &mut action,
            std::ptr::from_mut(&mut data).cast(),
        );
        let trusted = (|| -> Option<bool> {
            if result != 0 || data.hWVTStateData.is_null() {
                return None;
            }
            let provider = WTHelperProvDataFromStateData(data.hWVTStateData);
            if provider.is_null() {
                return None;
            }
            let signer = WTHelperGetProvSignerFromChain(provider, 0, 0, 0).as_ref()?;
            if signer.csCertChain == 0 || signer.dwError != 0 {
                return None;
            }
            let leaf = signer.pasCertChain.as_ref()?;
            if leaf.pCert.is_null() || leaf.fTestCert != 0 {
                return None;
            }
            let mut name = [0u16; 256];
            let n = CertGetNameStringW(
                leaf.pCert,
                CERT_NAME_SIMPLE_DISPLAY_TYPE,
                0,
                null(),
                name.as_mut_ptr(),
                name.len() as u32,
            );
            Some(
                n > 1
                    && n < name.len() as u32
                    && String::from_utf16(&name[..n as usize - 1]).ok()? == PUBLISHER,
            )
        })();
        data.dwStateAction = WTD_STATEACTION_CLOSE;
        WinVerifyTrust(
            INVALID_HANDLE_VALUE,
            &mut action,
            std::ptr::from_mut(&mut data).cast(),
        );
        trusted == Some(true)
    }
}

fn pin(path: &Path) -> Option<(File, Vec<u16>)> {
    let file = File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(path)
        .ok()?;
    let name = path
        .as_os_str()
        .encode_wide()
        .chain([0])
        .collect::<Vec<_>>();
    signed(&file, &name).then_some((file, name))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Kind {
    Native,
    DrawnPanel,
    Compatible,
    Updated,
    Flutter,
}

pub(super) struct Installation {
    _file: File,
    root: PathBuf,
    version: String,
    pid: u32,
    birth: u64,
}

impl Installation {
    pub(super) fn known_layout(&self) -> bool {
        self.version == "5.0.16.6019"
    }
    pub(super) fn open(pid: u32, birth: u64) -> Option<Self> {
        let (root, actual) = image(pid)?;
        if actual != birth || !installed_root(&root) {
            return None;
        }
        let (file, name) = pin(&root)?;
        Some(Self {
            _file: file,
            version: product_version(&name)?,
            root,
            pid,
            birth,
        })
    }

    pub(super) fn child(&self, pid: u32, created: u64, probe: &mut super::Probe) -> Option<Kind> {
        let (child, time) = image(pid)?;
        if time != created || time < self.birth {
            return None;
        }
        probe.foreign_creation_verified = true;
        let exe = child.file_name()?.to_str()?;
        probe.foreign_wxworkweb |= exe.eq_ignore_ascii_case("WXWorkWeb.exe");
        probe.foreign_flutter |= exe.eq_ignore_ascii_case("FlutterPlugins.exe");
        let kind = relative_kind(self.root.parent()?, &self.version, &child)?;
        probe.foreign_install_verified = true;
        let _pin = pin(&child)?;
        probe.foreign_signature_verified = true;
        let chain = parents(pid, self.pid)?;
        probe.foreign_parent_chain_verified = true;
        let mut latest = created;
        for id in chain.into_iter().skip(1) {
            let (path, time) = image(id)?;
            if time < self.birth || time > latest {
                return None;
            }
            latest = time;
            relative_kind(self.root.parent()?, &self.version, &path)?;
            pin(&path)?;
        }
        probe.foreign_lineage_verified = true;
        Some(kind)
    }
}

pub(super) fn relative_kind(root: &Path, version: &str, path: &Path) -> Option<Kind> {
    let sub = root.join(version);
    if path == sub.join("compatible_web/WXWorkWeb.exe") {
        Some(Kind::Compatible)
    } else if path == sub.join("updated_web/WXWorkWeb.exe") {
        Some(Kind::Updated)
    } else if path == sub.join("FlutterPlugins/FlutterPlugins.exe")
        || path == root.join("FlutterPlugins/FlutterPlugins.exe")
    {
        Some(Kind::Flutter)
    } else {
        None
    }
}

#[cfg(test)]
mod tests;
