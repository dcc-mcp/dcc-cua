use rstest::rstest;
use serde_json::json;
use tokio::io::AsyncReadExt;

use super::*;

#[rstest]
fn invalid_dispatch_context_is_a_per_request_parse_error() {
    let invalid = json!({"method":"open_session", "params":{"grant":{"agent_context":null}}});
    assert!(parse_jsonl_envelope(&invalid.to_string()).is_err());
    let (next, _) = parse_jsonl_envelope(r#"{"method":"ping","params":{}}"#).unwrap();
    assert_eq!(next.method, "ping");
}

#[rstest]
fn metrics_record_host_request_and_batch_latency() {
    let mut metrics = HostJsonlMetrics::default();
    metrics.record_request_latency(std::time::Duration::from_millis(7));
    metrics.record_request_latency(std::time::Duration::from_millis(11));
    metrics.record_batch_latency(std::time::Duration::from_millis(19));

    let report = metrics.report(HostJsonlRunStatus::Running, std::time::Duration::ZERO);
    assert_eq!(report.host_request_latency_samples_total, 2);
    assert_eq!(report.host_request_latency_ms_total, 18);
    assert_eq!(report.host_request_latency_ms_max, 11);
    assert_eq!(report.host_batch_latency_samples_total, 1);
    assert_eq!(report.host_batch_latency_ms_total, 19);
    assert_eq!(report.host_batch_latency_ms_max, 19);
}

#[rstest]
#[tokio::test]
async fn output_error_keeps_the_stream_available_for_the_next_response() {
    let image_response = HostResponse {
        value: json!({
            "request_id": "core-snapshot-1",
            "type": "desktop_session_snapshot",
            "session_id": "desktop-1",
            "image": {
                "encoding": "binary_frame",
                "length": 3,
                "mime_type": "image/png"
            }
        }),
        binary_attachment: Some(b"png".to_vec()),
    };
    let state_response = HostResponse {
        value: json!({
            "request_id": "core-state-2",
            "type": "desktop_session_state",
            "session_id": "desktop-1",
            "active": true
        }),
        binary_attachment: None,
    };
    let (mut reader, mut writer) = tokio::io::duplex(4096);
    let mut metrics = HostJsonlMetrics::default();

    write_measured_jsonl_response(
        &mut writer,
        image_response,
        None,
        0,
        &mut metrics,
        "desktop_session_snapshot",
        (HostJsonlResponseFormat::Host, ResponseProjection::Full),
    )
    .await
    .unwrap();
    write_measured_jsonl_response(
        &mut writer,
        state_response,
        None,
        1,
        &mut metrics,
        "get_desktop_session_state",
        (HostJsonlResponseFormat::Host, ResponseProjection::Full),
    )
    .await
    .unwrap();
    drop(writer);

    let mut output = String::new();
    reader.read_to_string(&mut output).await.unwrap();
    let responses = output
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
        .collect::<Vec<_>>();

    assert_eq!(responses.len(), 2);
    assert_eq!(responses[0]["request_id"], "core-snapshot-1");
    assert_eq!(responses[0]["code"], "output_error");
    assert_eq!(responses[1]["request_id"], "core-state-2");
    assert_eq!(responses[1]["type"], "desktop_session_state");
    assert_eq!(responses[1]["active"], true);
}

#[rstest]
#[case("snapshot", ResponseProjection::Full)]
#[case("execute_action", ResponseProjection::StructuredOnly)]
fn jsonl_projection_stays_out_of_native_params(
    #[case] method: &str,
    #[case] expected: ResponseProjection,
) {
    let mut envelope = json!({"method": method, "params": {"session_id":"s"}});
    if expected == ResponseProjection::StructuredOnly {
        envelope["response_projection"] = json!("structured_only");
    }
    let (request, projection) = parse_jsonl_envelope(&envelope.to_string()).unwrap();
    assert_eq!(projection, expected);
    assert_eq!(request.params, envelope["params"]);
}

#[rstest]
#[case(json!({"method":"snapshot","response_projection":null}))]
#[case(json!({"method":"snapshot","response_projection":"skip_validation"}))]
#[case(json!({"method":"ping","response_projection":"full"}))]
#[case(json!({"method":"execute_action","params":{"response_projection":"structured_only"}}))]
fn jsonl_rejects_invalid_projection_before_dispatch(#[case] envelope: serde_json::Value) {
    assert!(parse_jsonl_envelope(&envelope.to_string()).is_err());
}

#[rstest]
#[case(HostJsonlResponseFormat::Host)]
#[case(HostJsonlResponseFormat::Mcp)]
fn structured_only_validates_binary_and_preserves_capture_metrics(
    #[case] format: HostJsonlResponseFormat,
) {
    let mode = (format, ResponseProjection::StructuredOnly);
    let response = |length| HostResponse {
        value: json!({"observation_id":"obs-1","image":{"encoding":"binary_frame","length":length}}),
        binary_attachment: Some(b"png".to_vec()),
    };
    let output = jsonl_response_value_with_metrics(response(3), None, 0, mode).unwrap();
    let value = match format {
        HostJsonlResponseFormat::Mcp => {
            assert_eq!(output.value["content"].as_array().unwrap().len(), 1);
            assert_eq!(output.value["content"][0]["type"], "text");
            &output.value["structuredContent"]
        }
        HostJsonlResponseFormat::Host => &output.value,
    };
    assert_eq!(value["observation_id"], "obs-1");
    assert!(value.get("_dcc_cua_binary_output").is_none());
    assert_eq!(output.image_metrics.encoded_bytes_total, 3);
    assert!(jsonl_response_value_with_metrics(response(4), None, 1, mode).is_err());
}

#[rstest]
fn structured_only_can_save_shared_pixels_without_rendering_an_image_block() {
    let image = dcc_cua_shm::SharedImage::from_bytes(b"png", "image/png").unwrap();
    let mut descriptor = serde_json::to_value(image.descriptor()).unwrap();
    descriptor["encoding"] = json!("shared_memory");
    let directory = tempfile::tempdir().unwrap();
    let response = HostResponse {
        value: json!({"image": descriptor, "observation_id":"obs-2"}),
        binary_attachment: None,
    };
    let output = jsonl_response_value_with_metrics(
        response,
        directory.path().to_str(),
        2,
        (
            HostJsonlResponseFormat::Mcp,
            ResponseProjection::StructuredOnly,
        ),
    )
    .unwrap();
    assert_eq!(output.value["content"].as_array().unwrap().len(), 1);
    assert_eq!(output.value["structuredContent"]["observation_id"], "obs-2");
    assert_eq!(
        std::fs::read(directory.path().join("response-2.bin")).unwrap(),
        b"png"
    );
}
