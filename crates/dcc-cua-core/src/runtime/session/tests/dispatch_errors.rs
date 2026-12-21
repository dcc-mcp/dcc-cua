use super::*;
use rstest::rstest;

#[rstest]
#[tokio::test]
async fn unknown_action_transport_completion_invalidates_the_exact_session() {
    let (mut session, calls) = counting_session();
    let evidence_epoch_before_dispatch = session.action_evidence_epoch();

    let error = session
        .finish_typed_dispatch_result::<()>(
            "execute CUA click",
            Ok(Err(DriverError::ActionInterrupted {
                completion: ActionCompletion::Unknown,
                reason: "simulated action response loss".into(),
            })),
        )
        .await
        .unwrap_err();

    assert_eq!(error.code, ComputerUseErrorCode::CompletionUnknown);
    let details = error
        .details
        .as_ref()
        .expect("unknown completion must expose structured action metadata");
    assert_eq!(details.phase, Some(ComputerUseErrorPhase::ActionDispatch));
    assert_eq!(details.action_attempted, Some(true));
    assert_eq!(details.input_sent, Some(ComputerUseInputState::Unknown));
    assert_eq!(
        details.completion,
        Some(ComputerUseCompletionState::Unknown)
    );
    assert_eq!(details.local_session_invalidated, Some(true));
    assert_eq!(details.blind_retry, Some(false));
    assert_eq!(details.fresh_observation_required, Some(true));
    assert!(!error.message.contains("completion_unknown="));
    assert!(!session.active);
    assert!(session.target.is_none());
    assert!(session.action_evidence_epoch() > evidence_epoch_before_dispatch);
    assert_eq!(calls.load(AtomicOrdering::SeqCst), 0);
}

#[rstest]
#[tokio::test]
async fn outer_action_transport_timeout_invalidates_the_exact_session() {
    let (mut session, calls) = counting_session();

    let error = session
        .finish_typed_dispatch_result::<()>(
            "execute CUA click",
            Err(ComputerUseError::new(
                ComputerUseErrorCode::InputFailed,
                "execute CUA click timed out",
            )),
        )
        .await
        .unwrap_err();

    assert_eq!(error.code, ComputerUseErrorCode::CompletionUnknown);
    let details = structured_error_details(&error);
    assert_eq!(details.action_attempted, Some(true));
    assert_eq!(details.blind_retry, Some(false));
    assert!(!session.active);
    assert!(session.target.is_none());
    assert_eq!(calls.load(AtomicOrdering::SeqCst), 0);
}

#[rstest]
#[tokio::test]
async fn not_started_action_transport_failure_preserves_the_exact_session() {
    let (mut session, calls) = counting_session();
    let evidence_epoch_before_dispatch = session.action_evidence_epoch();

    let error = session
        .finish_typed_dispatch_result::<()>(
            "execute CUA click",
            Ok(Err(DriverError::ActionInterrupted {
                completion: ActionCompletion::NotStarted,
                reason: "simulated pre-dispatch rejection".into(),
            })),
        )
        .await
        .unwrap_err();

    assert_eq!(error.code, ComputerUseErrorCode::InputFailed);
    let details = error
        .details
        .as_ref()
        .expect("pre-dispatch failure must expose structured action metadata");
    assert_eq!(details.phase, Some(ComputerUseErrorPhase::PreDispatch));
    assert_eq!(details.action_attempted, Some(false));
    assert_eq!(details.input_sent, Some(ComputerUseInputState::NotSent));
    assert_eq!(details.completion, Some(ComputerUseCompletionState::Known));
    assert_eq!(details.blind_retry, Some(false));
    assert_eq!(details.fresh_observation_required, Some(false));
    assert!(!error.message.contains("phase="));
    assert!(!error.message.contains("action_attempted="));
    assert!(session.active);
    assert_eq!(session.target.as_ref().map(|target| target.pid), Some(42));
    assert!(session.observation.is_some());
    assert_eq!(
        session.action_evidence_epoch(),
        evidence_epoch_before_dispatch
    );
    assert_eq!(calls.load(AtomicOrdering::SeqCst), 0);
}

