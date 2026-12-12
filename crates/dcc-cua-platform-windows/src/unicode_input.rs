//! Clipboard-free Unicode `SendInput` typing with mid-stream foreground focus checks.

#[cfg(windows)]
use windows_sys::Win32::Foundation::HWND;
#[cfg(windows)]
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, SendInput,
};
#[cfg(windows)]
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GA_ROOT, GW_OWNER, GetAncestor, GetForegroundWindow, GetWindow, GetWindowThreadProcessId,
};

#[cfg(windows)]
use crate::UiaTarget;

/// Default number of logical characters sent between foreground re-checks.
pub const DEFAULT_UNICODE_TYPING_CHUNK_CHARS: usize = 32;

const MAX_UNICODE_UTF16_UNITS: usize = 4096;
pub(crate) const VK_TAB_CODE: u16 = 0x09;
pub(crate) const VK_RETURN_CODE: u16 = 0x0D;

/// Single keyboard event emitted by the clipboard-free Unicode encoder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnicodeTypingEvent {
    Unicode(u16, bool),
    VirtualKey(u16, bool),
}

/// Summary of a completed guarded Unicode typing operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UnicodeTypingOutcome {
    pub chars_requested: usize,
    pub chars_sent: usize,
    pub chunks_sent: usize,
    pub events_inserted: u32,
}

/// Errors returned while validating or delivering clipboard-free Unicode text.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum UnicodeTypingError {
    #[error("invalid Unicode typing request: {0}")]
    InvalidRequest(String),
    #[error(
        "target lost foreground focus mid-typing after {sent_chars} character(s) \
         ({remaining_chars} remaining): expected HWND 0x{expected_window_handle:x}, \
         current foreground HWND 0x{current_foreground_window_handle:x}"
    )]
    FocusLost {
        sent_chars: usize,
        remaining_chars: usize,
        expected_window_handle: u64,
        current_foreground_window_handle: u64,
    },
    #[error("Win32 SendInput failed while sending Unicode typing events: {0}")]
    SendInputFailed(String),
}

fn validate_unicode_text(text: &str) -> Result<(), UnicodeTypingError> {
    if text.is_empty() {
        return Err(UnicodeTypingError::InvalidRequest(
            "text must not be empty".to_owned(),
        ));
    }
    let utf16_units = text.encode_utf16().count();
    if utf16_units > MAX_UNICODE_UTF16_UNITS {
        return Err(UnicodeTypingError::InvalidRequest(format!(
            "text UTF-16 length {utf16_units} exceeds maximum {MAX_UNICODE_UTF16_UNITS}"
        )));
    }
    Ok(())
}

fn push_logical_char_events(character: char, out: &mut Vec<UnicodeTypingEvent>) {
    if matches!(character, '\r' | '\n') {
        out.extend([
            UnicodeTypingEvent::VirtualKey(VK_RETURN_CODE, false),
            UnicodeTypingEvent::VirtualKey(VK_RETURN_CODE, true),
        ]);
    } else if character == '\t' {
        out.extend([
            UnicodeTypingEvent::VirtualKey(VK_TAB_CODE, false),
            UnicodeTypingEvent::VirtualKey(VK_TAB_CODE, true),
        ]);
    } else {
        for unit in character.encode_utf16(&mut [0; 2]).iter().copied() {
            out.extend([
                UnicodeTypingEvent::Unicode(unit, false),
                UnicodeTypingEvent::Unicode(unit, true),
            ]);
        }
    }
}

/// Encode text into `KEYEVENTF_UNICODE` scan events and `VK_RETURN` / `VK_TAB` virtual key events.
pub fn encode_unicode_typing_events(
    text: &str,
) -> Result<Vec<UnicodeTypingEvent>, UnicodeTypingError> {
    validate_unicode_text(text)?;
    let mut events = Vec::with_capacity(text.len().saturating_mul(2));
    let mut previous_cr = false;
    for character in text.chars() {
        if character == '\n' && previous_cr {
            previous_cr = false;
            continue;
        }
        previous_cr = character == '\r';
        push_logical_char_events(character, &mut events);
    }
    Ok(events)
}

struct GuardedTypingChunks {
    total_chars: usize,
    chunks: Vec<(usize, Vec<UnicodeTypingEvent>)>,
}

fn build_guarded_chunks(
    text: &str,
    chunk_size: usize,
) -> Result<GuardedTypingChunks, UnicodeTypingError> {
    validate_unicode_text(text)?;
    let effective_chunk_size = chunk_size.max(1);
    let mut chunks = Vec::new();
    let mut current_events = Vec::with_capacity(effective_chunk_size.saturating_mul(4));
    let mut current_chars = 0usize;
    let mut total_chars = 0usize;
    let mut previous_cr = false;

    for character in text.chars() {
        if character == '\n' && previous_cr {
            previous_cr = false;
            continue;
        }
        previous_cr = character == '\r';
        push_logical_char_events(character, &mut current_events);
        current_chars += 1;
        total_chars += 1;
        if current_chars >= effective_chunk_size {
            chunks.push((current_chars, std::mem::take(&mut current_events)));
            current_chars = 0;
        }
    }

    if !current_events.is_empty() {
        chunks.push((current_chars, current_events));
    }

    Ok(GuardedTypingChunks {
        total_chars,
        chunks,
    })
}

