//! Bounded, cached PNG & Codex SpriteAtlas decoding for `custom_sprite` and `sprite_atlas`.
//!
//! - Decodes single PNG mascots (`<= 256x256`) and multi-frame sprite atlases
//!   (`<= 4096x4096`, compatible with Codex Pet v1 `8x9` & v2 `8x11` sheets) once
//!   on skin load/hot-swap (zero per-frame decoding in the 60fps render loop).
//! - Directly loads standard Codex desktop pet packages (`pet.json` +
//!   `spritesheet.webp` / `.png`) from `$CODEX_HOME/pets/<id>` or `~/.codex/pets/<id>`
//!   with automatic palette harmonization and v1/v2 grid detection.

use std::collections::HashMap;
use std::io::Cursor;
use std::path::Path;
use std::process::Command;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use dcc_cua_protocol::swarm_cursors::{
    MAX_ATLAS_DATA_BYTES, MAX_ATLAS_DIM, MAX_SPRITE_DATA_BYTES, MAX_SPRITE_DIM, SwarmAtlasFormat,
    SwarmBodyShape, SwarmGoopMood, SwarmParticleKind, SwarmSkinEffects, SwarmSkinGeometry,
    SwarmSkinMotion, SwarmSkinPalette, SwarmSkinParticles, SwarmSkinSpec, SwarmSplitPolicy,
    SwarmSpriteAtlas, SWARM_SKIN_SCHEMA,
};
use serde::Deserialize;

/// Max raw `.png` file size on disk for single custom_sprite (`192 KiB` -> `~256 KiB` base64).
const MAX_SPRITE_FILE_BYTES: u64 = 192 * 1024;
/// Max raw atlas file size on disk (`3 MiB` -> `~4 MiB` base64).
const MAX_ATLAS_FILE_BYTES: u64 = 3 * 1024 * 1024;
const PNG_DATA_PREFIX: &str = "data:image/png;base64,";

/// Decoded RGBA8888 bitmap (straight alpha).
#[derive(Debug, Clone)]
pub(crate) struct DecodedSprite {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Per-session cache of decoded custom agent sprites & sprite atlases.
#[derive(Debug, Default)]
pub(crate) struct SpriteCache {
    entries: HashMap<String, DecodedSprite>,
    atlas: Option<DecodedSprite>,
}

impl SpriteCache {
    /// Decode and cache all PNG sprites and/or sprite atlas declared on `skin`.
    pub(crate) fn sync_for_skin(&mut self, skin: &SwarmSkinSpec) {
        self.entries.clear();
        self.atlas = None;
        if let Some(sprites) = skin.sprites.as_ref() {
            for src in [
                sprites.idle.as_deref(),
                sprites.work.as_deref(),
                sprites.look.as_deref(),
                sprites.happy.as_deref(),
                sprites.warn.as_deref(),
            ]
            .into_iter()
            .flatten()
            {
                if self.entries.contains_key(src) {
                    continue;
                }
                if let Some(decoded) =
                    decode_png_data_uri(src, MAX_SPRITE_DATA_BYTES, MAX_SPRITE_DIM)
                {
                    self.entries.insert(src.to_owned(), decoded);
                }
            }
        }
        if let Some(atlas_cfg) = skin.sprite_atlas.as_ref()
            && let Some(decoded) =
                decode_png_data_uri(&atlas_cfg.image, MAX_ATLAS_DATA_BYTES, MAX_ATLAS_DIM)
        {
            self.atlas = Some(decoded);
        }
    }

    /// Look up the decoded single-frame sprite for the current mood.
    #[must_use]
    pub(crate) fn sprite_for_mood(
        &self,
        skin: &SwarmSkinSpec,
        mood: SwarmGoopMood,
    ) -> Option<&DecodedSprite> {
        let sprites = skin.sprites.as_ref()?;
        if let Some(src) = sprites.source_for_mood(mood)
            && let Some(decoded) = self.entries.get(src)
        {
            return Some(decoded);
        }
        sprites
            .idle
            .as_deref()
            .and_then(|src| self.entries.get(src))
            .or_else(|| self.entries.values().next())
    }

