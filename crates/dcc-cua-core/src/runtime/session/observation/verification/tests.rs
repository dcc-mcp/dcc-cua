use super::*;
use rstest::rstest;

fn target() -> WindowTarget {
    WindowTarget {
        pid: 42,
        window_id: 77,
        title: "test".into(),
        app_name: "fixture".into(),
        bounds: [120, 80, 600, 400],
        is_on_screen: true,
        is_minimized: false,
        z_index: None,
        is_foreground: false,
    }
}

#[rstest]
fn exact_window_predicates_need_consecutive_observations() {
    let predicates = parse_predicates(json!([
        {"window":{"exists":true}},
        {"window":{"bounds":{"x":120,"y":80,"width":600,"height":400}}}
    ]))
    .unwrap();
    let read = |target| evaluate_predicates(&predicates, &sample(target, None));
    let mut count = Stability::default();
    let current = target();
    let mut moved = target();
    moved.bounds[0] += 16;
    let matched = read(&current);
    assert_eq!(aggregate_status(&matched), VerificationStatus::Satisfied);
    assert!(!count.observe(&matched, 2));
    assert!(!count.observe(&read(&moved), 2));
    assert!(!count.observe(&matched, 2));
    assert!(count.observe(&matched, 2));
    let result = count.finish(matched, true, 300);
    assert_eq!(result["structuredContent"]["status"], "satisfied");
    assert_eq!(result["structuredContent"]["samples"], 4);
    assert_eq!(result["structuredContent"]["stable"], true);
}

#[rstest]
fn expired_stability_window_never_confirms_a_single_sample() {
    let predicates = parse_predicates(json!([{"window":{"exists":true}}])).unwrap();
    let matched = evaluate_predicates(&predicates, &sample(&target(), None));
    let mut count = Stability::default();
    assert!(!count.observe(&matched, 2));
    let result = count.finish(matched, false, 30);
    assert_eq!(result["structuredContent"]["status"], "unknown");
    assert_eq!(
        result["structuredContent"]["predicates"][0]["unknown_reason"],
        "stability_unproven"
    );
}

#[rstest]
fn element_checks_refuse_ambiguous_degraded_and_web_evidence() {
    let predicates = parse_predicates(json!([{"element":{
        "selector":{"role":"button","label_contains":"Run"}, "enabled":true
    }}]))
    .unwrap();
    let row = json!({"role":"AXButton","label":"Run command","enabled":true});
    let check = |tree| {
        aggregate_status(&evaluate_predicates(
            &predicates,
            &sample(&target(), Some(&tree)),
        ))
    };
    assert_eq!(
        check(json!({"elements":[row]})),
        VerificationStatus::Satisfied
    );
    assert_eq!(
        check(json!({"elements":[row,row]})),
        VerificationStatus::Unknown
    );
    assert_eq!(
        check(json!({"elements":[row],"degraded":true})),
        VerificationStatus::Unknown
    );
    let mut web = row;
    web["in_web_content"] = json!(true);
    assert_eq!(
        check(json!({"elements":[web]})),
        VerificationStatus::Unknown
    );
}

#[rstest]
#[case(json!([{"element":{"selector":{"role":"button"},"exists":false}}]))]
#[case(json!([{"window":{"exists":true,"unexpected":true}}]))]
#[case(json!([{"element":{"selector":{"label_contains":" "}}}]))]
fn invalid_predicates_never_dispatch(#[case] predicates: Value) {
    assert_eq!(
        parse_predicates(predicates).unwrap_err().code,
        ComputerUseErrorCode::InvalidAction
    );
}
