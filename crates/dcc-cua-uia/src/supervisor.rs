use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use thiserror::Error;

use crate::auth::AuthError;
use crate::client::UiaWorkerLaunchSpec;
use crate::launcher::LaunchError;
use crate::protocol::ProtocolError;

pub const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
pub const DEFAULT_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Error)]
pub enum SupervisorError {
    #[error("invalid worker launch specification: {0}")]
    Auth(#[from] AuthError),
    #[error("failed to launch UIAccess worker: {0}")]
    Launch(#[from] LaunchError),
    #[error("failed to connect to UIAccess worker pipe: {0}")]
    Connect(#[from] std::io::Error),
    #[error("UIAccess worker protocol error: {0}")]
    Protocol(#[from] ProtocolError),
    #[error("UIAccess worker supervision is only supported on Windows")]
    UnsupportedPlatform,
}

/// Manages per-parent launch specifications and (on Windows) lazy startup,
/// connection caching, and clean teardown of `dcc-cua-uia.exe`.
pub struct UiaWorkerSupervisor {
    executable: PathBuf,
    parent_pid: u32,
    connect_timeout: Duration,
    shutdown_timeout: Duration,
    nonce_counter: AtomicU64,
    #[cfg(windows)]
    active: tokio::sync::Mutex<Option<ActiveWorker>>,
}

#[cfg(windows)]
struct ActiveWorker {
    process: crate::launcher::windows_launcher::UiaWorkerProcess,
    channel: crate::client::UiaWorkerChannel<tokio::net::windows::named_pipe::NamedPipeClient>,
}

impl UiaWorkerSupervisor {
    pub fn new(executable: PathBuf, parent_pid: u32) -> Self {
        Self {
            executable,
            parent_pid,
            connect_timeout: DEFAULT_CONNECT_TIMEOUT,
            shutdown_timeout: DEFAULT_SHUTDOWN_TIMEOUT,
            nonce_counter: AtomicU64::new(1),
            #[cfg(windows)]
            active: tokio::sync::Mutex::new(None),
        }
    }

    pub fn with_timeouts(mut self, connect_timeout: Duration, shutdown_timeout: Duration) -> Self {
        self.connect_timeout = connect_timeout;
        self.shutdown_timeout = shutdown_timeout;
        self
    }

    /// Generates a fresh per-instance `UiaWorkerLaunchSpec` with a unique
    /// pipe name so relaunches never collide with a previous worker pipe.
    pub fn next_launch_spec(&self) -> Result<UiaWorkerLaunchSpec, AuthError> {
        let sequence = self.nonce_counter.fetch_add(1, Ordering::Relaxed);
        let nonce = format!("s{sequence}");
        UiaWorkerLaunchSpec::for_parent(self.executable.clone(), self.parent_pid, &nonce)
    }

    #[cfg(windows)]
    pub async fn ping(&self) -> Result<crate::protocol::WorkerResponse, SupervisorError> {
        let mut guard = self.active.lock().await;
        let worker = self.ensure_connected(&mut guard).await?;
        let result = worker.channel.ping().await;
        if result.is_err()
            && let Some(stale) = guard.take()
        {
            drop(stale.channel);
            let _ = stale.process.shutdown_and_wait(self.shutdown_timeout).await;
        }
        Ok(result?)
    }

    #[cfg(windows)]
    pub async fn invoke_tool(
        &self,
        name: impl Into<String>,
        arguments: serde_json::Value,
    ) -> Result<crate::protocol::WorkerResponse, SupervisorError> {
        let mut guard = self.active.lock().await;
        let worker = self.ensure_connected(&mut guard).await?;
        let result = worker.channel.invoke_tool(name, arguments).await;
        if result.is_err()
            && let Some(stale) = guard.take()
        {
            // Never blindly retry a mutating tool call; tear down the poisoned
            // worker so the next caller starts from a clean state.
            drop(stale.channel);
            let _ = stale.process.shutdown_and_wait(self.shutdown_timeout).await;
        }
        Ok(result?)
    }

    #[cfg(windows)]
    pub async fn shutdown(&self) -> Result<(), LaunchError> {
        let mut guard = self.active.lock().await;
        if let Some(worker) = guard.take() {
            drop(worker.channel);
            worker
                .process
                .shutdown_and_wait(self.shutdown_timeout)
                .await?;
        }
        Ok(())
    }

    #[cfg(not(windows))]
    pub async fn shutdown(&self) -> Result<(), LaunchError> {
        Ok(())
    }

    #[cfg(windows)]
    async fn ensure_connected<'a>(
        &self,
        slot: &'a mut Option<ActiveWorker>,
    ) -> Result<&'a mut ActiveWorker, SupervisorError> {
        if slot.as_ref().is_some_and(|w| w.channel.is_poisoned())
            && let Some(stale) = slot.take()
        {
            drop(stale.channel);
            let _ = stale.process.shutdown_and_wait(self.shutdown_timeout).await;
        }
        if slot.is_none() {
            let spec = self.next_launch_spec()?;
            let process =
                crate::launcher::windows_launcher::UiaWorkerProcess::launch_via_shell_execute(
                    &spec,
                )?;
            let channel = match process.connect(self.connect_timeout).await {
                Ok(channel) => channel,
                Err(error) => {
                    let _ = process.shutdown_and_wait(self.shutdown_timeout).await;
                    return Err(SupervisorError::Connect(error));
                }
            };
            *slot = Some(ActiveWorker { process, channel });
        }
        Ok(slot.as_mut().expect("active worker initialized"))
    }
}