    /// Return the decoded multi-frame spritesheet atlas, if loaded.
    #[must_use]
    pub(crate) fn atlas(&self) -> Option<&DecodedSprite> {
        self.atlas.as_ref()
    }
}

/// Safely inline relative `.png` sprite files & `.png`/`.webp` atlas files referenced
/// inside a `.skin.json` file relative to `base_dir`.
pub(crate) fn inline_relative_sprite_files(skin: &mut SwarmSkinSpec, base_dir: &Path) {
    if let Some(ref mut sprites) = skin.sprites {
        for slot in [
            &mut sprites.idle,
            &mut sprites.work,
            &mut sprites.look,
            &mut sprites.happy,
            &mut sprites.warn,
        ] {
            let Some(raw) = slot.as_deref() else {
                continue;
            };
            if raw.starts_with("data:image/") {
                continue;
            }
            if let Some(inlined) = load_relative_png_as_data_uri(base_dir, raw) {
                *slot = Some(inlined);
            }
        }
    }
    if let Some(ref mut atlas) = skin.sprite_atlas
        && !atlas.image.starts_with("data:image/")
        && let Ok((uri, _dims)) = load_relative_atlas_as_png_data_uri(base_dir, &atlas.image)
    {
        atlas.image = uri;
    }
}

/// Standard OpenAI Codex desktop pet package manifest (`pet.json`).
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CodexPetManifest {
    id: String,
    #[serde(default)]
    display_name: Option<String>,
    #[serde(default)]
    sprite_version_number: Option<u8>,
    #[serde(default)]
    spritesheet_path: Option<String>,
}

/// Returns `true` if `raw` JSON looks like a Codex `pet.json` rather than `dcc-cua.skin.v1`.
pub(crate) fn looks_like_codex_pet_json(raw: &str) -> bool {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(raw) else {
        return false;
    };
    val.get("schema").is_none()
        && val.get("id").is_some()
        && (val.get("spritesheetPath").is_some() || val.get("displayName").is_some())
}

/// Load a standard Codex desktop pet package (`pet.json` + `spritesheet.webp`/`.png`)
/// directly into a full `dcc-cua.skin.v1` `SwarmSkinSpec` with zero manual conversion!
pub(crate) fn load_codex_pet_manifest(
    pet_json_path: &Path,
    raw_json: &str,
) -> Result<SwarmSkinSpec, String> {
    let manifest: CodexPetManifest = serde_json::from_str(raw_json)
        .map_err(|e| format!("invalid Codex pet.json '{}': {e}", pet_json_path.display()))?;
    let base_dir = pet_json_path
        .parent()
        .ok_or_else(|| format!("invalid Codex pet path '{}'", pet_json_path.display()))?;
    let sheet_rel = manifest
        .spritesheet_path
        .as_deref()
        .unwrap_or("spritesheet.webp");

    let (png_data_uri, (w, h)) = load_relative_atlas_as_png_data_uri(base_dir, sheet_rel)?;

    // Detect Codex v1 (8x9) vs v2 (8x11) from explicit spriteVersionNumber or pixel aspect ratio
    let (format, rows) = if manifest.sprite_version_number == Some(2) {
        (SwarmAtlasFormat::CodexV2, 11u8)
    } else if manifest.sprite_version_number == Some(1) {
        (SwarmAtlasFormat::CodexV1, 9u8)
    } else if w > 0 && h > 0 {
        // Cell aspect is 192x208 (~1.0833). v1 (8x9) has h/w ≈ 1.21875; v2 (8x11) has h/w ≈ 1.4896.
        let ratio = (h as f32) / (w as f32);
        if ratio > 1.36 {
            (SwarmAtlasFormat::CodexV2, 11u8)
        } else {
            (SwarmAtlasFormat::CodexV1, 9u8)
        }
    } else {
        (SwarmAtlasFormat::CodexV1, 9u8)
    };

    // Harmonize pill & accent colors automatically from the pet's decoded pixels!
    let (primary_hex, secondary_hex) =
        decode_png_data_uri(&png_data_uri, MAX_ATLAS_DATA_BYTES, MAX_ATLAS_DIM)
            .map(|decoded| extract_harmonized_palette(&decoded))
            .unwrap_or_else(|| ("#16B9E6".to_owned(), "#0A74DA".to_owned()));

    let clean_slug: String = manifest
        .id
        .trim()
        .to_ascii_lowercase()
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' || ch == '.' {
                ch
            } else {
                '-'
            }
        })
        .collect();
    let skin_id = if clean_slug.is_empty() {
        "codex.pet".to_owned()
    } else {
        format!("codex.{clean_slug}")
    };
    let display_name = manifest
        .display_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&manifest.id)
        .to_owned();

    Ok(SwarmSkinSpec {
        schema: SWARM_SKIN_SCHEMA.to_owned(),
        id: skin_id,
        name: format!("{display_name} (Codex Pet)"),
        author: Some("Codex Pet Ecosystem".to_owned()),
        version: Some(if rows >= 11 { "2.0.0" } else { "1.0.0" }.to_owned()),
        body_shape: SwarmBodyShape::SpriteAtlas,
        palette: SwarmSkinPalette {
            primary: primary_hex,
            secondary: secondary_hex,
            ..SwarmSkinPalette::default()
        },
        geometry: SwarmSkinGeometry::default(),
        particles: SwarmSkinParticles {
            kind: SwarmParticleKind::None,
            count: 0,
            orbit_speed: 0.0,
        },
        swarm_split: SwarmSplitPolicy {
            mother_radius: 20.0,
            sub_agent_radius: 15.0,
            inherit_body_shape: true,
        },
        motion: SwarmSkinMotion {
            hover_amp: 0.35,
            hop_height: 0.45,
            ..SwarmSkinMotion::default()
        },
        effects: SwarmSkinEffects::default(),
        sprites: None,
        sprite_atlas: Some(SwarmSpriteAtlas {
            format,
            image: png_data_uri,
            cols: 8,
            rows,
            fps: 9.0,
            scale: 0.98,
            accent_ring: false,
            states: Default::default(),
        }),
    }
    .normalized())
}

