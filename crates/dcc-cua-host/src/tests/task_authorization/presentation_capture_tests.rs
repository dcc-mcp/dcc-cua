use super::*;
use rstest::rstest;

#[rstest]
#[tokio::test]
async fn revoked_presentation_capture_discards_evidence_before_publication() {
    let (issuer, authority, lease) = observation_only_lease().await;
    let driver = ComputerUseDriver::create().unwrap();
    let mut host = cached_host_session(&driver);
    host.task_authorization_host = Some(authority);
    host.task_authorization = Some(lease.clone());
    let started = interrupt_generation();
    request_handler::revalidate_presentation_frame(&mut host, started)
        .await
        .unwrap();
    assert!(host.latest_observation_id.is_some());
    assert!(host.latest_shared_image.is_some());
    issuer.revoke(&lease.authorization_id).unwrap();
    let error = request_handler::revalidate_presentation_frame(&mut host, started)
        .await
        .unwrap_err();
    assert!(matches!(
        error,
        HostError::CodedProtocol {
            code: HostProtocolErrorCode::TaskAuthorizationRevoked,
            ..
        }
    ));
    assert!(host.latest_observation_id.is_none());
    assert!(host.latest_accessibility_root.is_none());
    assert!(host.latest_shared_image.is_none());
}

#[rstest]
#[tokio::test]
async fn presentation_capture_detects_a_stop_during_composition() {
    let driver = ComputerUseDriver::create().unwrap();
    let mut host = cached_host_session(&driver);
    let previous = interrupt_generation().wrapping_sub(1);
    let error = request_handler::revalidate_presentation_frame(&mut host, previous)
        .await
        .unwrap_err();
    assert!(matches!(error, HostError::ComputerUse(ref cause)
        if cause.code == ComputerUseErrorCode::UserInterrupted));
    assert!(host.latest_shared_image.is_none());
    assert!(host.latest_observation_id.is_none());
}

use crate::request_handler::capture_popup::{CaptureRequest, CapturedSnapshot, SnapshotSource};
use tokio::sync::oneshot;

struct PausedCapture {
    started: oneshot::Sender<()>,
    resume: oneshot::Receiver<()>,
}

impl SnapshotSource for PausedCapture {
    async fn capture(self, request: CaptureRequest<'_>) -> Result<CapturedSnapshot, HostError> {
        use base64::Engine as _;
        assert_eq!(request.session_id, "session-1");
        self.started.send(()).unwrap();
        self.resume.await.unwrap();
        let data = base64::engine::general_purpose::STANDARD
            .decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=").unwrap();
        Ok((
            ComputerUseScreenshot {
                data,
                accessibility: json!({"elements":[]}),
                observation: dcc_cua_core::ComputerUseObservation {
                    observation_id: "fresh-frame".into(),
                    window_handle: 77,
                    process_id: 42,
                    window_title: "Test DCC".into(),
                    width: 1,
                    height: 1,
                    source_rect: [0, 0, 1, 1],
                    capture_backend: "fixture".into(),
                    capture_provenance: json!({"window_dpi":96,"capture_generation":1}),
                    session_id: request.session_id.into(),
                },
            },
            Vec::new(),
            Value::Null,
        ))
    }
}

#[rstest]
#[case(false)]
#[case(true)]
#[tokio::test]
async fn presentation_capture_publication_obeys_revocation_during_snapshot(#[case] revoke: bool) {
    let (issuer, authority, lease) = observation_only_lease().await;
    let (driver, _) = observation_only_test_driver();
    let mut host = cached_host_session(&driver);
    host.capability = lease.window_capability.clone();
    host.task_authorization_host = Some(authority);
    host.task_authorization = Some(lease.clone());
    let mut sessions = ConnectionSessions {
        connection_id: "connection-test".into(),
        ..Default::default()
    };
    sessions.windows.insert("session-1".into(), host);
    let request = Request::Snapshot {
        session_id: "session-1".into(),
        task_grant_id: "grant-1".into(),
        window_capability: lease.window_capability.clone(),
        max_nodes: 10,
        max_depth: 3,
        activate_before: false,
        capture_diagnostics: false,
        native_capture_popup_window_handles: vec![],
        capture_mode: None,
        widget: None,
        capture_timeout_ms: None,
        scoped_frame: Some(dcc_cua_core::ScopedFrameSnapshotRequest {
            purpose: dcc_cua_core::ScopedFramePurpose::Presentation,
            authorization: None,
            guide_layer: None,
            private_control_rects: vec![],
            revoked: false,
        }),
    };
    let (started, captured) = oneshot::channel();
    let (resume, wait) = oneshot::channel();
    let run = async {
        request_handler::handle_request_inner(
            &driver,
            &HostSecurityServices::default(),
            &mut sessions,
            request_handler::SnapshotIo {
                transport: &mut Some(SnapshotTransport::BinaryFrame),
                source: PausedCapture {
                    started,
                    resume: wait,
                },
            },
            &mut None,
            &CancellationRegistry::default(),
            request,
        )
        .await
    };
    let checkpoint = async {
        captured
            .await
            .expect("request reached capture after admission");
        if revoke {
            issuer.revoke(&lease.authorization_id).unwrap();
        }
        resume.send(()).unwrap();
    };
    let (result, ()) = tokio::join!(run, checkpoint);
    let host = &sessions.windows["session-1"];
    if revoke {
        assert!(
            matches!(
                result,
                Err(HostError::CodedProtocol {
                    code: HostProtocolErrorCode::TaskAuthorizationRevoked,
                    ..
                })
            ),
            "{result:?}"
        );
        assert!(host.latest_observation_id.is_none());
        assert!(host.latest_shared_image.is_none());
        assert!(host.latest_accessibility_root.is_none());
    } else {
        let (response, image) = result.unwrap();
        assert_eq!(response["observation_id"], "fresh-frame");
        assert!(image.is_some_and(|bytes| !bytes.is_empty()));
    }
}
