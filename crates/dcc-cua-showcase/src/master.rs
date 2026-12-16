//! Optional native window master. One ordered, lossless Zstandard frame per
//! admitted video sample, with the original capture JSONL as the only timeline.
//! The launch environment opts in. RPC callers cannot broaden a task's scope.

use super::{
    FrameCaptureProvenance, LiveObservationFrame, NativeFrameInstance, NativeFrameSource,
    ShowcaseResult, capture_error, ensure_final_path_available, publish_without_overwrite,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::VecDeque;
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::thread::{self, JoinHandle};

const LANES: usize = 3;
const MAX_FRAME_BYTES: usize = 64 * 1024 * 1024;

pub(super) fn requested(mode: Option<&str>, authorized: bool, audio: bool) -> ShowcaseResult<bool> {
    match mode {
        None | Some("off") => Ok(false),
        Some("lossless") if authorized && !audio => Ok(true),
        Some("lossless") => Err(capture_error(
            "lossless requires an authorized silent window recording",
        )),
        Some(_) => Err(capture_error("invalid DCC_CUA_RECORDING_MASTER")),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Binding {
    process: u32,
    handle: u64,
    instance: NativeFrameInstance,
    dimensions: (u32, u32),
}

impl Binding {
    fn from_frame(frame: &LiveObservationFrame) -> ShowcaseResult<Self> {
        let FrameCaptureProvenance::NativeExactWindow(proof) = frame.provenance() else {
            return Err(capture_error(
                "native capture proof required for lossless master",
            ));
        };
        let (w, h) = frame.dimensions();
        let size = (w as usize)
            .checked_mul(h as usize)
            .and_then(|n| n.checked_mul(4));
        if proof.source != NativeFrameSource::Wgc
            || proof.process_id == 0
            || proof.window_handle == 0
            || proof.native_instance.process_creation_time_100ns == 0
            || size != Some(frame.bgra().len())
            || frame.bgra().is_empty()
            || frame.bgra().len() > MAX_FRAME_BYTES
            || proof.source_rect[2..] != [w as i32, h as i32]
        {
            return Err(capture_error(
                "lossless requires a bounded, validated WGC frame",
            ));
        }
        Ok(Self {
            process: proof.process_id,
            handle: proof.window_handle,
            instance: proof.native_instance,
            dimensions: (w, h),
        })
    }
}

type Packet = ShowcaseResult<Vec<u8>>;
struct Job {
    pixels: Arc<[u8]>,
    result: mpsc::Sender<Packet>,
}

struct Lane {
    sender: mpsc::SyncSender<Job>,
    thread: JoinHandle<()>,
}

impl Lane {
    fn spawn() -> ShowcaseResult<Self> {
        let (sender, jobs) = mpsc::sync_channel::<Job>(1);
        let mut compressor = zstd::bulk::Compressor::new(1).map_err(capture_error)?;
        compressor.include_checksum(true).map_err(capture_error)?;
        let thread = thread::Builder::new()
            .name("cua-master".into())
            .spawn(move || {
                while let Ok(job) = jobs.recv() {
                    let packet = compressor.compress(&job.pixels).map_err(capture_error);
                    if job.result.send(packet).is_err() {
                        break;
                    }
                }
            })
            .map_err(capture_error)?;
        Ok(Self { sender, thread })
    }
}

/// The encoder drains the oldest result before accepting more than LANES
/// surfaces. Slow I/O applies backpressure without shedding mapped samples.
pub(super) struct Master {
    output: PathBuf,
    partial: PathBuf,
    file: Option<File>,
    lanes: Vec<Lane>,
    pending: VecDeque<mpsc::Receiver<Packet>>,
    binding: Option<Binding>,
    last: Option<(u64, u64)>,
    count: u64,
    bytes: u64,
    digest: Sha256,
}

impl Master {
    pub(super) fn create(video: &Path) -> ShowcaseResult<Self> {
        let output = video.with_extension("master.bgra.zst");
        let partial = video.with_extension("master.bgra.partial.zst");
        ensure_final_path_available(&output)?;
        let file = File::options()
            .write(true)
            .create_new(true)
            .open(&partial)
            .map_err(capture_error)?;
        let mut master = Self {
            output,
            partial,
            file: Some(file),
            lanes: Vec::with_capacity(LANES),
            pending: VecDeque::with_capacity(LANES),
            binding: None,
            last: None,
            count: 0,
            bytes: 0,
            digest: Sha256::new(),
        };
        for _ in 0..LANES {
            master.lanes.push(Lane::spawn()?);
        }
        Ok(master)
    }

    pub(super) fn submit(
        &mut self,
        frame: &LiveObservationFrame,
        index: u64,
        pts: u64,
    ) -> ShowcaseResult<()> {
        let binding = Binding::from_frame(frame)?;
        if self.binding.is_some_and(|first| first != binding)
            || index != self.count
            || self
                .last
                .is_some_and(|(seq, time)| frame.sequence() <= seq || pts <= time)
        {
            return Err(capture_error(
                "lossless window, geometry or sample order changed",
            ));
        }
        if self.pending.len() == LANES {
            self.drain_one()?;
        }
        let (result, done) = mpsc::channel();
        self.lanes[(index % LANES as u64) as usize]
            .sender
            .send(Job {
                pixels: frame.shared_bgra(),
                result,
            })
            .map_err(|_| capture_error("lossless compressor stopped"))?;
        self.pending.push_back(done);
        self.binding = Some(binding);
        self.last = Some((frame.sequence(), pts));
        self.count += 1;
        Ok(())
    }

    fn drain_one(&mut self) -> ShowcaseResult<()> {
        let receiver = self.pending.pop_front().expect("queued lossless frame");
        let bytes = receiver
            .recv()
            .map_err(|_| capture_error("lossless compression interrupted"))??;
        self.file
            .as_mut()
            .expect("open master")
            .write_all(&bytes)
            .map_err(capture_error)?;
        self.digest.update(&bytes);
        self.bytes += bytes.len() as u64;
        Ok(())
    }

    fn join(&mut self) -> bool {
        let mut clean = true;
        for Lane { sender, thread } in self.lanes.drain(..) {
            drop(sender);
            clean &= thread.join().is_ok();
        }
        clean
    }

    pub(super) fn finish(mut self, expected: u64) -> ShowcaseResult<Value> {
        if self.count != expected || expected == 0 {
            return Err(capture_error("incomplete lossless master"));
        }
        while !self.pending.is_empty() {
            self.drain_one()?;
        }
        if !self.join() {
            return Err(capture_error("lossless compression failed"));
        }
        let file = self.file.take().expect("open master");
        file.sync_all().map_err(capture_error)?;
        drop(file);
        let (width, height) = self.binding.expect("validated frame").dimensions;
        publish_without_overwrite(&self.partial, &self.output)?;
        Ok(json!({
            "schema":"dcc-cua-window-master-v1","codec":"zstd-frames","pixel_format":"bgra",
            "width":width,"height":height,"frames":expected,"bytes":self.bytes,
            "path":self.output.file_name().and_then(|v|v.to_str()),
            "sha256":format!("{:x}", self.digest.clone().finalize()),
            "timeline":"media_sample_index","finalized":true
        }))
    }
}

impl Drop for Master {
    fn drop(&mut self) {
        self.pending.clear();
        self.join();
    }
}
