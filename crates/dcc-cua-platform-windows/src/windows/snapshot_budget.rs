//! A bounded, opt-in wait for read-only Windows accessibility snapshots.
use std::time::Duration;

pub(crate) fn request_timeout(
    mode: Option<&str>,
    configured: Option<&str>,
    default: Duration,
) -> Duration {
    if mode != Some("snapshot") {
        return default;
    }
    configured
        .and_then(|value| value.trim().parse::<u64>().ok())
        .map(Duration::from_millis)
        .map(|wait| wait.min(Duration::from_secs(60)).max(default))
        .unwrap_or(default)
}
