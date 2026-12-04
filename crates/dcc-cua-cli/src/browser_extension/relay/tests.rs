use super::*;
use rstest::rstest;
use std::future::Future;

#[rstest]
#[tokio::test]
async fn cancelled_provider_poll_unregisters_on_a_fresh_verified_connection() {
    use crate::connection_diagnostics::{ConnectionDiagnostics, RuntimeBuildIdentity};
    let root = tempfile::tempdir().unwrap();
    let diagnostics = ConnectionDiagnostics::new(
        RuntimeBuildIdentity {
            runtime_version: env!("CARGO_PKG_VERSION").into(),
            source_revision: None,
            source_dirty: None,
            build_profile: None,
            target: None,
        },
        Some(root.path().to_owned()),
    );
    let record = diagnostics.snapshot();
    let listener = crate::extension_transport::ProviderListener::start(
        dcc_cua_core::ComputerUseDriver::create().unwrap(),
        &record.connection_id,
        "cleanup-test",
        &dcc_cua_host::TrustedTaskAuthorizationTarget::ExactWindow {
            process_id: 42,
            window_handle: 77,
        },
    )
    .await
    .unwrap();
    let mut client = crate::extension_transport::connect(&record).await.unwrap();
    let registered = client.request("register_browser_extension", json!({
        "hello":{"schema":"dcc-cua.browser-extension.v1","type":"hello","protocol":{"min":1,"max":1},
            "extension":{"id":"cleanup-extension","version":"0.3.1"},"capabilities":["explicit_tab_pairing_v1"],
            "pairing":{"session_nonce":"cleanup-pair","tab_id":7,"window_id":9,"origin":"https://example.com","document_id":"doc-1"}},
        "invocation_origin":"chrome-extension://cleanup-extension/", "browser_process_id":42,"browser_window_handle":77
    })).await.unwrap().value;
    let provider = registered["provider_id"].as_str().unwrap();
    let secret = registered["provider_secret"].as_str().unwrap();
    let poll = json!({"provider_id":provider,"provider_secret":secret,"timeout_ms":1000});
    {
        let request = client.request("browser_extension_next", poll);
        tokio::pin!(request);
        std::future::poll_fn(|context| {
            assert!(request.as_mut().poll(context).is_pending());
            std::task::Poll::Ready(())
        })
        .await;
        // Drop a request that has actually begun, rather than depending on a
        // scheduling delay to cancel before its one-second poll completes.
    }
    let old_error = client
        .request(
            "unregister_browser_extension",
            json!({"provider_id":provider,"provider_secret":secret}),
        )
        .await
        .unwrap_err();
    assert!(old_error.to_string().contains("unusable"));
    unregister(
        &RelayTarget::TaskEndpoint(Box::new(record.clone())),
        provider,
        secret,
    )
    .await
    .unwrap();
    let mut fresh = crate::extension_transport::connect(&record).await.unwrap();
    let removed = fresh
        .request(
            "browser_extension_next",
            json!({"provider_id":provider,"provider_secret":secret,"timeout_ms":0}),
        )
        .await;
    assert!(
        removed.is_err(),
        "cancelled poll must not leave its provider registered"
    );
    drop(listener);
}

#[rstest]
#[tokio::test]
async fn paired_native_stream_round_trips_only_its_first_task_owner() {
    let (mut output, mut browser) = tokio::io::duplex(8192);
    let (response_tx, mut responses) = mpsc::channel(1);
    let (reply, returned) = oneshot::channel();
    let browser_reply = async {
        let command = read_native_message(&mut browser).await.unwrap();
        assert_eq!(command["request_id"], "request-1");
        response_tx
            .send(Some(
                json!({"request_id":"request-1","ok":true,"result":{"snapshot_id":"fresh"}}),
            ))
            .await
            .unwrap();
    };
    let mut owner = None;
    let result = dispatch(
        Command {
            deadline: u64::MAX,
            owner: "connection-one:task-one".into(),
            body: json!({"request_id":"request-1","method":"snapshot"}),
            reply,
        },
        &mut owner,
        &mut output,
        &mut responses,
    );
    let (result, _) = tokio::join!(result, browser_reply);
    result.unwrap();
    assert_eq!(returned.await.unwrap()["result"]["snapshot_id"], "fresh");
    for other in ["connection-two:task-one", "connection-one:task-two"] {
        let (reply, returned) = oneshot::channel();
        dispatch(
            Command {
                deadline: u64::MAX,
                owner: other.into(),
                body: json!({"request_id":"forbidden"}),
                reply,
            },
            &mut owner,
            &mut output,
            &mut responses,
        )
        .await
        .unwrap();
        assert_eq!(returned.await.unwrap()["error"]["code"], "pairing_owned");
    }
    assert!(
        tokio::time::timeout(Duration::from_millis(20), read_native_message(&mut browser))
            .await
            .is_err()
    );
}

