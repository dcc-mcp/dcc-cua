use super::*;
use crate::attached_focus::run_responsive_attachment;
use dcc_cua_protocol::activation_probe::ActivationProbeDiagnostic;
use rstest::rstest;
use std::cell::{Cell, RefCell};

fn diagnostic(role: ActivationProbeRole, phase: ActivationProbePhase) -> UiaError {
    UiaError::ActivationProbeFailed(ActivationProbeDiagnostic {
        role,
        phase,
        elapsed_micros: 40_000,
        timeout_ms: 40,
        os_error: 1460,
    })
}

#[rstest]
#[case("ready", false, false, true)]
#[case("target_failed", true, false, false)]
#[case("foreign_foreground_failed", false, true, false)]
#[case("interrupted", false, false, false)]
#[case("stopped_before", false, false, false)]
fn attached_activation_probes_preserve_stop_and_attachment_fences(
    #[case] variant: &str,
    #[case] target_failed: bool,
    #[case] foreground_failed: bool,
    #[case] attach: bool,
) {
    let events = RefCell::new(Vec::<&str>::new());
    let attached = Cell::new(0);
    let stopped = Cell::new(variant == "stopped_before");
    let gates = Cell::new(0);
    let outcome = run_responsive_attachment(
        || {
            events.borrow_mut().push("gate");
            gates.set(gates.get() + 1);
            if stopped.get() {
                Err(UiaError::UserInterrupted)
            } else {
                Ok(())
            }
        },
        || {
            events.borrow_mut().push("target_probe");
            if target_failed {
                return Err(diagnostic(
                    ActivationProbeRole::Target,
                    ActivationProbePhase::BeforeInputAttachment,
                ));
            }
            events.borrow_mut().push("foreground_probe");
            if foreground_failed {
                return Err(diagnostic(
                    ActivationProbeRole::Foreground,
                    ActivationProbePhase::BeforeInputAttachment,
                ));
            }
            if variant == "interrupted" {
                stopped.set(true);
            } else {
                let fixture = Fixture::new();
                probe_activation_input_queue(
                    fixture.window,
                    ActivationProbeRole::Foreground,
                    ActivationProbePhase::BeforeInputAttachment,
                )?;
            }
            Ok(())
        },
        || {
            events.borrow_mut().push("attach");
            attached.set(attached.get() + 1);
            Ok(())
        },
    );
    assert_eq!(attached.get(), usize::from(attach));
    assert_eq!(
        gates.get(),
        if attach || variant == "interrupted" {
            2
        } else {
            1
        }
    );
    assert_eq!(
        events.borrow().last().copied(),
        if attach {
            Some("attach")
        } else if variant == "interrupted" || variant == "stopped_before" {
            Some("gate")
        } else if target_failed {
            Some("target_probe")
        } else {
            Some("foreground_probe")
        }
    );
    match variant {
        "target_failed" => assert!(matches!(
            outcome,
            Err(UiaError::ActivationProbeFailed(ActivationProbeDiagnostic {
                role: ActivationProbeRole::Target,
                ..
            }))
        )),
        "foreign_foreground_failed" => assert!(matches!(
            outcome,
            Err(UiaError::ActivationProbeFailed(ActivationProbeDiagnostic {
                role: ActivationProbeRole::Foreground,
                ..
            }))
        )),
        "interrupted" | "stopped_before" => {
            assert!(matches!(outcome, Err(UiaError::UserInterrupted)))
        }
        _ => assert!(outcome.is_ok()),
    }
}
