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

    /// Return bounded live counters without exposing input payloads. The
    /// finalized sidecar remains the source of truth for importing gestures.
    pub fn snapshot(&self) -> Value {
        let data = lock_unpoisoned(&self.0);
        json!({
            "schema": SCHEMA,
            "clock": "unix_ms",
            "records": data.records.len(),
            "samples": data.samples,
            "truncated": data.overflow,
            "finalized": false,
        })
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
mod tests;
