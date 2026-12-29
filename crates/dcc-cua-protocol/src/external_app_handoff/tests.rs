use rstest::rstest;

use super::*;

const VALID_SHA256: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn binding() -> ExternalAppHandoffBinding {
    ExternalAppHandoffBinding {
        connection_id: "conn-1".into(),
        session_id: "sess-1".into(),
        browser_process_id: 4001,
        browser_window_handle: 9001,
        fixture_origin: "http://127.0.0.1:41234".into(),
        uri_scheme: "dcc-cua-fixture".into(),
        expected_handler_id: "fixture-handler-v1".into(),
        expected_handler_sha256: VALID_SHA256.into(),
        browser_integrity: ProcessIntegrityLevel::Medium,
        handler_integrity: ProcessIntegrityLevel::Medium,
    }
}

fn handler_ok() -> HandlerProbeSnapshot {
    HandlerProbeSnapshot {
        handler_present: true,
        handler_id: "fixture-handler-v1".into(),
        handler_sha256: VALID_SHA256.into(),
        handler_integrity: ProcessIntegrityLevel::Medium,
    }
}

fn prompt_obs(
    locale: PromptLocale,
    generation: u64,
    overlay_state: OverlayState,
) -> ExternalAppPromptObservation {
    let classification = match locale {
        PromptLocale::EnUs => classify_chromium_external_app_prompt(
            "Open SecretFixtureApp — WORKSTATION-SEED-99?",
            "http://127.0.0.1:41234 wants to open this application (dcc-cua-fixture://handoff?token=sk_secret_98765).",
            "Open SecretFixtureApp",
            "Cancel",
            "dcc-cua-fixture",
        )
        .expect("en-US prompt must classify"),
        PromptLocale::ZhCn => classify_chromium_external_app_prompt(
            "要打开 SecretFixtureApp 吗？ — C:\\Users\\seed_user_alice\\app.exe",
            "127.0.0.1:41234 想打开此应用 (dcc-cua-fixture://handoff?secret=Bearer_abc)。",
            "打开 SecretFixtureApp",
            "取消",
            "dcc-cua-fixture",
        )
        .expect("zh-CN prompt must classify"),
    };
    ExternalAppPromptObservation {
        browser_process_id: 4001,
        browser_window_handle: 9001,
        fixture_origin: "http://127.0.0.1:41234".into(),
        uri_scheme: "dcc-cua-fixture".into(),
        observation_generation: generation,
        classification,
        overlay_state,
    }
}

#[rstest]
#[case(
    PromptLocale::EnUs,
    true,
    OverlayState::RuntimeOverlayYielded,
    ExternalAppDeliveryStatus::ConfirmedColdLaunch
)]
#[case(
    PromptLocale::ZhCn,
    false,
    OverlayState::Clear,
    ExternalAppDeliveryStatus::ConfirmedWarmInstance
)]
fn distinguishes_all_phases_cold_vs_warm_and_blocks_retry_after_confirmation(
    #[case] locale: PromptLocale,
    #[case] cold_launch: bool,
    #[case] overlay_state: OverlayState,
    #[case] expected_status: ExternalAppDeliveryStatus,
) {
    let mut session = ExternalAppHandoffSession::new(binding()).unwrap();
    session
        .record_web_click(4001, 9001, "http://127.0.0.1:41234", "dcc-cua-fixture")
        .unwrap();
    session
        .observe_native_prompt(&prompt_obs(locale, 1, overlay_state))
        .unwrap();
    session
        .confirm_external_app(&ExternalAppConfirmationInput {
            observation_generation: 1,
            consent_state: ConsentState::Granted,
            overlay_state,
            handler_snapshot: handler_ok(),
        })
        .unwrap();

    let status = session.record_delivery_evidence(&ExternalAppDeliveryEvidence {
        handler_id: "fixture-handler-v1".into(),
        handler_sha256: VALID_SHA256.into(),
        ack_observed: true,
        ack_matches_nonce: true,
        launched_new_process: Some(cold_launch),
        delivered_process_id: Some(7777),
    });
    assert_eq!(status, expected_status);

    // Retrying web click or confirmation after verified delivery must fail closed with zero extra input.
    let retry_err = session
        .record_web_click(4001, 9001, "http://127.0.0.1:41234", "dcc-cua-fixture")
        .unwrap_err();
    assert_eq!(retry_err, ExternalAppRefusalReason::AlreadyDelivered);

    let confirm_retry = session
        .confirm_external_app(&ExternalAppConfirmationInput {
            observation_generation: 1,
            consent_state: ConsentState::Granted,
            overlay_state,
            handler_snapshot: handler_ok(),
        })
        .unwrap_err();
    assert_eq!(confirm_retry, ExternalAppRefusalReason::AlreadyDelivered);

    let receipt = session.redact_and_export();
    assert!(receipt.phases.web_click_delivered);
    assert!(receipt.phases.native_prompt_observed);
    assert!(receipt.phases.confirmation_dispatched);
    assert_eq!(receipt.phases.delivery_status, expected_status);
    assert_eq!(receipt.outcome, ExternalAppHandoffOutcome::Refused);
    assert!(!receipt.additional_input_sent);
    assert!(receipt.retry_blocked_after_confirmation);
}

