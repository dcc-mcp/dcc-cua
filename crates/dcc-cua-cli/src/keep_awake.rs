//! Opt-in idle-sleep / display-lock prevention for active Resident Host sessions.
//!
//! Security boundary: `--keep-awake` only requests `SetThreadExecutionState` on an
//! explicitly launched, unlocked Resident Host session so idle timeouts do not blank
//! or sleep the machine mid-task. It never unlocks `Winlogon` or bypasses OS locks.

#[derive(Debug)]
pub(crate) struct KeepAwakeGuard {
    #[cfg_attr(not(windows), allow(dead_code))]
    active: bool,
}

impl KeepAwakeGuard {
    pub(crate) fn acquire(enabled: bool) -> Result<Self, String> {
        if !enabled {
            return Ok(Self { active: false });
        }
        #[cfg(windows)]
        {
            const ES_CONTINUOUS: u32 = 0x8000_0000;
            const ES_SYSTEM_REQUIRED: u32 = 0x0000_0001;
            const ES_DISPLAY_REQUIRED: u32 = 0x0000_0002;
            #[link(name = "kernel32")]
            unsafe extern "system" {
                fn SetThreadExecutionState(es_flags: u32) -> u32;
            }
            // SAFETY: Win32 thread-local execution state flag bitmask; no pointers or aliases.
            let previous = unsafe {
                SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED)
            };
            if previous == 0 {
                return Err("SetThreadExecutionState failed to enable --keep-awake".into());
            }
            Ok(Self { active: true })
        }
        #[cfg(not(windows))]
        {
            // Documented no-op on non-Windows platforms.
            Ok(Self { active: false })
        }
    }
}

impl Drop for KeepAwakeGuard {
    fn drop(&mut self) {
        #[cfg(windows)]
        if self.active {
            const ES_CONTINUOUS: u32 = 0x8000_0000;
            #[link(name = "kernel32")]
            unsafe extern "system" {
                fn SetThreadExecutionState(es_flags: u32) -> u32;
            }
            // SAFETY: Clears ES_SYSTEM_REQUIRED / ES_DISPLAY_REQUIRED for this thread on exit.
            unsafe {
                let _ = SetThreadExecutionState(ES_CONTINUOUS);
            }
        }
    }
}

#[cfg(test)]
mod tests;
