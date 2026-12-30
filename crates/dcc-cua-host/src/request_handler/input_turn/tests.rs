#![cfg(windows)]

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
    assert!(String::from_utf8_lossy(&output.stdout).contains("confirmed cross-process contention"));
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
    let _fixture = crate::tests::INPUT_QUEUE_FIXTURE.lock().await;
    // Hold only the local queue: this checks disabled acquisition stays
    // non-blocking and must not depend on the shared desktop event.
    let _turn = RAW_INPUT_QUEUE.lock().await;
    let passive =
        super::super::acquire_raw_input_turn_with_policy(false, ConflictPolicy::RejectInFlight)
            .await
            .unwrap();
    assert!(passive.is_none());
}

#[rstest]
#[tokio::test]
async fn reject_in_flight_fails_immediately_even_when_soft_paused() {
    let _fixture = crate::tests::INPUT_QUEUE_FIXTURE.lock().await;
    let _turn = RAW_INPUT_QUEUE.lock().await;
    dcc_cua_interrupt::set_soft_pause(true);
    let result = tokio::time::timeout(
        std::time::Duration::from_millis(50),
        acquire(ConflictPolicy::RejectInFlight),
    )
    .await;
    dcc_cua_interrupt::set_soft_pause(false);
    let error = result
        .expect("RejectInFlight must not wait for human quiet before checking contention")
        .expect_err("held local input turn must fail immediately");
    assert!(
        error.to_string().contains("another input turn is active"),
        "unexpected error: {error}"
    );
}

#[rstest]
#[tokio::test]
async fn interrupt_during_human_quiet_wait_aborts_before_acquiring_turn() {
    struct TakeoverGuard(Option<dcc_cua_core::HumanPointerTakeoverGuard>);
    impl Drop for TakeoverGuard {
        fn drop(&mut self) {
            if let Some(previous) = self.0.take() {
                super::super::super::human_takeover::restore_test_takeover_guard(previous);
            }
        }
    }

    let _fixture = crate::tests::INPUT_QUEUE_FIXTURE.lock().await;
    let previous = super::super::super::human_takeover::enter_test_takeover_pause()
        .expect("enter human takeover pause for test");
    let _takeover_guard = TakeoverGuard(Some(previous));

    let pending = acquire(ConflictPolicy::Queue);
    tokio::pin!(pending);
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(30), &mut pending)
            .await
            .is_err(),
        "acquire must wait while human soft pause is active"
    );

    dcc_cua_interrupt::broadcast_interrupt();

    let result = tokio::time::timeout(std::time::Duration::from_millis(100), &mut pending)
        .await
        .expect("interrupt must abort wait_for_human_quiet promptly without waiting for quiet");
    assert!(
        matches!(
            result,
            Err(HostError::ComputerUse(ref cause))
                if cause.code == ComputerUseErrorCode::UserInterrupted
        ),
        "expected UserInterrupted after interrupt during quiet wait, got: {result:?}"
    );
}
