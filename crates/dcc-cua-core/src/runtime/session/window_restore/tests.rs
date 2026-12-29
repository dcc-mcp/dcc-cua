#![cfg(windows)]
use super::*;
use rstest::rstest;

#[rstest]
#[case(false, false, true)]
#[case(true, false, false)]
#[case(false, true, false)]
fn restoration_checks_original_generation_and_latched_session_stop(
    #[case] generation_changed: bool,
    #[case] interrupted: bool,
    #[case] allowed: bool,
) {
    let fence = RestoreCancellation {
        generation: dcc_cua_interrupt::interrupt_generation()
            .wrapping_add(u64::from(generation_changed)),
        interrupted,
        presentation: None,
    };
    let result = fence.check();
    assert_eq!(result.is_ok(), allowed);
    if let Err(error) = result {
        assert_eq!(error.code, ComputerUseErrorCode::UserInterrupted);
    }
}

#[rstest]
#[case(false)]
#[case(true)]
fn cancellation_after_window_mutation_never_claims_predispatch_no_effect(#[case] attempted: bool) {
    let source = super::super::super::windows_pixel_input::validate_pixel_interrupt(1, 2, false)
        .unwrap_err();
    assert_eq!(
        source.details.as_ref().unwrap().phase,
        Some(ComputerUseErrorPhase::PreDispatch)
    );
    let error = restoration_failure(source, attempted);
    assert_eq!(error.code, ComputerUseErrorCode::UserInterrupted);
    let details = error.details.unwrap();
    assert_eq!(
        details.phase,
        Some(if attempted {
            ComputerUseErrorPhase::LocalMutationDispatch
        } else {
            ComputerUseErrorPhase::PreDispatch
        })
    );
    assert_eq!(details.action_attempted, Some(attempted));
    assert_eq!(details.effect_unknown, Some(attempted));
    assert_eq!(details.input_sent, Some(ComputerUseInputState::NotSent));
    assert_eq!(
        details.completion,
        Some(if attempted {
            ComputerUseCompletionState::Unknown
        } else {
            ComputerUseCompletionState::Known
        })
    );
}

#[rstest]
#[case(false, "stop")]
#[case(true, "stop")]
#[case(false, "unavailable")]
#[case(true, "unavailable")]
#[case(false, "interrupted_error")]
#[case(true, "interrupted_error")]
#[tokio::test]
async fn postawait_failure_preserves_actual_native_dispatch_receipt(
    #[case] attempted: bool,
    #[case] failure: &str,
) {
    let interrupted = std::cell::Cell::new(false);
    let receipt = ExactWindowRestoreOutcome {
        state: restored_state(),
        window_mutation_attempted: attempted,
    };
    let error = finalize_restoration(
        &receipt,
        async {
            tokio::task::yield_now().await;
            if failure != "stop" {
                interrupted.set(failure == "interrupted_error");
                return Err(pre_dispatch_failure(ComputerUseError::new(
                    ComputerUseErrorCode::TargetUnavailable,
                    "hidden after refresh",
                )));
            }
            interrupted.set(true);
            Ok(())
        },
        || {
            super::super::super::windows_pixel_input::validate_pixel_interrupt(
                1,
                if interrupted.get() { 2 } else { 1 },
                false,
            )
        },
        || Ok(receipt.state),
    )
    .await
    .unwrap_err();
    assert_eq!(
        error.code,
        if failure != "unavailable" {
            ComputerUseErrorCode::UserInterrupted
        } else {
            ComputerUseErrorCode::TargetUnavailable
        }
    );
    let details = error.details.unwrap();
    assert_eq!(details.action_attempted, Some(attempted));
    assert_eq!(details.effect_unknown, Some(attempted));
    assert_eq!(details.input_sent, Some(ComputerUseInputState::NotSent));
    assert_eq!(
        details.phase,
        Some(if attempted {
            ComputerUseErrorPhase::LocalMutationDispatch
        } else {
            ComputerUseErrorPhase::PreDispatch
        })
    );
}

fn restored_state() -> ExactWindowNativeState {
    ExactWindowNativeState {
        process_id: 42,
        window_handle: 99,
        bounds: Some([0, 0, 800, 600]),
        visible_bounds: Some([0, 0, 800, 600]),
        dpi: 96,
        visible: true,
        minimized: false,
        maximized: false,
        foreground: true,
        instance: dcc_cua_platform_windows::ExactWindowPixelInstanceEvidence {
            process_creation_time_100ns: 7,
            window_thread_id: 8,
            window_class_hash: 9,
            owner_window_handle: 0,
        },
    }
}

