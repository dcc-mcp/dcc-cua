//! Serialize physical input across independent agent-host processes on Windows.
//! The local FIFO is acquired first. The OS deletes the named event when the last
//! handle closes, including a cancelled future or a crashed owner.

use super::{
    ComputerUseError, ComputerUseErrorCode, ConflictPolicy, HostError, HostProtocolErrorCode,
    RAW_INPUT_QUEUE, interrupt_generation, interrupt_generation_changed, wait_for_interrupt_change,
};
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

fn interrupted() -> HostError {
    HostError::ComputerUse(ComputerUseError::new(
        ComputerUseErrorCode::UserInterrupted,
        "input turn was interrupted while awaiting human quiet",
    ))
}

fn ensure_not_interrupted(started_generation: u64) -> Result<(), HostError> {
    if interrupt_generation_changed(started_generation, interrupt_generation()) {
        return Err(interrupted());
    }
    Ok(())
}

async fn wait_for_quiet_or_interrupt(started_generation: u64) -> Result<(), HostError> {
    tokio::select! {
        biased;
        _ = wait_for_interrupt_change(started_generation) => Err(interrupted()),
        result = super::super::human_takeover::wait_for_human_quiet(true) => {
            result?;
            ensure_not_interrupted(started_generation)
        }
    }
}

pub(super) async fn acquire(policy: ConflictPolicy) -> Result<InputTurn, HostError> {
    let started_generation = interrupt_generation();
    let local = match policy {
        ConflictPolicy::RejectInFlight => RAW_INPUT_QUEUE.try_lock().map_err(|_| busy())?,
        ConflictPolicy::Queue => {
            wait_for_quiet_or_interrupt(started_generation).await?;
            let guard = RAW_INPUT_QUEUE.lock().await;
            ensure_not_interrupted(started_generation)?;
            guard
        }
    };
    wait_for_quiet_or_interrupt(started_generation).await?;
    #[cfg(windows)]
    let desktop = loop {
        let desktop = lock_desktop(
            r"Local\DccCuaForegroundInputV1",
            matches!(policy, ConflictPolicy::Queue),
        )
        .await?;
        ensure_not_interrupted(started_generation)?;
        if super::super::human_takeover::is_human_quiet_ready()? {
            break desktop;
        }
        drop(desktop);
        wait_for_quiet_or_interrupt(started_generation).await?;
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