#[rstest]
#[tokio::test]
async fn two_sdk_batch_steps_preserve_single_observation_until_finish() {
    let (mut session, calls) = counting_session();
    session.last_upstream_session_refresh = Some(Instant::now());
    if let Some(observation) = session.observation.as_mut() {
        observation.capture_provenance =
            json!({"accessibility_backend": "sdk", "pixels_captured": true});
    }

    let step = ComputerUseAction {
        action: "click".into(),
        observation_id: Some("observation-before-refresh".into()),
        x: Some(10.0),
        y: Some(20.0),
        ..Default::default()
    };
    session
        .validate_batch_step_preflight(&step, 2)
        .expect("step 0 passes preflight");
    session
        .finish_typed_dispatch_result_for_batch("execute CUA click", Ok(Ok(())))
        .await
        .expect("step 0 sdk batch dispatch");
    assert_eq!(
        session
            .observation
            .as_ref()
            .map(|o| o.observation_id.as_str()),
        Some("observation-before-refresh")
    );

    session
        .validate_batch_step_preflight(&step, 2)
        .expect("step 1 still validates against preserved observation");
    session
        .finish_typed_dispatch_result_for_batch("execute CUA click", Ok(Ok(())))
        .await
        .expect("step 1 sdk batch dispatch");
    assert_eq!(
        session
            .observation
            .as_ref()
            .map(|o| o.observation_id.as_str()),
        Some("observation-before-refresh")
    );

    session.finish_batch_observations();
    assert!(session.observation.is_none());
    assert_eq!(calls.load(AtomicOrdering::SeqCst), 0);
}

#[rstest]
fn batch_foreground_loss_rejects_implicit_activation_while_preserving_single_action() {
    let err = super::super::action_dispatch::ensure_batch_step_keeps_foreground(
        true,
        Some("foreground"),
        false,
    )
    .unwrap_err();
    assert_eq!(err.code, ComputerUseErrorCode::ForegroundActivationRefused);
    assert!(
        super::super::action_dispatch::ensure_batch_step_keeps_foreground(
            true,
            Some("foreground"),
            true,
        )
        .is_ok()
    );
    assert!(
        super::super::action_dispatch::ensure_batch_step_keeps_foreground(
            false,
            Some("foreground"),
            false,
        )
        .is_ok()
    );
}

#[cfg(any(not(windows), feature = "test-support"))]
#[rstest]
#[tokio::test]
async fn sdk_batch_dispatch_runs_two_steps_against_one_observation() {
    let (mut session, _, names) = counting_session_with_names();
    session.last_upstream_session_refresh = Some(Instant::now());
    #[cfg(feature = "test-support")]
    {
        session.synthetic_test_session = true;
    }
    if let Some(observation) = session.observation.as_mut() {
        observation.capture_provenance =
            json!({"accessibility_backend": "sdk", "pixels_captured": true});
    }

    let step0 = ComputerUseAction {
        action: "click".into(),
        observation_id: Some("observation-before-refresh".into()),
        x: Some(10.0),
        y: Some(20.0),
        ..Default::default()
    };
    let step1 = ComputerUseAction {
        action: "click".into(),
        observation_id: Some("observation-before-refresh".into()),
        x: Some(15.0),
        y: Some(25.0),
        ..Default::default()
    };

    let res0 = session
        .perform_batch_step_with_deadline(&step0, None)
        .await
        .expect("first sdk batch step succeeds");
    assert_eq!(res0.status, ComputerUseToolStatus::Succeeded);
    assert_eq!(
        session
            .observation
            .as_ref()
            .map(|o| o.observation_id.as_str()),
        Some("observation-before-refresh")
    );

    let res1 = session
        .perform_batch_step_with_deadline(&step1, None)
        .await
        .expect("second sdk batch step succeeds against same observation");
    assert_eq!(res1.status, ComputerUseToolStatus::Succeeded);

    let called = names.lock().expect("read recorded tool names").clone();
    assert!(
        called
            .iter()
            .filter(|name| name.as_str() == "click")
            .count()
            >= 2,
        "expected two SDK click calls, got {called:?}"
    );

    session.finish_batch_observations();
    assert!(session.observation.is_none());
}