#[rstest]
fn missing_handler_ack_remains_unresolved_inferred() {
    let mut session = ExternalAppHandoffSession::new(binding()).unwrap();
    session
        .record_web_click(4001, 9001, "http://127.0.0.1:41234", "dcc-cua-fixture")
        .unwrap();
    session
        .observe_native_prompt(&prompt_obs(PromptLocale::EnUs, 1, OverlayState::Clear))
        .unwrap();
    session
        .confirm_external_app(&ExternalAppConfirmationInput {
            observation_generation: 1,
            consent_state: ConsentState::Granted,
            overlay_state: OverlayState::Clear,
            handler_snapshot: handler_ok(),
        })
        .unwrap();

    let status = session.record_delivery_evidence(&ExternalAppDeliveryEvidence {
        handler_id: "fixture-handler-v1".into(),
        handler_sha256: VALID_SHA256.into(),
        ack_observed: false,
        ack_matches_nonce: false,
        launched_new_process: None,
        delivered_process_id: None,
    });
    assert_eq!(status, ExternalAppDeliveryStatus::UnresolvedInferred);
    let receipt = session.redact_and_export();
    assert_eq!(receipt.outcome, ExternalAppHandoffOutcome::Unresolved);
    assert_eq!(session.error_summary().code, "delivery_unresolved_inferred");
}

#[rstest]
#[case(
    ConsentState::Denied,
    OverlayState::Clear,
    true,
    ProcessIntegrityLevel::Medium,
    ExternalAppRefusalReason::ConsentDenied
)]
#[case(
    ConsentState::Missing,
    OverlayState::Clear,
    true,
    ProcessIntegrityLevel::Medium,
    ExternalAppRefusalReason::ConsentMissing
)]
#[case(
    ConsentState::Granted,
    OverlayState::ForeignOccluder,
    true,
    ProcessIntegrityLevel::Medium,
    ExternalAppRefusalReason::ForeignOccluder
)]
#[case(
    ConsentState::Granted,
    OverlayState::Clear,
    false,
    ProcessIntegrityLevel::Medium,
    ExternalAppRefusalReason::HandlerMissing
)]
#[case(
    ConsentState::Granted,
    OverlayState::Clear,
    true,
    ProcessIntegrityLevel::High,
    ExternalAppRefusalReason::IntegrityMismatch
)]
fn refusal_conditions_produce_typed_reason_and_zero_additional_input(
    #[case] consent: ConsentState,
    #[case] overlay: OverlayState,
    #[case] handler_present: bool,
    #[case] handler_integrity: ProcessIntegrityLevel,
    #[case] expected_reason: ExternalAppRefusalReason,
) {
    let mut session = ExternalAppHandoffSession::new(binding()).unwrap();
    session
        .record_web_click(4001, 9001, "http://127.0.0.1:41234", "dcc-cua-fixture")
        .unwrap();
    session
        .observe_native_prompt(&prompt_obs(PromptLocale::EnUs, 1, OverlayState::Clear))
        .unwrap();

    let err = session
        .confirm_external_app(&ExternalAppConfirmationInput {
            observation_generation: 1,
            consent_state: consent,
            overlay_state: overlay,
            handler_snapshot: HandlerProbeSnapshot {
                handler_present,
                handler_id: "fixture-handler-v1".into(),
                handler_sha256: VALID_SHA256.into(),
                handler_integrity,
            },
        })
        .unwrap_err();
    assert_eq!(err, expected_reason);
    let receipt = session.redact_and_export();
    assert!(!receipt.additional_input_sent);
    assert!(!receipt.phases.confirmation_dispatched);
    assert_eq!(receipt.refusal_reason, Some(expected_reason));
}

#[rstest]
fn operator_intervention_resumes_only_with_fresh_observation_generation() {
    let mut session = ExternalAppHandoffSession::new(binding()).unwrap();
    session
        .record_web_click(4001, 9001, "http://127.0.0.1:41234", "dcc-cua-fixture")
        .unwrap();
    let paused = session
        .observe_native_prompt(&prompt_obs(
            PromptLocale::EnUs,
            2,
            OverlayState::ForeignOccluder,
        ))
        .unwrap_err();
    assert_eq!(paused, ExternalAppRefusalReason::ForeignOccluder);

    // Same generation must be rejected as stale.
    let stale_resume = session
        .resume_with_fresh_evidence(
            &prompt_obs(PromptLocale::EnUs, 2, OverlayState::Clear),
            &handler_ok(),
        )
        .unwrap_err();
    assert_eq!(stale_resume, ExternalAppRefusalReason::StaleObservation);

    // Strictly newer generation succeeds and permits confirmation + delivery.
    session
        .resume_with_fresh_evidence(
            &prompt_obs(PromptLocale::EnUs, 3, OverlayState::Clear),
            &handler_ok(),
        )
        .unwrap();
    session
        .confirm_external_app(&ExternalAppConfirmationInput {
            observation_generation: 3,
            consent_state: ConsentState::Granted,
            overlay_state: OverlayState::Clear,
            handler_snapshot: handler_ok(),
        })
        .unwrap();
    let receipt = session.redact_and_export();
    assert!(receipt.resumed_after_operator_intervention);
    assert!(receipt.phases.confirmation_dispatched);
}

