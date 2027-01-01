use super::{Chord, MacPixels};
use crate::{
    ComputerUseCompletionState, ComputerUseError, ComputerUseErrorCode, ComputerUseErrorDetails,
    ComputerUseErrorPhase, ComputerUseInputState,
};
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
