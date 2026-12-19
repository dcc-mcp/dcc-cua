//! An opt-in, per-recorder sidecar for confirmed native deliveries. There is
//! deliberately no text, clipboard, application title or desktop coordinate.
use super::{ShowcaseResult, capture_error, lock_unpoisoned, publish_without_overwrite};
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    io::Write,
    path::Path,
    sync::{Arc, Mutex},
};

const SCHEMA: &str = "dcc-cua-native-input-v1";
const MAX_SAMPLES: usize = 100_000;

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum InputKind {
    Click,
    DoubleClick,
    Drag,
    Scroll,
    Shortcut,
}

#[derive(Debug, Serialize)]
pub struct InputSample {
    pub unix_ms: u64,
    pub position: Option<[u32; 2]>,
}

#[derive(Debug, Serialize)]
pub struct RecordedAction {
    pub kind: InputKind,
    pub process_id: u32,
    pub window_handle: u64,
    pub source_size: [u32; 2],
    pub button: Option<&'static str>,
    pub modifiers: Vec<&'static str>,
    pub key: Option<String>,
    pub lines: Option<[i32; 2]>,
    pub samples: Vec<InputSample>,
}

#[derive(Default)]
struct Buffer {
    records: Vec<RecordedAction>,
    samples: usize,
    overflow: bool,
}

#[derive(Clone, Default)]
pub struct InputTimeline(Arc<Mutex<Buffer>>);

impl InputTimeline {
    pub fn push(&self, action: RecordedAction) {
        let mut buf = lock_unpoisoned(&self.0);
        if action.samples.is_empty()
            || buf.samples.saturating_add(action.samples.len()) > MAX_SAMPLES
        {
            buf.overflow = true;
            return;
        }
        if !buf.overflow {
            buf.samples += action.samples.len();
            buf.records.push(action);
        }
    }

    pub(super) fn finish(self, video: &Path) -> ShowcaseResult<Value> {
        let data = std::mem::take(&mut *lock_unpoisoned(&self.0));
        let path = video.with_extension("input.jsonl");
        let partial = video.with_extension("input.partial.jsonl");
        let mut file = std::fs::File::options()
            .write(true)
            .create_new(true)
            .open(&partial)
            .map_err(capture_error)?;
        let mut hash = Sha256::new();
        for event in &data.records {
            let mut line = serde_json::to_vec(event).map_err(capture_error)?;
            line.push(b'\n');
            file.write_all(&line).map_err(capture_error)?;
            hash.update(&line);
        }
        file.sync_all().map_err(capture_error)?;
        drop(file);
        publish_without_overwrite(&partial, &path)?;
        Ok(
            json!({"schema":SCHEMA,"clock":"unix_ms","path":path.file_name().and_then(|n|n.to_str()),
            "records":data.records.len(),"samples":data.samples,"finalized":true,
            "truncated":data.overflow,"sha256":format!("{:x}",hash.finalize())}),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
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
}