#[rstest]
fn native_tool_result_conversion_failure_preserves_post_dispatch_details() {
    let raw_err = ComputerUseError::new(
        ComputerUseErrorCode::CaptureFailed,
        "CUA native tool returned an empty image",
    );
    let enriched =
        super::super::action_dispatch::attach_post_dispatch_result_conversion_details(raw_err);
    assert_eq!(enriched.code, ComputerUseErrorCode::CaptureFailed);
    let details = enriched
        .details
        .as_ref()
        .expect("post-dispatch result conversion failure must keep dispatch metadata");
    assert_eq!(details.phase, Some(ComputerUseErrorPhase::ActionDispatch));
    assert_eq!(details.action_attempted, Some(true));
    assert_eq!(details.input_sent, Some(ComputerUseInputState::Sent));
    assert_eq!(details.completion, Some(ComputerUseCompletionState::Known));
    assert_eq!(details.blind_retry, Some(false));
    assert_eq!(details.fresh_observation_required, Some(true));
}

#[rstest]
fn batch_move_foreground_loss_between_checks_also_refuses_activation() {
    // Simulates losing foreground focus between target lookup (line 294) and the move
    // preflight activation gate (line 363) when preserve_batch_observation is true.
    let err = super::super::action_dispatch::ensure_batch_step_keeps_foreground(
        true,
        Some("foreground"),
        false,
    )
    .unwrap_err();
    assert_eq!(err.code, ComputerUseErrorCode::ForegroundActivationRefused);
}

#[cfg(windows)]
#[rstest]
#[tokio::test]
async fn perform_batch_key_sequences_validates_action_contract_before_dispatch() {
    let (mut session, calls) = counting_session();
    session.pixel_observation_route = Some(PixelObservationRoute::ExplicitPixelsOnly);
    let observation_id = session.observation.as_ref().unwrap().observation_id.clone();
    let deadline = Some(Instant::now() + Duration::from_secs(5));
    let invalid_modifiers = vec![ComputerUseAction {
        action: "key_sequence".into(),
        keys: vec!["S".into()],
        modifiers: vec!["Ctrl".into()],
        observation_id: Some(observation_id.clone()),
        ..Default::default()
    }];
    let (done, err) = session
        .perform_batch_key_sequences_with_deadline(&invalid_modifiers, deadline)
        .await
        .unwrap_err();
    assert!(done.is_empty());
    assert_eq!(err.code, ComputerUseErrorCode::InvalidAction);
    assert_eq!(calls.load(AtomicOrdering::SeqCst), 0);

    let empty_keys = vec![ComputerUseAction {
        action: "key_sequence".into(),
        keys: Vec::new(),
        observation_id: Some(observation_id),
        ..Default::default()
    }];
    let (done, err) = session
        .perform_batch_key_sequences_with_deadline(&empty_keys, deadline)
        .await
        .unwrap_err();
    assert!(done.is_empty());
    assert_eq!(err.code, ComputerUseErrorCode::InvalidAction);
    assert_eq!(calls.load(AtomicOrdering::SeqCst), 0);
}

#[rstest]
#[case(false)]
#[case(true)]
#[tokio::test]
async fn observed_input_gate_derives_session_status_from_session_state(#[case] active: bool) {
    let (mut session, _calls) = counting_session();
    session.active = active;
    let error = session
        .finish_observed_input_gate(Err(ComputerUseError::new(
            ComputerUseErrorCode::InteractiveDesktopUnavailable,
            "interactive desktop unavailable",
        )
        .with_details(ComputerUseErrorDetails {
            phase: Some(ComputerUseErrorPhase::PreDispatch),
            action_attempted: Some(false),
            input_sent: Some(ComputerUseInputState::NotSent),
            completion: Some(ComputerUseCompletionState::Known),
            automatic_input: Some(false),
            blind_retry: Some(false),
            fresh_observation_required: Some(true),
            ..Default::default()
        })))
        .unwrap_err();
    let details = error.details.expect("desktop preflight details");
    assert_eq!(details.session_remains_active, Some(active));
    assert_eq!(details.local_session_invalidated, Some(false));
    assert_eq!(details.input_sent, Some(ComputerUseInputState::NotSent));
}

