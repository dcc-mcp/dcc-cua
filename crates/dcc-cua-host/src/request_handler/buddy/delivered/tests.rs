use super::super::Delivery;
use super::*;
use crate::tests::buddy::{action_observation, mock_buddy_pair};
use agent_buddy_protocol::{BuddyCommand, BuddyEvent, InteractionKind, InteractionPhase};
use rstest::rstest;
use serde_json::json;

fn instance() -> Value {
    json!({"window_thread_id": 18, "window_class_hash": 42,
        "process_creation_time_100ns": 1234, "owner_window_handle": 0})
}

fn receipt(operation: &str, count: u32) -> ComputerUseToolResult {
    ComputerUseToolResult {
        status: ComputerUseToolStatus::Succeeded,
        value: json!({
            "success":true, "route":"windows_exact_pixel_final_input",
            "target":{"process_id":77,"window_handle":42}, "native_instance":instance(),
            "delivery":{"operation":operation,"mutation_attempted":true,
                "requested_events":count,"inserted_events":count,
                "cleanup_requested_events":0,"cleanup_inserted_events":0,
                "delivery_completed":true,"post_dispatch_validated":true}
        }),
        text: String::new(),
        images: vec![],
        degraded: false,
    }
}

fn raw(action: &str, intent: &str) -> HostAction {
    serde_json::from_value(json!({"action":action,"intent":intent,
        "input_kind":"raw_input","delivery_mode":"foreground"}))
    .unwrap()
}

