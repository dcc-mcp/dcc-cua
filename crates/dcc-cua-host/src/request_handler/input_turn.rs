//! Serialize physical input across independent agent-host processes on Windows.
//! The local FIFO is acquired first. The OS deletes the named event when the last
//! handle closes, including a cancelled future or a crashed owner.

use super::{ConflictPolicy, HostError, HostProtocolErrorCode, RAW_INPUT_QUEUE};
use tokio::sync::MutexGuard;

#[derive(Debug)]
pub(crate) struct InputTurn {
    #[cfg(windows)]
    _desktop: desktop::DesktopTurn,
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
        ConflictPolicy::RejectInFlight => RAW_INPUT_QUEUE.try_lock().map_err(|_| busy())?,
        ConflictPolicy::Queue => {
            super::super::human_takeover::wait_for_human_quiet(true).await?;
            RAW_INPUT_QUEUE.lock().await
        }
    };
    super::super::human_takeover::wait_for_human_quiet(true).await?;
    #[cfg(windows)]
    let desktop = loop {
        let desktop = lock_desktop(
            r"Local\DccCuaForegroundInputV1",
            matches!(policy, ConflictPolicy::Queue),
        )
        .await?;
        if super::super::human_takeover::is_human_quiet_ready()? {
            break desktop;
        }
        drop(desktop);
        super::super::human_takeover::wait_for_human_quiet(true).await?;
    };
    Ok(InputTurn {
        #[cfg(windows)]
        _desktop: desktop,
        _local: local,
    })
}

#[cfg(windows)]
mod desktop;
#[cfg(windows)]
use desktop::lock_desktop;

#[cfg(test)]
mod tests;
