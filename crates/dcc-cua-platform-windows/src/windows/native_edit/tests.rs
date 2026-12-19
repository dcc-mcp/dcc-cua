use super::*;
use rstest::rstest;

fn fixture() -> (UiaTarget, ElementFence, UiaAction) {
    let target = UiaTarget {
        process_id: 18,
        window_handle: 21,
    };
    let fence = ElementFence {
        control_id: "uia:42.55".into(),
        identity: "42.55".into(),
        is_password: false,
        name: String::new(),
        automation_id: "test".into(),
        class_name: "Edit".into(),
        policy_tier: "task_grant".into(),
        policy_category: "ordinary".into(),
        process_id: 18,
        native_window_handle: 55,
    };
    let action = UiaAction {
        action: "set_text".into(),
        delivery_mode: Some("background".into()),
        text: Some("fixture".into()),
        ..Default::default()
    };
    (target, fence, action)
}

#[rstest]
fn eligibility_is_limited_to_stable_ordinary_native_edits() {
    let (target, fence, action) = fixture();
    assert!(eligible(target, &fence, &action));
    for invalid in [
        ElementFence {
            is_password: true,
            ..fence.clone()
        },
        ElementFence {
            process_id: 19,
            ..fence.clone()
        },
        ElementFence {
            class_name: "Pane".into(),
            ..fence.clone()
        },
        ElementFence {
            policy_category: "credential".into(),
            ..fence.clone()
        },
        ElementFence {
            policy_tier: "action_confirmation".into(),
            ..fence.clone()
        },
        ElementFence {
            native_window_handle: 0,
            ..fence.clone()
        },
        ElementFence {
            identity: "42.56".into(),
            ..fence.clone()
        },
        ElementFence {
            control_id: "uia:path:0".into(),
            ..fence.clone()
        },
    ] {
        assert!(!eligible(target, &invalid, &action));
    }
    for invalid in [
        UiaAction {
            delivery_mode: Some("foreground".into()),
            ..action.clone()
        },
        UiaAction {
            text: None,
            ..action.clone()
        },
        UiaAction {
            text: Some("a\0b".into()),
            ..action.clone()
        },
        UiaAction {
            action: "click".into(),
            ..action.clone()
        },
        UiaAction {
            expected_file_path: Some("file".into()),
            ..action.clone()
        },
        UiaAction {
            expected_filter: Some("filter".into()),
            ..action
        },
    ] {
        assert!(!eligible(target, &fence, &invalid));
    }
}

#[rstest]
fn proof_and_late_interruption_are_checked_before_native_dispatch() {
    let (target, fence, _) = fixture();
    let proof = json!({"route":"native_edit","ok":true,"pid":18,"handle":55});
    for key in ["route", "ok", "pid", "handle"] {
        let mut changed = proof.clone();
        changed[key] = Value::Null;
        let result = dispatch(target, &fence, "", &changed, || panic!("proof mismatch"));
        assert!(matches!(result, Err(UiaError::StaleSnapshot(_))));
    }
    let result = dispatch(target, &fence, "fixture", &proof, || {
        Err(UiaError::UserInterrupted)
    });
    assert!(matches!(result, Err(UiaError::UserInterrupted)));
}
