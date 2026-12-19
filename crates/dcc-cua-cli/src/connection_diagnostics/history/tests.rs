use super::*;
use rstest::rstest;

#[rstest]
#[case(None, None, ExecutionEvidence::RpcAcceptedWithReadback)]
#[case(Some(0), Some(0), ExecutionEvidence::RpcAcceptedWithReadback)]
#[case(Some(2), Some(1), ExecutionEvidence::RpcAcceptedWithReadback)]
#[case(Some(2), Some(2), ExecutionEvidence::CheckedPlanCompleted)]
fn checked_completion_requires_positive_matching_steps(
    #[case] planned_steps: Option<u32>,
    #[case] confirmed_steps: Option<u32>,
    #[case] expected: ExecutionEvidence,
) {
    let row = Event {
        origin: "checked_v2".into(),
        route: Route::CheckedScript,
        actions: 2,
        readbacks: 2,
        planned_steps,
        confirmed_steps,
        ..Event::default()
    };
    assert_eq!(row.execution_evidence(), expected);
}

#[rstest]
#[case(Status::Failed)]
#[case(Status::Interrupted)]
#[case(Status::Disconnected)]
#[case(Status::CleanupFailed)]
fn abnormal_end_overrides_prior_readbacks(#[case] status: Status) {
    let row = Event {
        status,
        actions: 1,
        readbacks: 1,
        ..Event::default()
    };
    assert_eq!(row.execution_evidence(), ExecutionEvidence::OutcomeUnknown);
}

#[rstest]
fn history_filters_before_counting_and_keeps_last_action_pending() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().canonicalize().unwrap();
    let now = unix_time_millis();
    let event = |status| Event {
        status,
        origin: "mcp".into(),
        ended_ms: now - 1,
        ..Event::default()
    };
    let report = Report {
        schema: SCHEMA.into(),
        version: "1.0.0".into(),
        revision: None,
        updated_ms: now,
        discarded: 0,
        model: None,
        images: 0,
        output_bytes: 0,
        rows: VecDeque::from([
            event(Status::QueueTimeout),
            event(Status::SameConnection),
            event(Status::QueueUnavailable),
            event(Status::PreviousStopped),
            event(Status::StartFailed),
            event(Status::Closed),
            event(Status::Failed),
            Event {
                actions: 1,
                readbacks: 1,
                route: Route::Single,
                ..event(Status::Closed)
            },
            Event {
                origin: "checked_v2".into(),
                actions: 1,
                readbacks: 1,
                planned_steps: Some(1),
                confirmed_steps: Some(1),
                route: Route::CheckedScript,
                ..event(Status::Closed)
            },
            Event {
                traffic: Traffic::Benchmark,
                ..event(Status::QueueTimeout)
            },
            Event {
                ended_ms: now,
                actions: 2,
                readbacks: 1,
                route: Route::UnattributedMulti,
                ..event(Status::NoReadback)
            },
        ]),
    };
    let id = format!("mcp-connection-{}", uuid::Uuid::new_v4());
    registry::publish_private(&dir.join("decisions"), &id, &report).unwrap();
    let result = query(&["--recent=1".into()], Some(dir)).unwrap();
    assert_eq!(result["tasks"], 10);
    assert_eq!(
        result["execution_evidence"],
        json!({
            "blocked_before_start": 4, "start_failed": 1, "no_action_recorded": 1,
            "outcome_unknown": 1, "rpc_accepted_awaiting_readback": 1,
            "rpc_accepted_with_readback": 1, "checked_plan_completed": 1
        })
    );
    assert_eq!(result["outcomes"]["no_readback"], 1);
    assert_eq!(result["recent"][0]["event"]["status"], "no_readback");
    assert_eq!(
        result["recent"][0]["execution_evidence"],
        "rpc_accepted_awaiting_readback"
    );
}
