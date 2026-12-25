//! Prepare one decision image off the async executor. The selected source
//! travels with the bytes until the caller finishes exact-window validation.
use super::*;
use crate::live_observation::{CachedLivePng, EncodedPngCache, LiveObservationFrame};

#[cfg(windows)]
pub(super) fn bound_compositor_frame(
    source: &dcc_cua_showcase::FrameCaptureProvenance,
    target: &WindowTarget,
    stream_id: u64,
) -> bool {
    use dcc_cua_showcase::{FrameCaptureProvenance, NativeFrameSource};
    matches!(source, FrameCaptureProvenance::NativeExactWindow(proof)
        if proof.source == NativeFrameSource::Wgc
            && proof.stream_id == stream_id
            && proof.process_id == target.pid
            && proof.window_handle == target.window_id
            && proof.capture_generation != 0
            && proof.capture_preparation.is_none()
            && proof.wgc_geometry.is_some()
            && proof.wgc_timing.is_some())
}

/// A WGC frame was captured by the exact-HWND producer with its own live
/// execution fence. Revalidate that source around the final metadata reads.
/// A desktop crop still requires an exclusive, physically hidden overlay.
pub(super) enum PublicationGuard {
    #[cfg(windows)]
    Compositor(crate::execution_fence::CaptureExclusionSource),
    Exclusive {
        _guard: Option<crate::execution_fence::CaptureExclusionGuard>,
    },
}

impl PublicationGuard {
    pub(super) fn begin(
        banner: Option<&SessionExecutionFence>,
        frame: &LiveObservationFrame,
        target: &WindowTarget,
        stream_id: u64,
    ) -> ComputerUseResult<Self> {
        #[cfg(not(windows))]
        let _ = (frame, target, stream_id);
        #[cfg(windows)]
        if bound_compositor_frame(frame.provenance(), target, stream_id) {
            let banner = banner.ok_or_else(|| {
                ComputerUseError::new(
                    ComputerUseErrorCode::OverlayExclusionUnavailable,
                    "live WGC publication lost its execution fence",
                )
            })?;
            let guard = Self::Compositor(banner.capture_exclusion_source());
            guard.validate()?;
            return Ok(guard);
        }
        Ok(Self::Exclusive {
            _guard: banner
                .map(SessionExecutionFence::begin_capture_exclusion)
                .transpose()
                .map_err(|error| map_indicator_error("validate final live frame source", error))?,
        })
    }

    pub(super) fn validate(&self) -> ComputerUseResult<()> {
        #[cfg(windows)]
        if let Self::Compositor(source) = self {
            source.validate_active().map_err(|error| {
                map_indicator_error("validate live WGC publication owner", error)
            })?;
        }
        Ok(())
    }
}

pub(crate) struct EncodedLiveSnapshot {
    pub(crate) frame: Arc<LiveObservationFrame>,
    pub(crate) data: Vec<u8>,
    pub(crate) dimensions: (u32, u32),
    pub(crate) reused_png: bool,
    pub(crate) frame_digest: u64,
    selected_at: Instant,
    encoded_at: Instant,
}

// Only Arc handles and scalar metadata move under the lock. Pixel comparison,
// PNG copies and freeing the previous frame must not block the change reader.
fn cache_decision(cache: &EncodedPngCache, next: CachedLivePng) {
    let previous = {
        let Ok(mut slot) = cache.lock() else {
            return;
        };
        // A cancelled spawn_blocking encoder may finish after a later snapshot.
        if slot
            .as_ref()
            .is_some_and(|prior| prior.frame.sequence() > next.frame.sequence())
        {
            return;
        }
        slot.replace(next)
    };
    drop(previous);
}

fn live_rgb_png_enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| {
        std::env::var("DCC_CUA_LIVE_RGB_PNG")
            .is_ok_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
    })
}

impl EncodedLiveSnapshot {
    pub(crate) async fn encode(
        frame: Arc<LiveObservationFrame>,
        max_dimension: u32,
        physical: bool,
        encoded_cache: EncodedPngCache,
    ) -> ComputerUseResult<Self> {
        let selected_at = Instant::now();
        let source = frame.dimensions();
        let dimensions = live_snapshot_dimensions(source, max_dimension, physical)?;
        let (frame, data, reused_png, frame_digest) = tokio::task::spawn_blocking(move || {
            let rgb = live_rgb_png_enabled();
            if source == dimensions
                && let Some(png) = frame.encoded_png()
            {
                let digest = frame.rgb_digest();
                return Ok((Arc::clone(&frame), png.to_vec(), true, digest));
            }
            let cached_source_digest = frame.cached_rgb_digest();
            let cached = encoded_cache.lock().ok().and_then(|slot| slot.clone());
            if let Some(mut entry) = cached
                && entry.dimensions == dimensions
                && entry.rgb == rgb
                && entry.frame.dimensions() == source
                && cached_source_digest.is_none_or(|digest| entry.source_digest == digest)
                && entry.frame.bgra() == frame.bgra()
            {
                // Reuse bytes only. All evidence comes from this new frame.
                // Skip full hashing on cache hits: if a digest is already cached
                // we reject mismatches in O(1); otherwise AVX2 slice equality
                // proves byte-identity in a single pass with zero collision risk.
                let data = entry.png.to_vec();
                let digest = entry.digest;
                entry.frame = Arc::clone(&frame);
                cache_decision(&encoded_cache, entry);
                return Ok((frame, data, true, digest));
            }
            let (png, digest) = encode_live_decision(frame.bgra(), source, dimensions, rgb)?;
            let source_digest = if source == dimensions {
                frame.seed_rgb_digest(digest);
                digest
            } else {
                cached_source_digest.unwrap_or_else(|| frame.rgb_digest())
            };
            cache_decision(
                &encoded_cache,
                CachedLivePng {
                    frame: Arc::clone(&frame),
                    dimensions,
                    rgb,
                    source_digest,
                    digest,
                    png: Arc::from(png.as_slice()),
                },
            );
            Ok::<_, ComputerUseError>((frame, png, false, digest))
        })
        .await
        .map_err(|error| {
            ComputerUseError::new(
                ComputerUseErrorCode::CaptureFailed,
                format!("live frame PNG encoding task failed: {error}"),
            )
        })??;
        Ok(Self {
            frame,
            data,
            dimensions,
            reused_png,
            frame_digest,
            selected_at,
            encoded_at: Instant::now(),
        })
    }

    pub(super) fn timing(&self, started: Instant, acquiring: Instant) -> Value {
        json!({
            "preflight": acquiring.duration_since(started).as_micros(),
            "frame_wait_and_gates": self.selected_at.duration_since(acquiring).as_micros(),
            "png": self.encoded_at.duration_since(self.selected_at).as_micros(),
            "publication": self.encoded_at.elapsed().as_micros(),
        })
    }
}
