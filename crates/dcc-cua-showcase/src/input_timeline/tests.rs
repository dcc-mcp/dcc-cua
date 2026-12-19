use rstest::rstest;

use super::*;

#[rstest]
fn input_is_per_take_hashed_and_published_without_overwrite() {
    let dir = std::env::temp_dir().join(format!("dcc-cua-timeline-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&dir).unwrap();
    let video = dir.join("showcase.mp4");
    let timeline = InputTimeline::default();
    let handle = timeline.clone();
    handle.push(RecordedAction {
        kind: InputKind::Scroll,
        process_id: 74,
        window_handle: 917,
        source_size: [800, 600],
        button: None,
        modifiers: vec![],
        key: None,
        lines: Some([0, -2]),
        samples: vec![
            InputSample {
                unix_ms: 730,
                position: Some([113, 164]),
            },
            InputSample {
                unix_ms: 732,
                position: Some([113, 164]),
            },
        ],
    });
    let meta = timeline.finish(&video).unwrap();
    assert_eq!(meta["records"], 1);
    assert_eq!(meta["samples"], 2);
    assert_eq!(meta["truncated"], false);
    let path = dir.join(meta["path"].as_str().unwrap());
    let bytes = std::fs::read(&path).unwrap();
    assert_eq!(meta["sha256"], format!("{:x}", Sha256::digest(&bytes)));
    let event: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(event["lines"], json!([0, -2]));
    assert_eq!(event["samples"][1]["unix_ms"], 732);
    assert!(InputTimeline::default().finish(&video).is_err());
    assert_eq!(std::fs::read(path).unwrap(), bytes);
    std::fs::remove_dir_all(dir).unwrap();
}
