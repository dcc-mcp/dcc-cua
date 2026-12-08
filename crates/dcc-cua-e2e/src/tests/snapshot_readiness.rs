use dcc_cua_client::HostResponse;
use std::time::Duration;
use tokio::time::{Instant, sleep_until, timeout_at};

pub(super) async fn wait_for_marker(
    mut capture: impl AsyncFnMut() -> HostResponse,
    marker: &str,
    budget: Duration,
    interval: Duration,
) -> Result<HostResponse, String> {
    let deadline = Instant::now() + budget;
    let mut last_root = String::from("no snapshot returned");
    let mut attempts = 0;
    loop {
        attempts += 1;
        let snapshot = timeout_at(deadline, capture()).await.map_err(|_| {
            format!("fixture AX deadline after {attempts} observations; last root: {last_root}")
        })?;
        let root = snapshot.value["root"].to_string();
        if root.contains(marker) {
            return Ok(snapshot);
        }
        last_root = root.chars().take(2_048).collect();
        if Instant::now() >= deadline {
            return Err(format!(
                "fixture AX marker missing after {attempts} observations; last root: {last_root}"
            ));
        }
        sleep_until((Instant::now() + interval).min(deadline)).await;
    }
}

use rstest::rstest;
use serde_json::json;

fn snapshot(value: serde_json::Value) -> HostResponse {
    HostResponse {
        value,
        binary_attachment: None,
    }
}

#[rstest]
#[tokio::test]
async fn delayed_ax_tree_returns_the_fresh_ready_observation() {
    let mut calls = 0;
    let ready = wait_for_marker(
        async || {
            calls += 1;
            snapshot(match calls {
                1 => json!({"root": null, "observation_id": "loading-1"}),
                2 => json!({"root": {"name": "window"}, "observation_id": "loading-2"}),
                _ => json!({"root": {"name": "fixture-marker"}, "observation_id": "ready-3"}),
            })
        },
        "fixture-marker",
        Duration::from_secs(10),
        Duration::ZERO,
    )
    .await
    .expect("AX tree becomes ready");
    assert_eq!(calls, 3);
    assert_eq!(ready.value["observation_id"], "ready-3");
}

#[rstest]
#[case(json!({"root": null, "journal": "fixture-marker"}))]
#[case(json!({"root": {"name": "still-loading"}}))]
#[tokio::test]
async fn missing_ax_marker_fails_with_last_root_evidence(#[case] value: serde_json::Value) {
    let mut calls = 0;
    let error = wait_for_marker(
        async || {
            calls += 1;
            snapshot(value.clone())
        },
        "fixture-marker",
        Duration::ZERO,
        Duration::ZERO,
    )
    .await
    .expect_err("DOM readiness cannot replace the required AX marker");
    assert_eq!(calls, 1);
    assert!(error.contains("fixture AX marker missing"));
    assert!(error.contains(&value["root"].to_string()));
}

#[rstest]
#[tokio::test]
async fn a_stalled_observation_is_bounded_by_the_same_deadline() {
    let error = wait_for_marker(
        async || std::future::pending::<HostResponse>().await,
        "fixture-marker",
        Duration::ZERO,
        Duration::ZERO,
    )
    .await
    .expect_err("a stalled Host must not extend the readiness budget");
    assert!(error.contains("fixture AX deadline"));
}

#[rstest]
#[tokio::test]
#[should_panic(expected = "fatal Host failure")]
async fn host_failure_is_not_retried_as_loading() {
    let _ = wait_for_marker(
        async || panic!("fatal Host failure"),
        "fixture-marker",
        Duration::from_secs(10),
        Duration::ZERO,
    )
    .await;
}