/// Deliver Unicode typing chunks while checking foreground ownership before every chunk.
pub fn send_guarded_unicode_chunks<FCheck, FSend>(
    text: &str,
    chunk_size: usize,
    expected_window_handle: u64,
    mut check_foreground: FCheck,
    mut send_events: FSend,
) -> Result<UnicodeTypingOutcome, UnicodeTypingError>
where
    FCheck: FnMut() -> Result<(), u64>,
    FSend: FnMut(&[UnicodeTypingEvent]) -> Result<u32, String>,
{
    let GuardedTypingChunks {
        total_chars,
        chunks,
    } = build_guarded_chunks(text, chunk_size)?;
    let mut chars_sent = 0usize;
    let mut chunks_sent = 0usize;
    let mut events_inserted = 0u32;

    for (chunk_chars, chunk_events) in chunks {
        if let Err(current_foreground_window_handle) = check_foreground() {
            return Err(UnicodeTypingError::FocusLost {
                sent_chars: chars_sent,
                remaining_chars: total_chars.saturating_sub(chars_sent),
                expected_window_handle,
                current_foreground_window_handle,
            });
        }
        let expected_events = u32::try_from(chunk_events.len()).map_err(|_| {
            UnicodeTypingError::InvalidRequest("chunk event count overflows u32".to_owned())
        })?;
        let inserted = send_events(&chunk_events).map_err(UnicodeTypingError::SendInputFailed)?;
        if inserted != expected_events {
            return Err(UnicodeTypingError::SendInputFailed(format!(
                "SendInput inserted {inserted} of {expected_events} event(s)"
            )));
        }
        chars_sent += chunk_chars;
        chunks_sent += 1;
        events_inserted = events_inserted.saturating_add(inserted);
    }

    Ok(UnicodeTypingOutcome {
        chars_requested: total_chars,
        chars_sent,
        chunks_sent,
        events_inserted,
    })
}

/// Return true when `SetForegroundWindow` did not place `expected_hwnd` in foreground.
pub const fn should_retry_with_alt_tap(
    current_foreground: usize,
    expected_hwnd: usize,
    _api_return: i32,
) -> bool {
    expected_hwnd != 0 && current_foreground != expected_hwnd
}

#[cfg(windows)]
fn hwnd_process_id(hwnd: HWND) -> u32 {
    if hwnd.is_null() {
        return 0;
    }
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(hwnd, &mut pid);
    }
    pid
}

#[cfg(windows)]
fn hwnd_or_owner_chain_matches(start: HWND, expected: HWND, expected_root: HWND) -> bool {
    let mut cursor = start;
    for _ in 0..16 {
        if cursor.is_null() {
            return false;
        }
        if cursor == expected || (!expected_root.is_null() && cursor == expected_root) {
            return true;
        }
        cursor = unsafe { GetWindow(cursor, GW_OWNER) };
    }
    false
}

#[cfg(windows)]
fn foreground_matches_target_or_owned_popup(target: UiaTarget) -> Result<(), u64> {
    let expected = target.window_handle as usize as HWND;
    let foreground = unsafe { GetForegroundWindow() };
    if foreground.is_null() || expected.is_null() {
        return Err(foreground as usize as u64);
    }
    let fg_root = unsafe { GetAncestor(foreground, GA_ROOT) };
    let expected_root = unsafe { GetAncestor(expected, GA_ROOT) };
    if foreground == expected
        || fg_root == expected
        || (!expected_root.is_null() && fg_root == expected_root)
    {
        return Ok(());
    }

    let fg_pid = hwnd_process_id(foreground);
    if fg_pid == target.process_id
        && (hwnd_or_owner_chain_matches(foreground, expected, expected_root)
            || hwnd_or_owner_chain_matches(fg_root, expected, expected_root))
    {
        return Ok(());
    }

    Err(foreground as usize as u64)
}

#[cfg(windows)]
fn to_win32_keyboard_input(event: UnicodeTypingEvent) -> INPUT {
    let ki = match event {
        UnicodeTypingEvent::Unicode(scan_unit, key_up) => KEYBDINPUT {
            wVk: 0,
            wScan: scan_unit,
            dwFlags: if key_up {
                KEYEVENTF_UNICODE | KEYEVENTF_KEYUP
            } else {
                KEYEVENTF_UNICODE
            },
            time: 0,
            dwExtraInfo: 0,
        },
        UnicodeTypingEvent::VirtualKey(vk, key_up) => KEYBDINPUT {
            wVk: vk,
            wScan: 0,
            dwFlags: if key_up { KEYEVENTF_KEYUP } else { 0 },
            time: 0,
            dwExtraInfo: 0,
        },
    };
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki },
    }
}

#[cfg(windows)]
fn dispatch_unicode_events_win32(events: &[UnicodeTypingEvent]) -> Result<u32, String> {
    if events.is_empty() {
        return Ok(0);
    }
    let mut batch: Vec<INPUT> = events
        .iter()
        .copied()
        .map(to_win32_keyboard_input)
        .collect();
    let count =
        u32::try_from(batch.len()).map_err(|_| "keyboard batch size overflows u32".to_owned())?;
    let inserted = unsafe {
        SendInput(
            count,
            batch.as_mut_ptr(),
            std::mem::size_of::<INPUT>() as i32,
        )
    };
    if inserted == 0 {
        let error = std::io::Error::last_os_error();
        return Err(format!("SendInput returned 0 ({error})"));
    }
    Ok(inserted)
}

/// Send Unicode text to `target` without touching the clipboard, verifying
/// foreground focus against `target` (or same-PID owned popups) before every chunk.
#[cfg(windows)]
pub fn send_windows_unicode_text(
    target: UiaTarget,
    text: &str,
    chunk_size: usize,
) -> Result<UnicodeTypingOutcome, UnicodeTypingError> {
    send_guarded_unicode_chunks(
        text,
        chunk_size,
        target.window_handle,
        || foreground_matches_target_or_owned_popup(target),
        dispatch_unicode_events_win32,
    )
}

#[cfg(test)]
mod tests;
