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
