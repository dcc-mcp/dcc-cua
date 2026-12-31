//! Explicitly registered Agent UI overlays that may be skipped in exact-window
//! occlusion proofs only when PID-scoped, image-verified, and excluded from
//! desktop capture (`WDA_EXCLUDEFROMCAPTURE`).
use super::process_slot;
use windows::Win32::{
    Foundation::HWND,
    UI::WindowsAndMessaging::{
        GetWindowDisplayAffinity, GetWindowThreadProcessId, WDA_EXCLUDEFROMCAPTURE,
    },
};

const DCC_CUA_AGENT_OVERLAY_PIDS: &str = "DCC_CUA_AGENT_OVERLAY_PIDS";

const AGENT_OVERLAY_IMAGES: &[&str] = &["ChatGPT.exe", "Codex.exe", "Antigravity.exe"];

fn parse_registered_pids(raw: &str) -> Vec<u32> {
    raw.split([',', ';', ' ', '\t', '\r', '\n'])
        .filter_map(|item| item.trim().parse::<u32>().ok())
        .filter(|&pid| pid != 0)
        .collect()
}

fn is_pid_registered(pid: u32, raw: &str) -> bool {
    pid != 0 && parse_registered_pids(raw).contains(&pid)
}

fn is_agent_overlay_image_name(image_path: &[u16]) -> bool {
    let file_name = image_path
        .rsplit(|&unit| unit == u16::from(b'\\') || unit == u16::from(b'/'))
        .next()
        .unwrap_or(image_path);
    AGENT_OVERLAY_IMAGES.iter().any(|expected| {
        file_name.len() == expected.len()
            && file_name.iter().zip(expected.bytes()).all(|(&unit, byte)| {
                u8::try_from(unit).is_ok_and(|actual| actual.eq_ignore_ascii_case(&byte))
            })
    })
}

fn has_capture_exclusion(query_ok: bool, affinity: u32) -> bool {
    query_ok && affinity == WDA_EXCLUDEFROMCAPTURE.0
}

/// Return `true` only when `window` belongs to an explicitly registered PID
/// from `DCC_CUA_AGENT_OVERLAY_PIDS`, is excluded from desktop capture, and
/// matches a known Agent UI executable image.
///
/// An unset, empty, or invalid registration list matches no processes.
/// Capturable windows stay in the occlusion/redaction map.
pub(super) fn is_registered_agent_overlay(window: HWND) -> bool {
    use windows_sys::Win32::System::Threading::{PROCESS_NAME_WIN32, QueryFullProcessImageNameW};

    let mut pid = 0_u32;
    if unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) } == 0 || pid == 0 {
        return false;
    }
    let Ok(raw_pids) = std::env::var(DCC_CUA_AGENT_OVERLAY_PIDS) else {
        return false;
    };
    if !is_pid_registered(pid, &raw_pids) {
        return false;
    }
    let mut affinity = 0_u32;
    let query_ok = unsafe { GetWindowDisplayAffinity(window, &mut affinity) }.is_ok();
    if !has_capture_exclusion(query_ok, affinity) {
        return false;
    }
    let mut buf = [0_u16; 1024];
    let mut len = buf.len() as u32;
    let ok = process_slot::query(process_slot::Owner::Companion, pid, |handle| {
        (unsafe {
            QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len)
        } != 0)
            .then_some(())
    });
    if ok.is_none() || len == 0 || (len as usize) > buf.len() {
        return false;
    }
    is_agent_overlay_image_name(&buf[..len as usize])
}

#[cfg(test)]
mod tests;