fn load_relative_png_as_data_uri(base_dir: &Path, rel: &str) -> Option<String> {
    let trimmed = validate_safe_rel_path(rel)?;
    if !trimmed.to_ascii_lowercase().ends_with(".png") {
        return None;
    }
    let full = base_dir.join(trimmed);
    let meta = std::fs::metadata(&full).ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_SPRITE_FILE_BYTES {
        return None;
    }
    let bytes = std::fs::read(&full).ok()?;
    let encoded = format!("{PNG_DATA_PREFIX}{}", BASE64_STANDARD.encode(&bytes));
    if encoded.len() > MAX_SPRITE_DATA_BYTES {
        return None;
    }
    Some(encoded)
}

fn load_relative_atlas_as_png_data_uri(
    base_dir: &Path,
    rel: &str,
) -> Result<(String, (u32, u32)), String> {
    let trimmed = validate_safe_rel_path(rel)
        .ok_or_else(|| format!("unsafe relative atlas path '{rel}'"))?;
    let lower = trimmed.to_ascii_lowercase();
    let full = base_dir.join(trimmed);
    if !full.is_file() {
        return Err(format!("atlas file '{}' does not exist", full.display()));
    }

    // Prefer sibling `.png` if a `.webp` was requested and a converted `.png` already sits beside it!
    let png_bytes = if lower.ends_with(".png") {
        let meta = std::fs::metadata(&full)
            .map_err(|e| format!("failed to stat '{}': {e}", full.display()))?;
        if meta.len() == 0 || meta.len() > MAX_ATLAS_FILE_BYTES {
            return Err(format!(
                "PNG atlas '{}' exceeds {} byte limit",
                full.display(),
                MAX_ATLAS_FILE_BYTES
            ));
        }
        std::fs::read(&full)
            .map_err(|e| format!("failed to read '{}': {e}", full.display()))?
    } else if lower.ends_with(".webp") {
        let sibling_png = full.with_extension("png");
        if sibling_png.is_file()
            && std::fs::metadata(&sibling_png)
                .map(|m| m.len() > 0 && m.len() <= MAX_ATLAS_FILE_BYTES)
                .unwrap_or(false)
        {
            std::fs::read(&sibling_png)
                .map_err(|e| format!("failed to read '{}': {e}", sibling_png.display()))?
        } else {
            transcode_webp_to_compact_png(&full)?
        }
    } else {
        return Err(format!(
            "unsupported atlas extension in '{}' (expected .png or .webp)",
            trimmed
        ));
    };

    let decoded = decode_png_bytes(&png_bytes, MAX_ATLAS_DIM)
        .ok_or_else(|| format!("failed to decode PNG atlas '{}'", full.display()))?;
    let encoded = format!("{PNG_DATA_PREFIX}{}", BASE64_STANDARD.encode(&png_bytes));
    if encoded.len() > MAX_ATLAS_DATA_BYTES {
        return Err(format!(
            "encoded PNG atlas '{}' exceeds {} byte limit (tip: convert with import_codex_pet.py --cell-width 96)",
            full.display(),
            MAX_ATLAS_DATA_BYTES
        ));
    }
    Ok((encoded, (decoded.width, decoded.height)))
}