// Exercise the real event producer, serialization and protocol decoder. No
// desktop, focus probe, user input or daemon connection is needed.
fn events(
    request: HostAction,
    before: u64,
    after: u64,
    result: Option<ComputerUseToolResult>,
) -> Vec<BuddyEvent> {
    let (buddy, _, sink) = mock_buddy_pair();
    let observed = action_observation();
    let intent = FeedbackIntent::authorized(&request);
    let action = request
        .into_computer_use(observed.observation_id.clone())
        .unwrap();
    let (kind, target) =
        action_target::observed_action_feedback(77, 42, &action, None, Some(&observed)).unwrap();
    let mut guard =
        InteractionGuard::begin_with(&buddy, "fixture", kind, target, Delivery::Sync).unwrap();
    guard.pending = intent.and_then(|intent| {
        Pending::prepare(
            &action,
            intent,
            &instance(),
            &observed.observation_id,
            |_| NonZeroU64::new(before),
        )
    });
    guard.finish_receipt(result.as_ref(), |id| {
        assert_eq!(id, observed.observation_id);
        NonZeroU64::new(after)
    });
    let events: Vec<_> = sink
        .lock()
        .unwrap()
        .iter()
        .filter_map(|cmd| match cmd {
            BuddyCommand::Emit { event, .. } => Some(event.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(events.len(), 2);
    let BuddyEvent::Interaction {
        phase: InteractionPhase::Begin,
        target,
        ..
    } = &events[0]
    else {
        panic!("missing begin");
    };
    assert!(
        !target
            .anchor
            .as_deref()
            .unwrap_or("")
            .starts_with("delivered.")
    );
    events
}

#[rstest]
#[case(&["W"], "delivered.key.tap:w")]
#[case(&["s"], "delivered.key.tap:s")]
#[case(&["Control","Shift","S"], "delivered.key.tap:ctrl+shift+s")]
#[case(&["Left"], "delivered.key.tap:left")]
fn only_confirmed_shortcuts_use_zero_length_end(#[case] keys: &[&str], #[case] anchor: &str) {
    let mut action = raw("keyboard_shortcut", "tool_shortcut");
    action.keys = keys.iter().map(|s| s.to_string()).collect();
    let result = receipt("keypress", keys.len() as u32 * 2);
    let output = events(action, 1, 1, Some(result));
    let BuddyEvent::Interaction {
        session,
        phase: InteractionPhase::End,
        kind: InteractionKind::Type { text_len: 0 },
        target,
    } = &output[1]
    else {
        panic!("expected shortcut end");
    };
    assert_eq!(session, "fixture");
    assert_eq!((target.pid, target.hwnd), (Some(77), Some(42)));
    assert_eq!(target.anchor.as_deref(), Some(anchor));
    println!("synthetic {}", serde_json::to_string(&output[1]).unwrap());
}

#[rstest]
#[case("right_click", None, "delivered.mouse.tap:right")]
#[case("click", Some("left"), "delivered.mouse.tap:left")]
#[case("drag", Some("middle"), "delivered.mouse.drag:middle")]
fn mouse_end_preserves_the_observed_target_and_direction(
    #[case] name: &str,
    #[case] button: Option<&str>,
    #[case] anchor: &str,
) {
    let mut action = raw(name, "navigate");
    action.button = button.map(str::to_owned);
    if name == "drag" {
        action.path = serde_json::from_value(json!([{"x":10,"y":10},{"x":70,"y":60}])).unwrap();
    } else {
        action.x = Some(70.0);
        action.y = Some(60.0);
    }
    let output = events(
        action,
        0,
        0,
        Some(receipt(if name == "drag" { "drag" } else { "click" }, 3)),
    );
    let BuddyEvent::Interaction {
        phase: InteractionPhase::End,
        kind,
        target,
        ..
    } = &output[1]
    else {
        panic!("no completed pointer feedback");
    };
    assert_eq!(target.anchor.as_deref(), Some(anchor));
    assert_eq!((target.pid, target.hwnd), (Some(77), Some(42)));
    match kind {
        InteractionKind::Drag { from, to } => {
            assert_eq!(
                (from.x, from.y, to.x, to.y),
                (-1780.0, 140.0, -1660.0, 240.0)
            );
        }
        InteractionKind::Click { button } => assert!(anchor.ends_with(button)),
        _ => panic!("wrong gesture"),
    }
    println!("synthetic {}", serde_json::to_string(&output[1]).unwrap());
}

#[rstest]
fn missing_or_changed_tool_context_and_unconfirmed_delivery_never_name_keys() {
    let mut action = raw("keypress", "tool_shortcut");
    action.keys = vec!["W".into()];
    for failure in 0..14 {
        let mut result = receipt("keypress", 2);
        let mut epochs = (1, 1);
        match failure {
            0 => epochs = (0, 0),
            1 => epochs = (1, 2),
            2 => result.status = ComputerUseToolStatus::Rejected,
            3 => result.value["delivery"]["post_dispatch_validated"] = json!(false),
            4 => result.value["delivery"]["inserted_events"] = json!(1),
            5 => result.value["target"]["window_handle"] = json!(43),
            6 => result.value["target"]["process_id"] = json!(99),
            7 => result.value["native_instance"]["window_thread_id"] = json!(19),
            8 => result.value["delivery"]["operation"] = json!("text"),
            9 => result.value["delivery"]["delivery_completed"] = Value::Null,
            10 => result.value["route"] = Value::Null,
            11 => result.value["success"] = json!(false),
            12 => result.degraded = true,
            _ => {}
        }
        let output = events(
            action.clone(),
            epochs.0,
            epochs.1,
            (failure != 13).then_some(result),
        );
        let BuddyEvent::Interaction { phase, .. } = &output[1] else {
            panic!("expected terminal event");
        };
        assert_eq!(
            *phase,
            if failure <= 1 {
                InteractionPhase::End
            } else {
                InteractionPhase::Cancel
            }
        );
        if matches!(failure, 0 | 1 | 2 | 4) {
            println!("anonymous {}", serde_json::to_string(&output).unwrap());
        }
        for event in &output {
            let BuddyEvent::Interaction {
                target,
                kind: InteractionKind::Type { text_len: 0 },
                ..
            } = event
            else {
                panic!("expected anonymous key feedback");
            };
            assert_eq!(target.anchor, None);
        }
    }
}

#[rstest]
fn excludes_edits_secrets_paste_held_keys_and_arbitrary_names() {
    for intent in ["ordinary_edit", "navigate", "password", "unknown"] {
        assert!(FeedbackIntent::authorized(&raw("keypress", intent)).is_none());
    }
    for name in [
        "type",
        "type_chars",
        "set_value",
        "set_text",
        "key_sequence",
        "paste",
    ] {
        assert!(FeedbackIntent::authorized(&raw(name, "tool_shortcut")).is_none());
    }
    for field in ["secret_handle", "text", "element_token", "input_backend_id"] {
        let mut payload = serde_json::to_value(raw("keypress", "tool_shortcut")).unwrap();
        payload[field] = json!("synthetic-private-value");
        assert!(FeedbackIntent::authorized(&serde_json::from_value(payload).unwrap()).is_none());
    }
    let mut held = raw("keypress", "tool_shortcut");
    held.duration_ms = Some(100);
    assert!(FeedbackIntent::authorized(&held).is_none());
    for keys in [
        vec!["ctrl", "v"],
        vec!["shift", "insert"],
        vec!["private-key"],
        vec!["S", "W"],
    ] {
        let mut action = raw("keyboard_shortcut", "tool_shortcut");
        action.keys = keys.into_iter().map(str::to_owned).collect();
        let output = events(action, 1, 1, Some(receipt("keypress", 2)));
        let wire = serde_json::to_string(&output).unwrap();
        assert!(!wire.contains("delivered.") && !wire.contains("private-key"));
    }
}
