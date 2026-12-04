use dcc_cua_protocol::swarm_cursors::SwarmSkinSprites;
use rstest::rstest;

use super::*;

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

#[rstest]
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

#[rstest]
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

#[rstest]
fn loads_codex_pet_json_with_png_sheet_directly_into_sprite_atlas_skin() {
    let dir = std::env::temp_dir().join(format!("dcc_cua_codex_pet_test_{}", std::process::id()));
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