#[rstest]
fn seeded_redaction_regression_strips_secrets_paths_titles_uris_hosts_and_screenshots() {
    let seeded_markers = [
        "WORKSTATION-SEED-99",
        "seed_user_alice",
        "C:\\Users\\seed_user_alice\\AppData\\Local\\Temp\\fixture.exe",
        "SecretFixtureApp",
        "dcc-cua-fixture://handoff",
        "sk_secret_98765",
        "alice@example.com",
        "Bearer eyJhbGciOi",
        "iVBORw0KGgo", // PNG base64 header
        "\u{89}PNG",
    ];

    let obs = prompt_obs(PromptLocale::EnUs, 1, OverlayState::Clear);
    let mut session = ExternalAppHandoffSession::new(binding()).unwrap();
    session
        .record_web_click(4001, 9001, "http://127.0.0.1:41234", "dcc-cua-fixture")
        .unwrap();
    session.observe_native_prompt(&obs).unwrap();
    session
        .confirm_external_app(&ExternalAppConfirmationInput {
            observation_generation: 1,
            consent_state: ConsentState::Granted,
            overlay_state: OverlayState::Clear,
            handler_snapshot: handler_ok(),
        })
        .unwrap();
    session.record_delivery_evidence(&ExternalAppDeliveryEvidence {
        handler_id: "fixture-handler-v1".into(),
        handler_sha256: VALID_SHA256.into(),
        ack_observed: true,
        ack_matches_nonce: true,
        launched_new_process: Some(true),
        delivered_process_id: Some(8888),
    });

    let receipt_json = serde_json::to_string(&session.redact_and_export()).unwrap();
    let summary_json = serde_json::to_string(&session.error_summary()).unwrap();
    for payload in [&receipt_json, &summary_json] {
        for secret in &seeded_markers {
            assert!(
                !payload.contains(secret),
                "seeded sensitive token {secret:?} leaked into exported payload: {payload}"
            );
        }
    }
}

#[rstest]
fn missing_ack_blocks_replay_but_late_handler_evidence_can_confirm() {
    let mut session = ExternalAppHandoffSession::new(binding()).unwrap();
    let click = |session: &mut ExternalAppHandoffSession| {
        session.record_web_click(4001, 9001, "http://127.0.0.1:41234", "dcc-cua-fixture")
    };
    click(&mut session).unwrap();
    let prompt = prompt_obs(PromptLocale::ZhCn, 1, OverlayState::Clear);
    session.observe_native_prompt(&prompt).unwrap();
    let input = ExternalAppConfirmationInput {
        observation_generation: 1,
        consent_state: ConsentState::Granted,
        overlay_state: OverlayState::Clear,
        handler_snapshot: handler_ok(),
    };
    session.confirm_external_app(&input).unwrap();
    let pending = Err(ExternalAppRefusalReason::ConfirmationPending);
    assert_eq!(click(&mut session), pending);
    assert_eq!(session.confirm_external_app(&input), pending);
    assert_eq!(session.observe_native_prompt(&prompt), pending);
    let blocked = session.redact_and_export();
    assert!(blocked.retry_blocked_after_confirmation);
    assert!(!blocked.additional_input_sent);
    assert_eq!(
        blocked.phases.delivery_status,
        ExternalAppDeliveryStatus::UnresolvedInferred
    );
    assert_eq!(session.error_summary().code, "confirmation_pending");

    let mut evidence = ExternalAppDeliveryEvidence {
        handler_id: "fixture-handler-v1".into(),
        handler_sha256: VALID_SHA256.into(),
        ack_observed: true,
        ack_matches_nonce: true,
        launched_new_process: Some(false),
        delivered_process_id: Some(3001),
    };
    let confirmed = ExternalAppDeliveryStatus::ConfirmedWarmInstance;
    assert_eq!(session.record_delivery_evidence(&evidence), confirmed);
    evidence.ack_observed = false;
    assert_eq!(session.record_delivery_evidence(&evidence), confirmed);
    assert_eq!(
        click(&mut session),
        Err(ExternalAppRefusalReason::AlreadyDelivered)
    );
}
