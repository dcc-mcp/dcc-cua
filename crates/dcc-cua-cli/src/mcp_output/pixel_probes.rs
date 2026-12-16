//! A bounded, lossless output projection of one already-authorized live PNG.
//! Never reads a window, synthesizes an observation or dispatches an action.

use serde::Deserialize;
use serde_json::{Value, json};

use super::native_images;

const MAX_POINTS: usize = 64;
const MAX_SIDE: u32 = 8192;
const MAX_PIXELS: u64 = 16_777_216;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PixelProbes {
    width: u32,
    height: u32,
    radius: u32,
    points: Vec<[u32; 2]>,
}

impl PixelProbes {
    pub(crate) fn schema() -> Value {
        json!({
            "description":"Check uniform RGB patches on a live window PNG. Use structured_only and snapshot or execute_action with capture_after=true. A null sample, missing receipt or changed geometry requires fresh observation, never replay of input.",
            "type":"object","additionalProperties":false,"required":["width","height","radius","points"],
            "properties":{
                "width":{"type":"integer","minimum":1,"maximum":MAX_SIDE},
                "height":{"type":"integer","minimum":1,"maximum":MAX_SIDE},
                "radius":{"type":"integer","minimum":0,"maximum":3},
                "points":{"type":"array","minItems":1,"maxItems":MAX_POINTS,"items":{
                    "type":"array","minItems":2,"maxItems":2,
                    "items":{"type":"integer","minimum":0,"maximum":MAX_SIDE - 1}
                }}
            }
        })
    }

    pub(crate) fn parse(args: &Value) -> Result<Option<Self>, String> {
        if args.pointer("/params/pixel_probes").is_some() {
            return Err("pixel_probes is an output option outside native params".into());
        }
        let Some(value) = args.get("pixel_probes") else {
            return Ok(None);
        };
        if args["response_projection"] != "structured_only"
            || !(args["method"] == "snapshot"
                || (args["method"] == "execute_action" && args["params"]["capture_after"] == true))
        {
            return Err(
                "pixel_probes requires structured_only with snapshot or a captured action".into(),
            );
        }
        let request: Self =
            serde_json::from_value(value.clone()).map_err(|_| "invalid pixel_probes request")?;
        let Self {
            width,
            height,
            radius,
            ref points,
        } = request;
        if width > MAX_SIDE
            || height > MAX_SIDE
            || u64::from(width) * u64::from(height) > MAX_PIXELS
            || radius > 3
            || !(1..=MAX_POINTS).contains(&points.len())
            || points.iter().any(|&[x, y]| {
                x < radius
                    || y < radius
                    || x >= width.saturating_sub(radius)
                    || y >= height.saturating_sub(radius)
            })
        {
            return Err("pixel_probes exceeds the sample or window bounds".into());
        }
        Ok(Some(request))
    }

    // Keep the original action result even when the image cannot be sampled.
    // A post-action mismatch must never invite automatic mutation replay.
    pub(crate) fn project(
        &self,
        host: &mut Value,
        attachment: Option<&[u8]>,
    ) -> Result<(), String> {
        if host["type"] == "error" || host["success"] == false {
            return Ok(());
        }
        let images = native_images(host, attachment)?;
        let body = host.get("post_snapshot").unwrap_or(host);
        let obs = body.get("observation").unwrap_or(body);
        let proof = obs
            .get("capture_provenance")
            .unwrap_or(&body["capture_provenance"]);
        let id = obs.get("observation_id").unwrap_or(&body["observation_id"]);
        let seq = proof["live_frame_sequence"].as_u64().unwrap_or_default();
        let result = match images.as_slice() {
            [image]
                if image.mime_type == "image/png"
                    && body["success"] != false
                    && id.as_str().is_some_and(|s| !s.is_empty())
                    && seq > 0
                    && proof["scope"] == "window"
                    && proof["whole_desktop_capture"] == false
                    && proof["live_stream_id"].as_u64().is_some_and(|s| s > 0) =>
            {
                self.read(image.bytes)
            }
            _ => None,
        };
        host["pixel_probes"] = match result {
            Some(samples) => json!({"status":"sampled","observation_id":id,"sequence":seq,
                "width":self.width,"height":self.height,"radius":self.radius,"samples":samples}),
            None => json!({"status":"unavailable","fresh_observation_required":true}),
        };
        Ok(())
    }

    fn read(&self, bytes: &[u8]) -> Option<Vec<Option<[u8; 3]>>> {
        let mut decoder = png::Decoder::new(bytes);
        decoder.set_limits(png::Limits {
            bytes: 8 * 1024 * 1024,
        });
        let mut reader = decoder.read_info().ok()?;
        let info = reader.info();
        if info.width != self.width
            || info.height != self.height
            || info.interlaced
            || info.animation_control.is_some()
            || info.bit_depth != png::BitDepth::Eight
            || info.trns.is_some()
        {
            return None;
        }
        let stride = match info.color_type {
            png::ColorType::Rgb => 3,
            png::ColorType::Rgba => 4,
            _ => return None,
        };
        let mut colors = vec![None; self.points.len()];
        let mut mixed = vec![false; self.points.len()];
        // Stream rows in order. No second full-size RGB buffer is allocated.
        for y in 0..self.height {
            let row = reader.next_row().ok()??;
            for (i, &[px, py]) in self.points.iter().enumerate() {
                if mixed[i] || py.abs_diff(y) > self.radius {
                    continue;
                }
                for x in px - self.radius..=px + self.radius {
                    let start = x as usize * stride;
                    let bytes = row.data().get(start..start + stride)?;
                    let rgb = [bytes[0], bytes[1], bytes[2]];
                    if (stride == 4 && bytes[3] != 255) || colors[i].is_some_and(|v| v != rgb) {
                        mixed[i] = true;
                        colors[i] = None;
                        break;
                    }
                    colors[i] = Some(rgb);
                }
            }
        }
        reader.finish().ok()?;
        Some(colors)
    }
}
