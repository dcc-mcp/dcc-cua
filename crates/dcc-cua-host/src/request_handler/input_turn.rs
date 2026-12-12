//! Serialize physical input across independent agent-host processes on Windows.
//! The local FIFO is acquired first. The OS deletes the named event when the last
//! handle closes, including a cancelled future or a crashed owner.

use super::{ConflictPolicy, HostError, HostProtocolErrorCode, RAW_INPUT_QUEUE};
use tokio::sync::MutexGuard;

#[derive(Debug)]
pub(crate) struct InputTurn {
    #[cfg(windows)]
    _desktop: std::os::windows::io::OwnedHandle,
    _local: MutexGuard<'static, ()>,
}

fn busy() -> HostError {
    HostError::coded_protocol(
        HostProtocolErrorCode::RequestInProgress,
        "another input turn is active; no input sent, refresh observation before retrying",
    )
}

pub(super) async fn acquire(policy: ConflictPolicy) -> Result<InputTurn, HostError> {
    let local = match policy {
        ConflictPolicy::Queue => RAW_INPUT_QUEUE.lock().await,
        ConflictPolicy::RejectInFlight => RAW_INPUT_QUEUE.try_lock().map_err(|_| busy())?,
    };
    #[cfg(windows)]
    let desktop = lock_desktop(
        r"Local\DccCuaForegroundInputV1",
        matches!(policy, ConflictPolicy::Queue),
    )
    .await?;
    Ok(InputTurn {
        #[cfg(windows)]
        _desktop: desktop,
        _local: local,
    })
}

#[cfg(windows)]
async fn lock_desktop(
    name: &str,
    queue: bool,
) -> Result<std::os::windows::io::OwnedHandle, HostError> {
    use std::os::windows::io::{FromRawHandle, OwnedHandle};
    use tokio::time::{Duration, Instant, sleep};
    use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
    use windows_sys::Win32::System::Threading::CreateEventW;

    // Unlike a Win32 mutex, ownership of this event is not thread-affine.
    // Creation is atomic in the interactive session, independent of %TEMP%.
    // An opener of an existing event must drop the extra handle before yielding.
    let name: Vec<_> = name.encode_utf16().chain([0]).collect();
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        // SAFETY: the UTF-16 name is terminated and alive through the call. No
        // handle is inherited, and every successful open transfers ownership once.
        let (raw, status) = unsafe {
            let raw = CreateEventW(std::ptr::null(), 1, 0, name.as_ptr());
            (raw, GetLastError())
        };
        if raw.is_null() {
            return Err(HostError::Protocol(format!(
                "could not reserve desktop input (Windows error {status})"
            )));
        }
        // SAFETY: non-null CreateEventW handles are closed by CloseHandle.
        let handle = unsafe { OwnedHandle::from_raw_handle(raw) };
        if status != ERROR_ALREADY_EXISTS {
            return Ok(handle);
        }
        drop(handle);
        if !queue || Instant::now() >= deadline {
            return Err(busy());
        }
        sleep(Duration::from_millis(16)).await;
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use rstest::rstest;
    use uuid::Uuid;

    #[rstest]
    #[tokio::test]
    async fn separate_process_rejects_a_busy_turn() {
        const CHILD: &str = "DCC_CUA_TEST_TURN_ID";
        if let Ok(id) = std::env::var(CHILD) {
            let name = format!(r"Local\DccCuaTest-{}", Uuid::parse_str(&id).unwrap());
            assert!(lock_desktop(&name, false).await.is_err());
            println!("confirmed cross-process contention");
            return;
        }
        let other_temp = tempfile::tempdir().unwrap();
        let id = Uuid::new_v4();
        let name = format!(r"Local\DccCuaTest-{id}");
        let turn = lock_desktop(&name, false).await.unwrap();
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["separate_process_rejects_a_busy_turn", "--nocapture"])
            .env(CHILD, id.to_string())
            .env("TMP", other_temp.path())
            .env("TEMP", other_temp.path())
            .output()
            .unwrap();
        assert!(output.status.success());
        assert!(
            String::from_utf8_lossy(&output.stdout).contains("confirmed cross-process contention")
        );
        drop(turn);
        assert!(lock_desktop(&name, false).await.is_ok());
    }

    #[rstest]
    #[tokio::test]
    async fn independent_host_handles_contend_then_recover() {
        let name = format!(r"Local\DccCuaTest-{}", Uuid::new_v4());
        let first = lock_desktop(&name, false).await.unwrap();
        assert!(lock_desktop(&name, false).await.is_err());
        let second = lock_desktop(&name, true);
        tokio::pin!(second);
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(45), &mut second)
                .await
                .is_err()
        );
        drop(first);
        assert!(second.await.is_ok());
    }

    #[rstest]
    #[tokio::test]
    async fn non_input_work_does_not_queue_behind_a_foreground_action() {
        let _turn = acquire(ConflictPolicy::Queue).await.unwrap();
        let passive =
            super::super::acquire_raw_input_turn_with_policy(false, ConflictPolicy::RejectInFlight)
                .await
                .unwrap();
        assert!(passive.is_none());
    }
}
