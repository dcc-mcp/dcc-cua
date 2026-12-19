use rstest::rstest;
use super::*;

use super::*;
    const TARGET: UiaTarget = UiaTarget {
        process_id: 31,
        window_handle: 70,
    };
    fn ack() -> Response {
        Response {
            v: 1,
            id: "one".into(),
            pid: 31,
            hwnd: 70,
            ok: true,
            active: Some("computer".into()),
            revision: Some("rev2".into()),
            error: None,
        }
    }

    #[rstest]
    fn validates_reply_request_window_and_destination() {
        assert!(verify(ack(), TARGET, "one", Some(("computer", "rev1"))).is_ok());
        assert!(verify(ack(), TARGET, "two", None).is_err());
        assert!(verify(Response { hwnd: 71, ..ack() }, TARGET, "one", None).is_err());
        assert!(verify(Response { pid: 12, ..ack() }, TARGET, "one", None).is_err());
        assert!(verify(ack(), TARGET, "one", Some(("window", "rev1"))).is_err());
        assert!(
            verify(
                Response {
                    active: Some("debug".into()),
                    ..ack()
                },
                TARGET,
                "one",
                None
            )
            .is_err()
        );
        assert!(matches!(
            verify(
                Response {
                    ok: false,
                    error: Some("stale_revision".into()),
                    ..ack()
                },
                TARGET,
                "one",
                None
            ),
            Err(UiaError::StaleSnapshot(_))
        ));
    }

    #[rstest]
    fn only_closed_navigation_buttons_are_projected() {
        let (view, state) = controls(
            &Page {
                active: "appearance".into(),
                revision: "private-revision".into(),
            },
            TARGET,
        )
        .unwrap();
        assert_eq!(state.fences.len(), 7);
        assert_eq!(view["backend"], BACKEND);
        assert!(!view.to_string().contains("private-revision"));
        let entries = view["elements"].as_array().unwrap();
        assert_eq!(entries.iter().filter(|e| e["selected"] == true).count(), 1);
        for item in &entries[1..] {
            assert_eq!(item["role"], "Button");
            assert!(valid_tab(item["automation_id"].as_str().unwrap()));
            assert_eq!(item["policy_tier"], "task_grant");
        }
    }