#[rstest]
fn local_mutation_attempt_preserves_pre_dispatch_and_post_alt_tap_desktop_details() {
    let pre_dispatch = local_mutation_attempt_failure(
        ComputerUseError::new(
            ComputerUseErrorCode::InteractiveDesktopUnavailable,
            "drag desktop gate refused",
        )
        .with_details(ComputerUseErrorDetails {
            phase: Some(ComputerUseErrorPhase::PreDispatch),
            action_attempted: Some(false),
            input_sent: Some(ComputerUseInputState::NotSent),
            completion: Some(ComputerUseCompletionState::Known),
            automatic_input: Some(false),
            blind_retry: Some(false),
            fresh_observation_required: Some(true),
            ..Default::default()
        }),
    );
    let pre_details = pre_dispatch.details.expect("pre-dispatch details");
    assert_eq!(pre_details.phase, Some(ComputerUseErrorPhase::PreDispatch));
    assert_eq!(pre_details.action_attempted, Some(false));
    assert_eq!(pre_details.input_sent, Some(ComputerUseInputState::NotSent));
    assert_eq!(pre_details.blind_retry, Some(false));
    assert_eq!(pre_details.fresh_observation_required, Some(true));

    let post_alt_tap = local_mutation_attempt_failure(
        ComputerUseError::new(
            ComputerUseErrorCode::InteractiveDesktopUnavailable,
            "desktop lost after alt tap",
        )
        .with_details(ComputerUseErrorDetails {
            phase: Some(ComputerUseErrorPhase::ActivationDispatch),
            action_attempted: Some(false),
            focus_mutation_attempted: Some(true),
            input_sent: Some(ComputerUseInputState::Sent),
            completion: Some(ComputerUseCompletionState::Unknown),
            effect_unknown: Some(true),
            automatic_input: Some(false),
            blind_retry: Some(false),
            fresh_observation_required: Some(true),
            ..Default::default()
        }),
    );
    let post_details = post_alt_tap.details.expect("post-alt-tap details");
    assert_eq!(
        post_details.phase,
        Some(ComputerUseErrorPhase::ActivationDispatch)
    );
    assert_eq!(post_details.input_sent, Some(ComputerUseInputState::Sent));
    assert_eq!(
        post_details.completion,
        Some(ComputerUseCompletionState::Unknown)
    );
    assert_eq!(post_details.effect_unknown, Some(true));

    let activation_post_alt_tap = local_activation_attempt_failure(
        ComputerUseError::new(
            ComputerUseErrorCode::InteractiveDesktopUnavailable,
            "desktop lost after alt tap",
        )
        .with_details(ComputerUseErrorDetails {
            phase: Some(ComputerUseErrorPhase::ActivationDispatch),
            input_sent: Some(ComputerUseInputState::Sent),
            ..Default::default()
        }),
    );
    let act_details = activation_post_alt_tap
        .details
        .expect("activation post-alt-tap details");
    assert_eq!(act_details.input_sent, Some(ComputerUseInputState::Sent));
    assert_eq!(
        act_details.completion,
        Some(ComputerUseCompletionState::Unknown)
    );
    assert_eq!(act_details.effect_unknown, Some(true));

    // Producer-shaped PostInput(ForegroundActivationRefused) without an explicit
    // action_attempted=false must still retain ActivationDispatch/Sent/Unknown.
    let mut no_action_attempted = ComputerUseErrorDetails {
        phase: Some(ComputerUseErrorPhase::ActivationDispatch),
        focus_mutation_attempted: Some(true),
        input_sent: Some(ComputerUseInputState::Sent),
        completion: Some(ComputerUseCompletionState::Unknown),
        effect_unknown: Some(true),
        automatic_input: Some(false),
        blind_retry: Some(false),
        fresh_observation_required: Some(true),
        ..Default::default()
    };
    no_action_attempted.action_attempted = None;
    let preserved = local_mutation_attempt_failure(
        ComputerUseError::new(
            ComputerUseErrorCode::ForegroundActivationRefused,
            "target refused activation after alt tap",
        )
        .with_details(no_action_attempted),
    );
    let preserved_details = preserved
        .details
        .expect("post-input activation refusal details");
    assert_eq!(
        preserved_details.phase,
        Some(ComputerUseErrorPhase::ActivationDispatch)
    );
    assert_eq!(
        preserved_details.input_sent,
        Some(ComputerUseInputState::Sent)
    );
    assert_eq!(
        preserved_details.completion,
        Some(ComputerUseCompletionState::Unknown)
    );
    assert_eq!(preserved_details.effect_unknown, Some(true));
}
