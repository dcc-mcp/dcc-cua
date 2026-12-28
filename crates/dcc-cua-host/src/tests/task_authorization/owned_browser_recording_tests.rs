use super::*;
use rstest::rstest;

#[rstest]
fn owned_browser_semantic_recording_enforces_grant_and_runtime_boundaries() {
    let directory = std::env::temp_dir().join(format!(
        "dcc-cua-owned-browser-rec-{}",
        uuid::Uuid::new_v4()
    ));
    std::fs::create_dir(&directory).unwrap();
    #[cfg(not(windows))]
    let directory = std::fs::canonicalize(&directory)
        .expect("canonicalize pre-created owned-browser recording fixture directory");
    let output = directory.to_str().unwrap().to_owned();
    let outside = directory.join("outside").to_str().unwrap().to_owned();

    let base_lease =
        |owned_browser: bool,
         recording_output_dir: Option<String>,
         allowed_host_methods: Vec<String>| TrustedTaskAuthorizationLease {
            connection_id: "connection-test".into(),
            authorization_id: "auth-1".into(),
            session_id: "session-1".into(),
            task_grant_id: "grant-1".into(),
            application_label: "owned browser".into(),
            window_capability: "cap-1".into(),
            target_process_id: 42,
            target_window_handle: 77,
            allowed_host_methods,
            allowed_actions: Vec::new(),
            allowed_browser_origins: Vec::new(),
            browser_scope: None,
            owned_browser,
            recording_output_dir,
            recording_audio_grant: None,
            capture_preparation: None,
            issued_at_unix_ms: 1,
            expires_at_unix_ms: 2,
            request_digest: "digest".into(),
        };

    let make_grant = |owned_browser_launch: bool,
                      allow_recording: bool,
                      recording_output_dir: Option<&str>,
                      showcase_output_dir: Option<&str>|
     -> TaskGrant {
        let mut value = json!({
            "task_grant_id": "grant-1",
            "application_label": "owned browser",
            "observation_mode": "semantic",
            "allow_recording": allow_recording,
            "recording_output_dir": recording_output_dir,
            "showcase_output_dir": showcase_output_dir,
        });
        if owned_browser_launch {
            value["owned_browser_launch"] =
                json!({"browser": "chromium", "profile": "isolated_new"});
        } else {
            value["process_id"] = json!(42);
            value["window_handle"] = json!(77);
        }
        serde_json::from_value(value).unwrap()
    };

    let recording_methods = vec![
        "browser_snapshot".into(),
        "recording_start".into(),
        "recording_state".into(),
        "recording_stop".into(),
    ];

    // Ordinary owned-browser semantic task WITHOUT recording must remain allowed.
    let plain_lease = base_lease(true, None, vec!["browser_snapshot".into()]);
    let plain_grant = make_grant(true, false, None, None);
    crate::task_authorization_scope::validate_grant_against_task_authorization(
        &plain_grant,
        &plain_lease,
    )
    .expect("owned-browser semantic task without recording should succeed");

    // Owned-browser semantic task WITH recording requires explicit permission,
    // matching immutable output directory, and full lifecycle methods.
    let rec_lease = base_lease(true, Some(output.clone()), recording_methods.clone());
    let rec_grant = make_grant(true, true, Some(&output), None);
    crate::task_authorization_scope::validate_grant_against_task_authorization(
        &rec_grant, &rec_lease,
    )
    .expect("authorized owned-browser semantic recording should succeed");

    // Caller omitting owned_browser_launch with self-selected PID/HWND must be rejected.
    assert!(
        crate::task_authorization_scope::validate_grant_against_task_authorization(
            &make_grant(false, true, Some(&output), None),
            &rec_lease,
        )
        .is_err()
    );
    // Automatic showcase_output_dir cannot bypass the authorized recording directory.
    assert!(
        crate::task_authorization_scope::validate_grant_against_task_authorization(
            &make_grant(true, true, Some(&output), Some(&outside)),
            &rec_lease,
        )
        .is_err()
    );
    assert!(
        crate::task_authorization_scope::validate_grant_against_task_authorization(
            &make_grant(true, true, Some(&output), Some(&output)),
            &rec_lease,
        )
        .is_err()
    );
    assert!(
        crate::task_authorization_scope::validate_grant_against_task_authorization(
            &make_grant(true, false, Some(&output), None),
            &rec_lease,
        )
        .is_err()
    );
    assert!(
        crate::task_authorization_scope::validate_grant_against_task_authorization(
            &make_grant(true, true, Some(&outside), None),
            &rec_lease,
        )
        .is_err()
    );
    assert!(
        crate::task_authorization_scope::validate_grant_against_task_authorization(
            &make_grant(true, true, None, None),
            &base_lease(true, None, recording_methods.clone()),
        )
        .is_err()
    );
    assert!(
        crate::task_authorization_scope::validate_grant_against_task_authorization(
            &rec_grant,
            &base_lease(
                true,
                Some(output.clone()),
                vec!["recording_start".into(), "recording_stop".into()],
            ),
        )
        .is_err()
    );

    // Non-owned-browser semantic recording remains denied.
    assert!(
        crate::task_authorization_scope::validate_grant_against_task_authorization(
            &make_grant(false, true, Some(&output), None),
            &base_lease(false, Some(output.clone()), recording_methods),
        )
        .is_err()
    );

    // Runtime RecordingStart enforcement must apply to owned-browser semantic sessions.
    let channel = ObservationOnlyTestChannel::default();
    let driver = ComputerUseDriver::from_test_remote_channel(Arc::new(channel)).unwrap();
    let mut host = cached_host_session(&driver);
    host.observation_mode = TaskObservationMode::Semantic;
    host.capability = "cap-1".into();
    host.allow_recording = true;
    host.task_authorization = Some(rec_lease);
    let mut sessions = ConnectionSessions {
        connection_id: "connection-test".into(),
        ..ConnectionSessions::default()
    };
    sessions.windows.insert("session-1".into(), host);

    let start_request = |req_body: serde_json::Value| -> Request {
        serde_json::from_value(json!({
            "method": "recording_start",
            "params": {
                "session_id": "session-1",
                "task_grant_id": "grant-1",
                "window_capability": "cap-1",
                "request": req_body,
            }
        }))
        .unwrap()
    };

    let valid_start = start_request(json!({"record_video": true, "output_dir": output}));
    crate::task_authorization_scope::enforce_task_authorized_method(&mut sessions, &valid_start)
        .expect("valid owned-browser semantic recording_start should pass");

    for invalid_body in [
        json!({"record_video": true, "output_dir": outside}),
        json!({"record_video": false, "output_dir": output}),
        json!({
            "record_video": true,
            "output_dir": output,
            "recording_audio": "target_process_tree"
        }),
    ] {
        let req = start_request(invalid_body);
        assert!(
            crate::task_authorization_scope::enforce_task_authorized_method(&mut sessions, &req)
                .is_err()
        );
    }

    sessions
        .windows
        .get_mut("session-1")
        .unwrap()
        .allow_recording = false;
    assert!(
        crate::task_authorization_scope::enforce_task_authorized_method(
            &mut sessions,
            &valid_start
        )
        .is_err()
    );

    // Deserializing a legacy lease without `owned_browser` defaults to false.
    let mut legacy_json = serde_json::to_value(&plain_lease).unwrap();
    legacy_json.as_object_mut().unwrap().remove("owned_browser");
    let legacy: TrustedTaskAuthorizationLease = serde_json::from_value(legacy_json).unwrap();
    assert!(!legacy.owned_browser);

    std::fs::remove_dir(directory).unwrap();
}
