use super::*;

fn call() -> Value {
    json!({"method":"guide_target","params":{"session_id":"session-1","task_grant_id":"grant-1","window_capability":"cap","index":0}})
}

#[test]
fn guide_request_is_closed_and_interruptible() {
    let request: Request = serde_json::from_value(call()).unwrap();
    assert_eq!(
        request.window_method_scope(),
        Some(("session-1", "grant-1", "cap", "guide_target"))
    );
    assert!(is_interruptible_connection_request(&request));
    assert!(!is_parallel_request(&request));
    assert!(!TaskObservationMode::PixelsOnly.permits_method("guide_target"));
    for field in [
        "name",
        "role",
        "session",
        "x",
        "text",
        "activate_before",
        "capture_after",
        "observation_id",
    ] {
        let mut bad = call();
        bad["params"][field] = json!(1);
        assert!(serde_json::from_value::<Request>(bad).is_err());
    }
}

#[test]
fn guide_method_name_cannot_mint_a_scope() {
    let (issuer, _) = trusted_task_authorization_broker();
    let mut reg = browser_credential_registration(unix_time_millis() + 60_000);
    reg.allowed_host_methods = vec!["guide_target".into()];
    reg.allowed_browser_origins.clear();
    reg.allowed_actions.clear();
    assert!(issuer.register(reg.clone()).is_err());
    assert!(issuer.register_guide(reg.clone(), vec![]).is_err());
    reg.allowed_host_methods.push("snapshot".into());
    let targets = serde_json::from_value(json!([{"name":"fixture","roles":["button"]}])).unwrap();
    assert!(issuer.register_guide(reg, targets).is_err());
}

#[tokio::test]
async fn guide_denies_other_leases_and_unleased_sessions_without_dispatch() {
    let (_issuer, authority, lease) = observation_only_lease().await;
    let (driver, calls) = observation_only_test_driver();
    let mut host = cached_host_session(&driver);
    host.capability = lease.window_capability.clone();
    host.task_authorization_host = Some(authority);
    host.task_authorization = Some(lease.clone());
    let mut sessions = ConnectionSessions {
        connection_id: "connection-test".into(),
        ..Default::default()
    };
    sessions.windows.insert("session-1".into(), host);
    let mut request = call();
    request["params"]["window_capability"] = json!(lease.window_capability);
    for field in ["task_grant_id", "window_capability", "session_id"] {
        let mut bad = request.clone();
        bad["params"][field] = json!("wrong");
        assert!(
            task_authorization_scope::enforce_task_authorized_method(
                &mut sessions,
                &serde_json::from_value(bad).unwrap()
            )
            .is_err()
        );
    }
    for leased in [true, false] {
        if !leased {
            sessions
                .windows
                .get_mut("session-1")
                .unwrap()
                .task_authorization = None;
        }
        let error = handle_request(
            &driver,
            &mut sessions,
            &mut Some(SnapshotTransport::BinaryFrame),
            &mut None,
            &CancellationRegistry::default(),
            serde_json::from_value(request.clone()).unwrap(),
        )
        .await
        .unwrap_err();
        assert!(
            matches!(
                error,
                HostError::CodedProtocol {
                    code: HostProtocolErrorCode::TaskAuthorizationDenied,
                    ..
                }
            ),
            "{error:?}"
        );
    }
    assert_eq!(calls.load(std::sync::atomic::Ordering::Relaxed), 0);
}
