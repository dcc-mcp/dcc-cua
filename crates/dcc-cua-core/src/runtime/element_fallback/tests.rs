use super::*;
use crate::observation_bounds::{
    BoundsConfidence, ObservationPoint, ObservationRect, enrich_accessibility_observation_bounds,
};
use rstest::rstest;

fn fixture() -> (ComputerUseSession, ComputerUseObservation) {
    let driver = ComputerUseDriver::create().unwrap();
    let session = driver
        .session(
            ComputerUseTargetScope {
                process_id: Some(42),
                window_handle: Some(77),
                ..Default::default()
            },
            "test",
            "fallback-session",
        )
        .unwrap();
    let observation = ComputerUseObservation {
        observation_id: "observation-1".into(),
        window_handle: 77,
        process_id: 42,
        window_title: "test".into(),
        width: 1000,
        height: 800,
        source_rect: [100, 200, 1000, 800],
        capture_backend: "windows_uia".into(),
        capture_provenance: json!({
            "accessibility_backend": "windows_uia",
        }),
        session_id: "fallback-session".into(),
    };
    (session, observation)
}

fn unsupported_click_error() -> ComputerUseError {
    ComputerUseError::new(
        ComputerUseErrorCode::UnsupportedAction,
        "click requires InvokePattern, TogglePattern, ExpandCollapsePattern, LegacyIAccessiblePattern, or a native button handle",
    )
}

#[rstest]
#[case::by_element_index(Some(1), None)]
#[case::by_element_token(None, Some("dcc-wuia:1"))]
fn high_confidence_unsupported_click_suggests_pixel_click_and_center(
    #[case] element_index: Option<u32>,
    #[case] element_token: Option<&str>,
) {
    let (mut session, observation) = fixture();
    let mut accessibility = json!({
        "backend": "windows_uia",
        "elements": [
            {
                "element_index": 0,
                "element_token": "dcc-wuia:0",
                "depth": 0,
                "control_type": "Window",
                "bounds": {"x": 100.0, "y": 200.0, "width": 1000.0, "height": 800.0}
            },
            {
                "element_index": 1,
                "element_token": "dcc-wuia:1",
                "depth": 1,
                "control_type": "Text",
                "bounds": {"x": 300.0, "y": 400.0, "width": 200.0, "height": 60.0}
            }
        ]
    });
    enrich_accessibility_observation_bounds(&mut accessibility, &observation);
    session.remember_element_observation_bounds(&accessibility, &observation);

    let action = ComputerUseAction {
        action: "click".into(),
        element_index,
        element_token: element_token.map(str::to_owned),
        ..Default::default()
    };
    let enriched = session.enrich_unsupported_element_click_error(
        &action,
        &observation,
        unsupported_click_error(),
    );

    assert_eq!(enriched.code, ComputerUseErrorCode::UnsupportedAction);
    let details = enriched
        .details
        .as_deref()
        .expect("high-confidence click fallback should attach details");
    assert_eq!(
        details.bounds_observation,
        Some(ObservationRect {
            x: 200.0,
            y: 200.0,
            width: 200.0,
            height: 60.0,
        })
    );
    assert_eq!(
        details.center_observation,
        Some(ObservationPoint { x: 300.0, y: 230.0 })
    );
    assert_eq!(details.observation_width, Some(1000));
    assert_eq!(details.observation_height, Some(800));
    assert_eq!(details.bounds_confidence, Some(BoundsConfidence::High));
    assert_eq!(details.bounds_coordinate_mismatch, Some(false));
    assert_eq!(details.bounds_estimated_scale, None);
    assert_eq!(
        details.suggested_fallback.as_deref(),
        Some(SUGGESTED_FALLBACK_PIXEL_CLICK)
    );
}

