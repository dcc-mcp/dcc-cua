use super::{Chord, MacPixels, resolve_exact_ax_focus};
use crate::{
    ComputerUseCompletionState, ComputerUseError, ComputerUseErrorCode, ComputerUseErrorDetails,
    ComputerUseErrorPhase, ComputerUseInputState,
};
use platform_macos::ax::exact_target::AxWindowId;
use rstest::rstest;

#[rstest]
#[case("ctrl+f01", false)]
#[case("f13", false)]
#[case("ctrl+f1", true)]
#[case("f12", true)]
fn function_keys_use_canonical_sdk_names(#[case] step: &str, #[case] supported: bool) {
    assert_eq!(Chord::parse(step).is_ok(), supported);
}

#[rstest]
#[case(
    false,
    ComputerUseErrorPhase::PreDispatch,
    ComputerUseInputState::NotSent,
    ComputerUseCompletionState::Known
)]
#[case(
    true,
    ComputerUseErrorPhase::ActionDispatch,
    ComputerUseInputState::Unknown,
    ComputerUseCompletionState::Unknown
)]
fn dispatch_errors_stamp_precise_phase(
    #[case] attempted: bool,
    #[case] phase: ComputerUseErrorPhase,
    #[case] input_sent: ComputerUseInputState,
    #[case] completion: ComputerUseCompletionState,
) {
    let error = ComputerUseError::new(
        ComputerUseErrorCode::TargetUnavailable,
        "the exact macOS window lacks AX focus",
    );
    let stamped = MacPixels::stamp_dispatch_error(error, attempted);
    let details = stamped.details.as_deref().expect("dispatch error details");
    assert_eq!(details.phase, Some(phase));
    assert_eq!(details.action_attempted, Some(attempted));
    assert_eq!(details.input_sent, Some(input_sent));
    assert_eq!(details.completion, Some(completion));
    assert_eq!(details.effect_unknown, Some(attempted));
    assert_eq!(details.blind_retry, Some(false));
    assert_eq!(details.fresh_observation_required, Some(true));
    assert_eq!(stamped.message, "the exact macOS window lacks AX focus");
}

#[rstest]
fn dispatch_error_stamping_preserves_existing_diagnostics() {
    let error = ComputerUseError::new(
        ComputerUseErrorCode::TargetUnavailable,
        "the exact macOS window lacks AX focus",
    )
    .with_details(ComputerUseErrorDetails {
        timed_out: Some(true),
        ..Default::default()
    });
    let stamped = MacPixels::stamp_dispatch_error(error, false);
    let details = stamped.details.as_deref().expect("dispatch error details");
    assert_eq!(details.phase, Some(ComputerUseErrorPhase::PreDispatch));
    assert_eq!(details.timed_out, Some(true));
}

#[rstest]
#[case::exact_focus(
    Some(AxWindowId::window(42)),
    Some(100),
    true,
    Some(AxWindowId::window(42)),
    true,
    0
)]
#[case::confirmed_other_window_fails_closed(
    Some(AxWindowId::window(99)),
    Some(100),
    true,
    Some(AxWindowId::window(99)),
    false,
    0
)]
#[case::timeout_recovers_after_reactivation(
    None,
    Some(100),
    true,
    Some(AxWindowId::window(42)),
    true,
    1
)]
#[case::timeout_when_not_frontmost(None, Some(200), true, Some(AxWindowId::window(42)), false, 0)]
#[case::timeout_when_reactivation_fails(
    None,
    Some(100),
    false,
    Some(AxWindowId::window(42)),
    false,
    1
)]
#[case::timeout_when_recheck_mismatches(
    None,
    Some(100),
    true,
    Some(AxWindowId::window(99)),
    false,
    1
)]
#[case::timeout_when_recheck_fails(None, Some(100), true, None, false, 1)]
fn ax_focus_read_requires_exact_focus_and_only_recovers_timeout(
    #[case] initial_focus: Option<AxWindowId>,
    #[case] frontmost: Option<i32>,
    #[case] reactivation: bool,
    #[case] recheck_focus: Option<AxWindowId>,
    #[case] expected_allow: bool,
    #[case] expected_reactivations: usize,
) {
    let mut reads = 0;
    let mut reactivations = 0;
    let decision = resolve_exact_ax_focus(
        100,
        42,
        || {
            reads += 1;
            if reads == 1 {
                initial_focus
            } else {
                recheck_focus
            }
        },
        || frontmost,
        || {
            reactivations += 1;
            reactivation
        },
    );
    assert_eq!(decision.allow_input, expected_allow);
    assert_eq!(reactivations, expected_reactivations);
    assert_eq!(
        decision.reason == "the exact macOS window lacks AX focus",
        !expected_allow
    );
    let expected_reads = 1 + usize::from(expected_reactivations > 0 && reactivation);
    assert_eq!(reads, expected_reads);
}