#[rstest]
#[case("normal", true)]
#[case("instance", false)]
#[case("thread", false)]
#[case("class", false)]
#[case("owner", false)]
#[case("pid", false)]
#[case("hwnd", false)]
#[case("maximized", false)]
#[case("minimized", false)]
#[case("hidden", false)]
#[case("foreground", false)]
fn postawait_native_readback_retains_full_instance_and_normal_state(
    #[case] mutation: &str,
    #[case] allowed: bool,
) {
    let expected = restored_state();
    let mut actual = expected;
    match mutation {
        "normal" => {}
        "instance" => actual.instance.process_creation_time_100ns += 1,
        "thread" => actual.instance.window_thread_id += 1,
        "class" => actual.instance.window_class_hash += 1,
        "owner" => actual.instance.owner_window_handle += 1,
        "pid" => actual.process_id += 1,
        "hwnd" => actual.window_handle += 1,
        "maximized" => actual.maximized = true,
        "minimized" => actual.minimized = true,
        "hidden" => actual.visible = false,
        "foreground" => actual.foreground = false,
        _ => unreachable!(),
    }
    assert_eq!(
        validate_restored_native_state(&expected, &actual).is_ok(),
        allowed
    );
}

#[rstest]
#[tokio::test]
async fn stable_restoration_returns_the_refreshed_target_after_both_checks() {
    let receipt = ExactWindowRestoreOutcome {
        state: restored_state(),
        window_mutation_attempted: false,
    };
    let reads = std::cell::Cell::new(0);
    let mut checks = 0;
    let refreshed = finalize_restoration(
        &receipt,
        async { Ok(receipt.state.window_handle) },
        || {
            checks += 1;
            assert_eq!(reads.get(), checks);
            Ok(())
        },
        || {
            reads.set(reads.get() + 1);
            Ok(receipt.state)
        },
    )
    .await
    .unwrap();
    assert_eq!(refreshed, receipt.state.window_handle);
    assert_eq!((reads.get(), checks), (2, 2));
}

#[rstest]
#[case("foreground", ComputerUseErrorCode::InputFailed)]
#[case("replacement", ComputerUseErrorCode::TargetUnavailable)]
#[case("stop_during_read", ComputerUseErrorCode::UserInterrupted)]
#[case("unavailable", ComputerUseErrorCode::TargetUnavailable)]
#[tokio::test]
async fn final_native_check_preserves_the_dispatch_receipt(
    #[case] change: &str,
    #[case] code: ComputerUseErrorCode,
    #[values(false, true)] attempted: bool,
) {
    let receipt = ExactWindowRestoreOutcome {
        state: restored_state(),
        window_mutation_attempted: attempted,
    };
    let gate_passed = std::cell::Cell::new(false);
    let stopped = std::cell::Cell::new(false);
    let error = finalize_restoration(
        &receipt,
        async { Ok(()) },
        || {
            gate_passed.set(true);
            super::super::super::windows_pixel_input::validate_pixel_interrupt(1, 1, stopped.get())
        },
        || {
            let mut state = receipt.state;
            if gate_passed.get() {
                match change {
                    "foreground" => state.foreground = false,
                    "replacement" => state.instance.window_thread_id += 1,
                    "stop_during_read" => {
                        stopped.set(true);
                        state.foreground = false;
                    }
                    "unavailable" => {
                        return Err(ComputerUseError::new(
                            ComputerUseErrorCode::TargetUnavailable,
                            "native read failed",
                        ));
                    }
                    _ => unreachable!(),
                }
            }
            Ok(state)
        },
    )
    .await
    .unwrap_err();
    assert_eq!(error.code, code);
    let details = error.details.unwrap();
    assert_eq!(details.focus_mutation_attempted, Some(attempted));
    assert_eq!(details.effect_unknown, Some(attempted));
    assert_eq!(details.input_sent, Some(ComputerUseInputState::NotSent));
    assert_eq!(details.fresh_observation_required, Some(true));
    assert_eq!(details.blind_retry, Some(false));
}