#[rstest]
#[case::by_element_index(Some(2), None)]
#[case::by_element_token(None, Some("dcc-wuia:2"))]
fn low_confidence_mismatched_subtree_omits_pixel_click_suggestion(
    #[case] element_index: Option<u32>,
    #[case] element_token: Option<&str>,
) {
    let (mut session, observation) = fixture();
    // Simulate a Qt WebEngine subtree reporting 1.5x DPI-inflated bounds
    // relative to the 1000x800 physical host window.
    let mut accessibility = json!({
        "backend": "windows_uia",
        "elements": [
            {
                "element_index": 0,
                "element_token": "dcc-wuia:0",
                "depth": 0,
                "control_type": "Window",
                "bounds": {"x": 100.0, "y": 200.0, "width": 1000.0, "height": 800.0}
            },
            {
                "element_index": 1,
                "element_token": "dcc-wuia:1",
                "depth": 1,
                "control_type": "Document",
                "bounds": {"x": 100.0, "y": 200.0, "width": 1500.0, "height": 1200.0}
            },
            {
                "element_index": 2,
                "element_token": "dcc-wuia:2",
                "depth": 2,
                "control_type": "Custom",
                "bounds": {"x": 400.0, "y": 500.0, "width": 300.0, "height": 90.0}
            }
        ]
    });
    enrich_accessibility_observation_bounds(&mut accessibility, &observation);
    session.remember_element_observation_bounds(&accessibility, &observation);

    let action = ComputerUseAction {
        action: "click".into(),
        element_index,
        element_token: element_token.map(str::to_owned),
        ..Default::default()
    };
    let enriched = session.enrich_unsupported_element_click_error(
        &action,
        &observation,
        unsupported_click_error(),
    );

    assert_eq!(enriched.code, ComputerUseErrorCode::UnsupportedAction);
    let details = enriched
        .details
        .as_deref()
        .expect("low-confidence click fallback should still attach bounds and confidence");
    assert_eq!(
        details.bounds_observation,
        Some(ObservationRect {
            x: 300.0,
            y: 300.0,
            width: 300.0,
            height: 90.0,
        })
    );
    assert_eq!(
        details.center_observation,
        Some(ObservationPoint { x: 450.0, y: 345.0 })
    );
    assert_eq!(details.bounds_confidence, Some(BoundsConfidence::Low));
    assert_eq!(details.bounds_coordinate_mismatch, Some(true));
    assert_eq!(details.bounds_estimated_scale, Some(1.5));
    assert_eq!(
        details.suggested_fallback, None,
        "low-confidence mismatched bounds must not recommend pixel_click"
    );

    let serialized = serde_json::to_value(details).unwrap();
    assert!(serialized.get("suggested_fallback").is_none());
    assert_eq!(serialized["bounds_confidence"], "low");
    assert_eq!(serialized["bounds_coordinate_mismatch"], true);
}

#[rstest]
fn local_mutation_attempt_failure_preserves_enriched_fallback_details() {
    let (mut session, observation) = fixture();
    let mut accessibility = json!({
        "backend": "windows_uia",
        "elements": [
            {
                "element_index": 0,
                "element_token": "dcc-wuia:0",
                "depth": 0,
                "bounds": {"x": 100.0, "y": 200.0, "width": 1000.0, "height": 800.0}
            },
            {
                "element_index": 1,
                "element_token": "dcc-wuia:1",
                "depth": 1,
                "control_type": "Text",
                "bounds": {"x": 200.0, "y": 300.0, "width": 100.0, "height": 40.0}
            }
        ]
    });
    enrich_accessibility_observation_bounds(&mut accessibility, &observation);
    session.remember_element_observation_bounds(&accessibility, &observation);

    let action = ComputerUseAction {
        action: "click".into(),
        element_token: Some("dcc-wuia:1".into()),
        ..Default::default()
    };
    let enriched = session.enrich_unsupported_element_click_error(
        &action,
        &observation,
        unsupported_click_error(),
    );
    let finished: ComputerUseResult<()> = session.finish_local_mutation_attempt(Err(enriched));
    let error = finished.expect_err("failed mutation remains Err");

    assert_eq!(error.code, ComputerUseErrorCode::UnsupportedAction);
    let details = error.details.as_deref().expect("details preserved");
    assert_eq!(
        details.phase,
        Some(ComputerUseErrorPhase::LocalMutationDispatch)
    );
    assert_eq!(details.automatic_input, Some(false));
    assert_eq!(
        details.center_observation,
        Some(ObservationPoint { x: 150.0, y: 120.0 })
    );
    assert_eq!(details.bounds_confidence, Some(BoundsConfidence::High));
    assert_eq!(
        details.suggested_fallback.as_deref(),
        Some(SUGGESTED_FALLBACK_PIXEL_CLICK)
    );
    assert!(
        session.observed_element_bounds.is_none(),
        "finish_local_mutation_attempt must invalidate cached observation bounds"
    );
}