fn transcode_webp_to_compact_png(webp_path: &Path) -> Result<Vec<u8>, String> {
    let output = Command::new("ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(webp_path)
        .args([
            "-vf",
            "scale=min(768\\,iw):-1:flags=lanczos",
            "-f",
            "image2pipe",
            "-vcodec",
            "png",
            "-",
        ])
        .output()
        .map_err(|e| {
            format!(
                "cannot decode WebP atlas '{}' directly without ffmpeg ({e}); convert once via `python skills/cua-skin-authoring/scripts/import_codex_pet.py`",
                webp_path.display()
            )
        })?;
    if !output.status.success() || output.stdout.is_empty() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "ffmpeg failed decoding WebP atlas '{}': {}",
            webp_path.display(),
            stderr.trim()
        ));
    }
    Ok(output.stdout)
}

fn validate_safe_rel_path(rel: &str) -> Option<&str> {
    let trimmed = rel.trim();
    if trimmed.is_empty()
        || trimmed.contains("..")
        || trimmed.starts_with('/')
        || trimmed.starts_with('\\')
        || trimmed.contains(':')
        || trimmed.contains("://")
    {
        return None;
    }
    Some(trimmed)
}

/// Extract a clean dominant accent hex pair from opaque non-neutral pixels of a pet sprite.
fn extract_harmonized_palette(sprite: &DecodedSprite) -> (String, String) {
    let mut sum_r: u64 = 0;
    let mut sum_g: u64 = 0;
    let mut sum_b: u64 = 0;
    let mut count: u64 = 0;
    // Sample every 7th pixel for < 0.5ms extraction
    for px in sprite.rgba.as_chunks::<4>().0.iter().step_by(7) {
        if px[3] < 200 {
            continue;
        }
        let r = px[0];
        let g = px[1];
        let b = px[2];
        let max_c = r.max(g).max(b);
        let min_c = r.min(g).min(b);
        // Prefer colorful/mid-bright pixels over pure black outlines or white highlights
        if max_c < 45 || min_c > 225 || (max_c - min_c) < 22 {
            continue;
        }
        sum_r += u64::from(r);
        sum_g += u64::from(g);
        sum_b += u64::from(b);
        count += 1;
    }
    if count == 0 {
        return ("#16B9E6".to_owned(), "#0A74DA".to_owned());
    }
    let pr = (sum_r / count) as u8;
    let pg = (sum_g / count) as u8;
    let pb = (sum_b / count) as u8;
    let sr = (f32::from(pr) * 0.72) as u8;
    let sg = (f32::from(pg) * 0.72) as u8;
    let sb = (f32::from(pb) * 0.76) as u8;
    (
        format!("#{pr:02X}{pg:02X}{pb:02X}"),
        format!("#{sr:02X}{sg:02X}{sb:02X}"),
    )
}

