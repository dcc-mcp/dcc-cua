use super::*;

#[test]
fn navigation_hint_contains_only_a_rectangle_and_no_reference() {
    let hint = response(Match::Hint([-20, 55, 68, 25]));
    assert_eq!(
        hint,
        json!({"ok":true,"status":"hint_only","click_allowed":false,
        "coordinate_space":"physical_desktop_pixels","bounds":{"x":-20,"y":55,"width":68,"height":25}})
    );
}

#[tokio::test]
async fn guide_timeout_discards_late_geometry_and_refuses_more_workers() {
    let (release, wait) = std::sync::mpsc::channel();
    let (checked, result) = tokio::sync::oneshot::channel();
    let expired = bounded_query(Duration::from_millis(10), move |active| {
        let _ = wait.recv_timeout(Duration::from_secs(5));
        let _ = checked.send(active());
        Match::Unique([1, 2, 3, 4])
    })
    .await;
    assert_eq!(expired, Match::Unavailable);
    assert_eq!(
        bounded_query(Duration::from_secs(1), |_| Match::Missing).await,
        Match::Unavailable
    );
    release.send(()).unwrap();
    assert!(!result.await.unwrap());
}

#[test]
fn guide_publication_has_no_observation_or_control_identifiers() {
    assert_eq!(
        response(Match::Unique([-40, 20, 15, 9])),
        json!({
            "ok":true,"status":"unique","coordinate_space":"physical_desktop_pixels",
            "bounds":{"x":-40,"y":20,"width":15,"height":9}
        })
    );
    for (result, status) in [
        (Match::Ambiguous, "ambiguous"),
        (Match::Missing, "missing"),
        (Match::Unavailable, "unavailable"),
    ] {
        assert_eq!(response(result), json!({"ok":false,"status":status}));
    }
}
