use super::*;
use rstest::rstest;

#[rstest]
#[tokio::test]
async fn bind_lease_preserves_active_takeover_and_held_buttons() {
    let _fixture = crate::tests::INPUT_QUEUE_FIXTURE.lock().await;
    let (previous_guard, previous_lease) = {
        let mut state = runtime()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let previous_guard = state.guard.clone();
        let previous_lease = state.lease.clone();
        let lease = SharedPointerLeaseIdentity {
            lease_id: "test-window-1".into(),
            process_id: 111,
            window_handle: 222,
            generation: 1,
        };
        state.lease = lease.clone();
        state.guard = HumanPointerTakeoverGuard::default();
        state.guard.activate(lease, 10);
        state
            .guard
            .on_pointer_activity(false, false, true, 0b0001, 20);
        (previous_guard, previous_lease)
    };

    let result = bind_lease(333, 444);

    let status = {
        let mut state = runtime()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let status = state.guard.status();
        let lease = state.lease.clone();
        state.guard = previous_guard;
        state.lease = previous_lease;
        dcc_cua_interrupt::set_soft_pause(false);
        (status, lease)
    };

    let err = result.expect_err("window switch must not clear active human takeover");
    assert!(err.to_string().contains("human pointer takeover is active"));
    assert_eq!(
        status.0.state,
        dcc_cua_core::PointerTakeoverState::YieldedHumanActive
    );
    assert!(!status.0.admission_open);
    assert_eq!(status.0.held_button_bits, 0b0001);
    assert_eq!(status.1.process_id, 111);
    assert_eq!(status.1.window_handle, 222);
}
