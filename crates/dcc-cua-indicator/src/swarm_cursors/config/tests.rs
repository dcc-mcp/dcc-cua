use rstest::rstest;

use super::*;

#[rstest]
fn adaptive_scaling_handles_1k_2k_4k_without_double_scaling_dpi() {
    // 1K (1080p) at 100% DPI -> exact 1.0x baseline
    let s1080 = compute_adaptive_scales(96, 1920, 1080, 1.0, 1.0, true, 1080);
    assert!((s1080.resolution_cursor_factor - 1.0).abs() < 1e-4);
    assert!((s1080.cursor_scale - 1.0).abs() < 1e-4);
    assert!((s1080.font_scale - 1.0).abs() < 1e-4);

    // 2K (1440p) at 100% DPI -> gentle upscaling
    let s1440 = compute_adaptive_scales(96, 2560, 1440, 1.0, 1.0, true, 1080);
    assert!(s1440.cursor_scale > 1.10 && s1440.cursor_scale < 1.20);
    assert!(s1440.font_scale > 1.08 && s1440.font_scale < 1.18);

    // 4K (2160p) at 100% DPI -> larger crisp cursor & font
    let s4k_100 = compute_adaptive_scales(96, 3840, 2160, 1.0, 1.0, true, 1080);
    assert!(s4k_100.cursor_scale > 1.30 && s4k_100.cursor_scale < 1.45);
    assert!(s4k_100.font_scale > 1.25 && s4k_100.font_scale < 1.40);

    // 4K (2160p) at 200% OS DPI -> logical height is 1080, NO double-scaling!
    let s4k_200 = compute_adaptive_scales(192, 3840, 2160, 1.0, 1.0, true, 1080);
    assert!((s4k_200.resolution_cursor_factor - 1.0).abs() < 1e-4);
    assert!((s4k_200.cursor_scale - 2.0).abs() < 1e-4);

    // 720p small display -> slightly nimbler than 1080p
    let s720 = compute_adaptive_scales(96, 1280, 720, 1.0, 1.0, true, 1080);
    assert!(s720.cursor_scale < 0.90 && s720.cursor_scale >= 0.80);

    // User multipliers apply independently to cursor vs font
    let s_custom = compute_adaptive_scales(96, 1920, 1080, 1.25, 0.85, true, 1080);
    assert!((s_custom.cursor_scale - 1.25).abs() < 1e-4);
    assert!((s_custom.font_scale - 0.85).abs() < 1e-4);

    // Disabling adaptive_resolution locks resolution factors to 1.0
    let s_fixed = compute_adaptive_scales(96, 3840, 2160, 1.0, 1.0, false, 1080);
    assert!((s_fixed.resolution_cursor_factor - 1.0).abs() < 1e-4);
    assert!((s_fixed.cursor_scale - 1.0).abs() < 1e-4);
}

#[rstest]
fn resolves_custom_skin_slug_from_search_paths() {
    let dir = std::env::temp_dir().join(format!("dcc_cua_search_path_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let skin_path = dir.join("studio-neo.skin.json");
    std::fs::write(
        &skin_path,
        r##"{"schema":"dcc-cua.skin.v1","id":"studio.neo","name":"Studio Neo","body_shape":"orb_bot","palette":{"primary":"#10B981","secondary":"#047857"}}"##,
    )
    .unwrap();

    let by_slug = load_skin_spec_with_paths("studio-neo", std::slice::from_ref(&dir), &[])
        .expect("load by filename slug");
    assert_eq!(by_slug.id, "studio.neo");

    let by_id = load_skin_spec_with_paths("studio.neo", std::slice::from_ref(&dir), &[])
        .expect("load by declared id");
    assert_eq!(by_id.name, "Studio Neo");

    let _ = std::fs::remove_dir_all(&dir);
}