#[rstest]
#[case::non_click_action("set_text", ComputerUseErrorCode::UnsupportedAction)]
#[case::toggle_action("toggle", ComputerUseErrorCode::UnsupportedAction)]
#[case::invalid_action_error("click", ComputerUseErrorCode::InvalidAction)]
#[case::stale_observation_error("click", ComputerUseErrorCode::StaleObservation)]
fn non_click_or_other_error_codes_are_not_enriched(
    #[case] action_name: &str,
    #[case] code: ComputerUseErrorCode,
) {
    let (mut session, observation) = fixture();
    let mut accessibility = json!({
        "backend": "windows_uia",
        "elements": [
            {
                "element_index": 0,
                "element_token": "dcc-wuia:0",
                "depth": 0,
                "bounds": {"x": 100.0, "y": 200.0, "width": 1000.0, "height": 800.0}
            },
            {
                "element_index": 1,
                "element_token": "dcc-wuia:1",
                "depth": 1,
                "bounds": {"x": 200.0, "y": 300.0, "width": 100.0, "height": 40.0}
            }
        ]
    });
    enrich_accessibility_observation_bounds(&mut accessibility, &observation);
    session.remember_element_observation_bounds(&accessibility, &observation);

    let action = ComputerUseAction {
        action: action_name.into(),
        element_token: Some("dcc-wuia:1".into()),
        ..Default::default()
    };
    let result = session.enrich_unsupported_element_click_error(
        &action,
        &observation,
        ComputerUseError::new(code, "original error"),
    );

    assert_eq!(result.code, code);
    assert!(result.details.is_none());
}

#[rstest]
fn stale_observation_fence_or_duplicate_selector_does_not_attach_bounds() {
    let (mut session, observation) = fixture();
    let mut accessibility = json!({
        "backend": "windows_uia",
        "elements": [
            {
                "element_index": 0,
                "element_token": "dcc-wuia:0",
                "depth": 0,
                "bounds": {"x": 100.0, "y": 200.0, "width": 1000.0, "height": 800.0}
            },
            {
                "element_index": 1,
                "element_token": "dcc-wuia:dup",
                "depth": 1,
                "bounds": {"x": 200.0, "y": 300.0, "width": 100.0, "height": 40.0}
            },
            {
                "element_index": 2,
                "element_token": "dcc-wuia:dup",
                "depth": 1,
                "bounds": {"x": 400.0, "y": 500.0, "width": 100.0, "height": 40.0}
            }
        ]
    });
    enrich_accessibility_observation_bounds(&mut accessibility, &observation);
    session.remember_element_observation_bounds(&accessibility, &observation);

    // Duplicate token must fail closed and attach no bounds.
    let dup_action = ComputerUseAction {
        action: "click".into(),
        element_token: Some("dcc-wuia:dup".into()),
        ..Default::default()
    };
    let dup_error = session.enrich_unsupported_element_click_error(
        &dup_action,
        &observation,
        unsupported_click_error(),
    );
    assert!(dup_error.details.is_none());

    // Mismatched observation_id must fail closed even for unique element_index.
    let mut other_observation = observation.clone();
    other_observation.observation_id = "observation-2".into();
    let stale_action = ComputerUseAction {
        action: "click".into(),
        element_index: Some(1),
        ..Default::default()
    };
    let stale_error = session.enrich_unsupported_element_click_error(
        &stale_action,
        &other_observation,
        unsupported_click_error(),
    );
    assert!(stale_error.details.is_none());
}

#[rstest]
fn high_confidence_center_outside_image_keeps_diagnostics_but_omits_pixel_click() {
    let (mut session, observation) = fixture();
    // UIA bounds 15px left of source_rect are still inside the 16px confidence
    // margin, so this element is "high confidence" yet its mapped center (-5,230)
    // lies outside the 1000x800 observation image and cannot be clicked.
    let mut accessibility = json!({
        "backend": "windows_uia",
        "elements": [
            {
                "element_index": 0,
                "element_token": "dcc-wuia:0",
                "depth": 0,
                "bounds": {"x": 100.0, "y": 200.0, "width": 1000.0, "height": 800.0}
            },
            {
                "element_index": 1,
                "element_token": "dcc-wuia:1",
                "depth": 1,
                "control_type": "Text",
                "bounds": {"x": 85.0, "y": 400.0, "width": 20.0, "height": 60.0}
            }
        ]
    });
    enrich_accessibility_observation_bounds(&mut accessibility, &observation);
    session.remember_element_observation_bounds(&accessibility, &observation);

    let action = ComputerUseAction {
        action: "click".into(),
        element_token: Some("dcc-wuia:1".into()),
        ..Default::default()
    };
    let enriched = session.enrich_unsupported_element_click_error(
        &action,
        &observation,
        unsupported_click_error(),
    );

    let details = enriched
        .details
        .as_deref()
        .expect("fallback should still attach diagnostic details");
    assert_eq!(details.bounds_confidence, Some(BoundsConfidence::High));
    assert_eq!(
        details.bounds_observation,
        Some(ObservationRect {
            x: -15.0,
            y: 200.0,
            width: 20.0,
            height: 60.0,
        })
    );
    assert_eq!(
        details.center_observation,
        Some(ObservationPoint { x: -5.0, y: 230.0 }),
        "raw center must be preserved, never clamped"
    );
    assert_eq!(details.suggested_fallback, None);
}