#[rstest]
#[tokio::test]
async fn native_disconnect_never_reassigns_the_pairing() {
    let (mut output, _browser) = tokio::io::duplex(8192);
    let (tx, mut responses) = mpsc::channel(1);
    tx.send(None).await.unwrap();
    let (reply, _returned) = oneshot::channel();
    let mut owner = None;
    assert!(
        dispatch(
            Command {
                deadline: u64::MAX,
                owner: "connection:task".into(),
                body: json!({"request_id":"uncertain"}),
                reply
            },
            &mut owner,
            &mut output,
            &mut responses
        )
        .await
        .is_err()
    );
    assert_eq!(owner.as_deref(), Some("connection:task"));
}

#[rstest]
#[tokio::test]
async fn expired_native_command_is_neither_claimed_nor_dispatched() {
    let (mut output, mut browser) = tokio::io::duplex(8192);
    let (_tx, mut responses) = mpsc::channel(1);
    let (reply, returned) = oneshot::channel();
    let mut owner = None;
    dispatch(
        Command {
            owner: "expired-task".into(),
            deadline: 0,
            body: json!({"request_id":"expired"}),
            reply,
        },
        &mut owner,
        &mut output,
        &mut responses,
    )
    .await
    .unwrap();
    assert_eq!(returned.await.unwrap()["error"]["code"], "command_expired");
    assert!(owner.is_none());
    assert!(
        tokio::time::timeout(Duration::from_millis(20), read_native_message(&mut browser))
            .await
            .is_err()
    );
}

#[rstest]
fn native_window_binding_requires_one_foreground_window_of_the_parent() {
    let row = json!({"pid":42,"window_id":77,"is_foreground":true});
    assert_eq!(
        super::super::paired_native_window(std::slice::from_ref(&row), 42).unwrap(),
        77
    );
    assert!(super::super::paired_native_window(std::slice::from_ref(&row), 43).is_err());
    assert!(super::super::paired_native_window(&[row.clone(), row], 42).is_err());
    assert!(
        super::super::paired_native_window(
            &[json!({"pid":42,"window_id":77,"is_foreground":false})],
            42
        )
        .is_err()
    );
}

#[rstest]
#[tokio::test]
async fn blocked_native_write_obeys_the_command_deadline_without_retry() {
    let (mut output, _browser) = tokio::io::duplex(1);
    let (_tx, mut responses) = mpsc::channel(1);
    let (reply, _returned) = oneshot::channel();
    let mut owner = None;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    let error = dispatch(
        Command {
            owner: "task".into(),
            deadline: now + 20,
            body: json!({"request_id":"blocked"}),
            reply,
        },
        &mut owner,
        &mut output,
        &mut responses,
    )
    .await
    .unwrap_err();
    assert!(error.to_string().contains("unknown"));
    assert_eq!(owner.as_deref(), Some("task"));
}