/// Decode a bounded `data:image/png;base64,...` URI into an RGBA8888 bitmap.
pub(crate) fn decode_png_data_uri(
    src: &str,
    max_data_bytes: usize,
    max_dim: u32,
) -> Option<DecodedSprite> {
    if src.len() > max_data_bytes {
        return None;
    }
    let b64 = src.strip_prefix(PNG_DATA_PREFIX)?;
    let bytes = BASE64_STANDARD.decode(b64.trim()).ok()?;
    decode_png_bytes(&bytes, max_dim)
}

pub(crate) fn decode_png_bytes(bytes: &[u8], max_dim: u32) -> Option<DecodedSprite> {
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(
        png::Transformations::EXPAND | png::Transformations::STRIP_16 | png::Transformations::ALPHA,
    );
    let mut reader = decoder.read_info().ok()?;
    let info = reader.info();
    if info.width == 0 || info.height == 0 || info.width > max_dim || info.height > max_dim {
        return None;
    }
    let buf_size = reader.output_buffer_size();
    let max_bytes = (max_dim as usize) * (max_dim as usize) * 4;
    if buf_size == 0 || buf_size > max_bytes {
        return None;
    }
    let mut buf = vec![0u8; buf_size];
    let frame = reader.next_frame(&mut buf).ok()?;
    let raw = &buf[..frame.buffer_size()];
    let w = frame.width;
    let h = frame.height;
    let pixel_count = (w as usize) * (h as usize);

    let rgba = match frame.color_type {
        png::ColorType::Rgba => {
            if raw.len() != pixel_count * 4 {
                return None;
            }
            raw.to_vec()
        }
        png::ColorType::Rgb => {
            if raw.len() != pixel_count * 3 {
                return None;
            }
            let mut out = Vec::with_capacity(pixel_count * 4);
            for chunk in raw.as_chunks::<3>().0 {
                out.extend_from_slice(&[chunk[0], chunk[1], chunk[2], 255]);
            }
            out
        }
        png::ColorType::GrayscaleAlpha => {
            if raw.len() != pixel_count * 2 {
                return None;
            }
            let mut out = Vec::with_capacity(pixel_count * 4);
            for chunk in raw.as_chunks::<2>().0 {
                out.extend_from_slice(&[chunk[0], chunk[0], chunk[0], chunk[1]]);
            }
            out
        }
        png::ColorType::Grayscale => {
            if raw.len() != pixel_count {
                return None;
            }
            let mut out = Vec::with_capacity(pixel_count * 4);
            for &v in raw {
                out.extend_from_slice(&[v, v, v, 255]);
            }
            out
        }
        png::ColorType::Indexed => return None,
    };

    Some(DecodedSprite {
        width: w,
        height: h,
        rgba,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use dcc_cua_protocol::swarm_cursors::SwarmSkinSprites;

    fn make_test_png_bytes(w: u32, h: u32, rgba: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut out, w, h);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().expect("png header");
            writer.write_image_data(rgba).expect("png pixels");
        }
        out
    }

    #[test]
    fn decodes_valid_png_data_uri_and_caches_per_mood() {
        let png_bytes = make_test_png_bytes(
            2,
            2,
            &[
                255, 0, 0, 255, 0, 255, 0, 128, 0, 0, 255, 255, 255, 255, 255, 0,
            ],
        );
        let uri = format!("{PNG_DATA_PREFIX}{}", BASE64_STANDARD.encode(&png_bytes));
        let mut skin = SwarmSkinSpec::voxy_default();
        skin.body_shape = SwarmBodyShape::CustomSprite;
        skin.sprites = Some(SwarmSkinSprites {
            idle: Some(uri),
            ..SwarmSkinSprites::default()
        });

        let mut cache = SpriteCache::default();
        cache.sync_for_skin(&skin);
        let sprite = cache
            .sprite_for_mood(&skin, SwarmGoopMood::Work)
            .expect("falls back to idle sprite");
        assert_eq!(sprite.width, 2);
        assert_eq!(sprite.height, 2);
        assert_eq!(&sprite.rgba[0..4], &[255, 0, 0, 255]);
        assert_eq!(&sprite.rgba[4..8], &[0, 255, 0, 128]);
    }

    #[test]
    fn rejects_invalid_base64_and_oversized_dimensions_without_panicking() {
        assert!(
            decode_png_data_uri(
                "data:image/png;base64,!!!not-base64!!!",
                MAX_SPRITE_DATA_BYTES,
                MAX_SPRITE_DIM
            )
            .is_none()
        );
        assert!(
            decode_png_data_uri(
                "https://example.com/bot.png",
                MAX_SPRITE_DATA_BYTES,
                MAX_SPRITE_DIM
            )
            .is_none()
        );
        let big = make_test_png_bytes(
            MAX_SPRITE_DIM + 1,
            2,
            &vec![255; ((MAX_SPRITE_DIM + 1) * 2 * 4) as usize],
        );
        assert!(decode_png_bytes(&big, MAX_SPRITE_DIM).is_none());
    }

    #[test]
    fn loads_codex_pet_json_with_png_sheet_directly_into_sprite_atlas_skin() {
        let dir = std::env::temp_dir().join(format!(
            "dcc_cua_codex_pet_test_{}",
            std::process::id()
        ));
        let _ = std::fs::create_dir_all(&dir);
        let sheet_path = dir.join("spritesheet.png");
        // 8 cols x 9 rows of 8x9 px cells = 64x81 px (exact Codex v1 aspect ratio!)
        let mut pixels = Vec::with_capacity(64 * 81 * 4);
        for _ in 0..(64 * 81) {
            pixels.extend_from_slice(&[215, 132, 72, 255]);
        }
        std::fs::write(&sheet_path, make_test_png_bytes(64, 81, &pixels)).expect("write png");

        let pet_json_path = dir.join("pet.json");
        let pet_json = r#"{
            "id": "boba-test",
            "displayName": "Boba Test",
            "description": "Test Codex otter pet",
            "spritesheetPath": "spritesheet.png"
        }"#;
        std::fs::write(&pet_json_path, pet_json).expect("write pet.json");

        assert!(looks_like_codex_pet_json(pet_json));
        let skin = load_codex_pet_manifest(&pet_json_path, pet_json).expect("load codex pet");
        assert_eq!(skin.id, "codex.boba-test");
        assert_eq!(skin.body_shape, SwarmBodyShape::SpriteAtlas);
        let atlas = skin.sprite_atlas.as_ref().expect("atlas");
        assert_eq!(atlas.format, SwarmAtlasFormat::CodexV1);
        assert_eq!(atlas.cols, 8);
        assert_eq!(atlas.rows, 9);
        assert!(atlas.image.starts_with(PNG_DATA_PREFIX));

        let mut cache = SpriteCache::default();
        cache.sync_for_skin(&skin);
        let decoded = cache.atlas().expect("decoded atlas");
        assert_eq!(decoded.width, 64);
        assert_eq!(decoded.height, 81);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