#[rstest]
#[tokio::test]
async fn set_input_files_streams_bounded_chunks_under_1mib_and_strips_internal_paths() {
    let dir = tempfile::tempdir().unwrap();
    let payload: Vec<u8> = (0..(UPLOAD_CHUNK_RAW_BYTES + 1024))
        .map(|i| (i % 251) as u8)
        .collect();
    let expected_sha256 = format!("{:x}", Sha256::digest(&payload));
    let file_path = dir.path().join("multi_chunk.mp4");
    std::fs::write(&file_path, &payload).unwrap();

    let (mut output, mut browser) = tokio::io::duplex(2 * 1024 * 1024);
    let (response_tx, mut responses) = mpsc::channel(4);
    let (reply, returned) = oneshot::channel();
    let expected_len = payload.len();
    let expected_sha_clone = expected_sha256.clone();

    let browser_side = async move {
        let mut reassembled = Vec::new();
        for chunk_index in 0..2 {
            let msg = read_native_message(&mut browser).await.unwrap();
            let serialized_len = serde_json::to_vec(&msg).unwrap().len();
            assert!(
                serialized_len < 1_048_576,
                "native chunk frame exceeded Chrome's 1 MiB limit: {serialized_len}"
            );
            assert_eq!(msg["method"], "upload_chunk");
            assert_eq!(msg["file_index"], 0);
            assert_eq!(msg["chunk_index"], chunk_index);
            assert_eq!(msg["total_chunks"], 2);
            let chunk_bytes = base64::engine::general_purpose::STANDARD
                .decode(msg["data_base64"].as_str().unwrap())
                .unwrap();
            reassembled.extend_from_slice(&chunk_bytes);
            response_tx
                .send(Some(json!({
                    "schema": "dcc-cua.browser-extension.v1",
                    "type": "response",
                    "request_id": msg["request_id"],
                    "ok": true,
                    "result": {"staged_bytes": chunk_bytes.len()}
                })))
                .await
                .unwrap();
        }
        assert_eq!(reassembled.len(), expected_len);
        assert_eq!(
            format!("{:x}", Sha256::digest(&reassembled)),
            expected_sha_clone
        );

        let commit = read_native_message(&mut browser).await.unwrap();
        assert_eq!(commit["method"], "set_input_files");
        assert!(commit.get("_dcc_upload_files").is_none());
        assert_eq!(commit["files"][0]["name"], "multi_chunk.mp4");
        response_tx
            .send(Some(json!({
                "schema": "dcc-cua.browser-extension.v1",
                "type": "response",
                "request_id": commit["request_id"],
                "ok": true,
                "result": {
                    "action_attempted": true,
                    "dom_event_dispatched": true,
                    "physical_input_sent": false,
                    "file_count": 1,
                    "total_bytes": expected_len,
                    "effect": "unverified",
                    "fresh_observation_required": true
                }
            })))
            .await
            .unwrap();
    };

    let mut owner = None;
    let body = json!({
        "schema": "dcc-cua.browser-extension.v1",
        "request_id": "upload-req-1",
        "method": "set_input_files",
        "session_nonce": "nonce-1",
        "tab_id": 7,
        "snapshot_id": "snap-1",
        "ref": "p1:1",
        "upload_id": "upload-uuid-1",
        "files": [{
            "name": "multi_chunk.mp4",
            "mime_type": "video/mp4",
            "size": payload.len(),
            "sha256": expected_sha256
        }],
        "_dcc_upload_files": [{
            "path": file_path.to_string_lossy(),
            "name": "multi_chunk.mp4",
            "mime_type": "video/mp4",
            "size": payload.len(),
            "sha256": expected_sha256
        }]
    });
    let dispatch_future = dispatch(
        Command {
            owner: "connection:task".into(),
            deadline: u64::MAX,
            body,
            reply,
        },
        &mut owner,
        &mut output,
        &mut responses,
    );
    let (res, _) = tokio::join!(dispatch_future, browser_side);
    res.unwrap();
    let final_resp = returned.await.unwrap();
    assert_eq!(final_resp["ok"], true);
    assert_eq!(final_resp["result"]["file_count"], 1);
}

#[rstest]
#[tokio::test]
async fn set_input_files_aborts_before_commit_when_file_digest_changes_on_disk() {
    let dir = tempfile::tempdir().unwrap();
    let file_path = dir.path().join("tampered.mp4");
    std::fs::write(&file_path, b"mutated-bytes!").unwrap();

    let (mut output, mut browser) = tokio::io::duplex(65536);
    let (response_tx, mut responses) = mpsc::channel(4);
    let (reply, returned) = oneshot::channel();

    let browser_side = async move {
        let chunk = read_native_message(&mut browser).await.unwrap();
        assert_eq!(chunk["method"], "upload_chunk");
        response_tx
            .send(Some(json!({
                "schema": "dcc-cua.browser-extension.v1",
                "type": "response",
                "request_id": chunk["request_id"],
                "ok": true,
                "result": {"staged_bytes": 14}
            })))
            .await
            .unwrap();
        // No commit message may ever be sent after digest mismatch.
        assert!(
            tokio::time::timeout(Duration::from_millis(50), read_native_message(&mut browser))
                .await
                .is_err()
        );
    };

    let mut owner = None;
    let body = json!({
        "schema": "dcc-cua.browser-extension.v1",
        "request_id": "upload-tamper-1",
        "method": "set_input_files",
        "session_nonce": "nonce-1",
        "tab_id": 7,
        "snapshot_id": "snap-1",
        "ref": "p1:1",
        "upload_id": "upload-tamper-uuid",
        "files": [{
            "name": "tampered.mp4",
            "mime_type": "video/mp4",
            "size": 14,
            "sha256": "0000000000000000000000000000000000000000000000000000000000000000"
        }],
        "_dcc_upload_files": [{
            "path": file_path.to_string_lossy(),
            "name": "tampered.mp4",
            "mime_type": "video/mp4",
            "size": 14,
            "sha256": "0000000000000000000000000000000000000000000000000000000000000000"
        }]
    });
    let dispatch_future = dispatch(
        Command {
            owner: "connection:task".into(),
            deadline: u64::MAX,
            body,
            reply,
        },
        &mut owner,
        &mut output,
        &mut responses,
    );
    let (res, _) = tokio::join!(dispatch_future, browser_side);
    res.unwrap();
    let final_resp = returned.await.unwrap();
    assert_eq!(final_resp["ok"], false);
    assert_eq!(final_resp["error"]["code"], "upload_digest_mismatch");
}
