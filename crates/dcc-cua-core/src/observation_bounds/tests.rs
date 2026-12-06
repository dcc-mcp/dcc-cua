use rstest::rstest;
use serde_json::json;

use super::*;

#[rstest]
#[case(0, None)]
#[case(96, Some(1.0))]
#[case(120, Some(1.25))]
#[case(144, Some(1.5))]
#[case(192, Some(2.0))]
#[case(240, Some(2.5))]
fn dpi_scale_from_dpi_rounds_standard_windows_scales(
    #[case] dpi: u32,
    #[case] expected: Option<f64>,
) {
    assert_eq!(dpi_scale_from_dpi(dpi), expected);
}

#[rstest]
fn normal_native_window_maps_bounds_and_centers_with_high_confidence() {
    let mut accessibility = json!({
        "element_bounds_coordinate_space": "virtual_desktop",
        "elements": [
            {
                "element_index": 0,
                "depth": 0,
                "role": "Window",
                "name": "Main",
                "offscreen": false,
                "bounds": {"x": 100, "y": 200, "width": 1404, "height": 1053}
            },
            {
                "element_index": 1,
                "depth": 1,
                "role": "Button",
                "name": "Render",
                "offscreen": false,
                "bounds": {"x": 150, "y": 240, "width": 120, "height": 40}
            }
        ]
    });

    enrich_accessibility_elements_for_space(&mut accessibility, [100, 200, 1404, 1053], 1404, 1053);

    assert_eq!(
        accessibility["bounds_observation_coordinate_space"],
        BOUNDS_OBSERVATION_COORDINATE_SPACE
    );
    assert_eq!(accessibility["bounds_coordinate_mismatch"], false);
    assert_eq!(accessibility["bounds_mismatch_count"], 0);

    let button = &accessibility["elements"][1];
    let parsed = read_element_observation_bounds(button).expect("enriched button bounds");
    assert_eq!(
        parsed,
        ElementObservationBounds {
            bounds_observation: ObservationRect {
                x: 50.0,
                y: 40.0,
                width: 120.0,
                height: 40.0,
            },
            center_observation: ObservationPoint { x: 110.0, y: 60.0 },
            bounds_confidence: BoundsConfidence::High,
            bounds_coordinate_mismatch: false,
            bounds_estimated_scale: None,
        }
    );
    assert!(button.get("bounds_estimated_scale").is_none());
}

#[rstest]
fn downscaled_observation_maps_elements_into_png_pixel_space() {
    let mut accessibility = json!({
        "elements": [
            {
                "element_index": 0,
                "depth": 0,
                "offscreen": false,
                "bounds": {"x": 100, "y": 50, "width": 2808, "height": 2106}
            },
            {
                "element_index": 1,
                "depth": 1,
                "offscreen": false,
                "bounds": {"x": 300, "y": 450, "width": 400, "height": 200}
            }
        ]
    });

    enrich_accessibility_elements_for_space(&mut accessibility, [100, 50, 2808, 2106], 1404, 1053);

    let elem = read_element_observation_bounds(&accessibility["elements"][1]).unwrap();
    assert_eq!(
        elem.bounds_observation,
        ObservationRect {
            x: 100.0,
            y: 200.0,
            width: 200.0,
            height: 100.0,
        }
    );
    assert_eq!(
        elem.center_observation,
        ObservationPoint { x: 200.0, y: 250.0 }
    );
    assert_eq!(elem.bounds_confidence, BoundsConfidence::High);
    assert!(!elem.bounds_coordinate_mismatch);
}

#[rstest]
fn mixed_scale_qt_and_embedded_webview_flags_only_webview_subtree() {
    // Reproduces Issue #493: 1404x1053 native Qt window at 150% DPI hosting a
    // 1:1 native side navigation and a 1.5x-scaled Qt WebEngine subtree.
    let mut accessibility = json!({
        "element_bounds_coordinate_space": "virtual_desktop",
        "elements": [
            {
                "element_index": 0,
                "depth": 0,
                "role": "Window",
                "name": "Qt App",
                "offscreen": false,
                "bounds": {"x": 0, "y": 0, "width": 1404, "height": 1053}
            },
            {
                "element_index": 1,
                "depth": 1,
                "role": "Pane",
                "name": "SideNav",
                "offscreen": false,
                "bounds": {"x": 0, "y": 0, "width": 204, "height": 1053}
            },
            {
                "element_index": 2,
                "depth": 2,
                "role": "Button",
                "name": "Projects",
                "offscreen": false,
                "bounds": {"x": 12, "y": 60, "width": 180, "height": 40}
            },
            {
                "element_index": 3,
                "depth": 1,
                "role": "Pane",
                "name": "WebViewHost",
                "offscreen": false,
                "bounds": {"x": 204, "y": 141, "width": 1200, "height": 912}
            },
            {
                "element_index": 4,
                "depth": 2,
                "role": "Document",
                "name": "EmbeddedWebEngine",
                "offscreen": false,
                "bounds": {"x": 204, "y": 141, "width": 1800, "height": 1368}
            },
            {
                "element_index": 5,
                "depth": 3,
                "role": "Button",
                "name": "CardInWebView",
                "offscreen": false,
                "bounds": {"x": 300, "y": 240, "width": 300, "height": 180}
            }
        ]
    });

    enrich_accessibility_elements_for_space(&mut accessibility, [0, 0, 1404, 1053], 1404, 1053);

    assert_eq!(accessibility["bounds_coordinate_mismatch"], true);
    assert_eq!(accessibility["bounds_mismatch_count"], 2);

    // Root, native SideNav, native Projects button, and native WebViewHost stay high confidence.
    for index in [0usize, 1, 2, 3] {
        let info = read_element_observation_bounds(&accessibility["elements"][index]).unwrap();
        assert_eq!(info.bounds_confidence, BoundsConfidence::High);
        assert!(!info.bounds_coordinate_mismatch);
    }

    // Embedded WebEngine Document and its small child card are both flagged low confidence at ~1.5x.
    for index in [4usize, 5] {
        let info = read_element_observation_bounds(&accessibility["elements"][index]).unwrap();
        assert_eq!(info.bounds_confidence, BoundsConfidence::Low);
        assert!(info.bounds_coordinate_mismatch);
        assert_eq!(info.bounds_estimated_scale, Some(1.5));
    }
}

#[rstest]
fn webview_host_with_multiple_overflowing_columns_flags_host_and_keeps_native_siblings_high() {
    let mut accessibility = json!({
        "elements": [
            {
                "element_index": 0,
                "depth": 0,
                "offscreen": false,
                "bounds": {"x": 0, "y": 0, "width": 1404, "height": 1053}
            },
            {
                "element_index": 1,
                "depth": 1,
                "offscreen": false,
                "bounds": {"x": 0, "y": 0, "width": 204, "height": 1053}
            },
            {
                "element_index": 2,
                "depth": 1,
                "offscreen": false,
                "bounds": {"x": 204, "y": 0, "width": 1200, "height": 1053}
            },
            {
                "element_index": 3,
                "depth": 2,
                "offscreen": false,
                "bounds": {"x": 204, "y": 0, "width": 600, "height": 1368}
            },
            {
                "element_index": 4,
                "depth": 2,
                "offscreen": false,
                "bounds": {"x": 804, "y": 0, "width": 600, "height": 1368}
            },
            {
                "element_index": 5,
                "depth": 2,
                "offscreen": false,
                "bounds": {"x": 1404, "y": 0, "width": 600, "height": 1368}
            }
        ]
    });

    enrich_accessibility_elements_for_space(&mut accessibility, [0, 0, 1404, 1053], 1404, 1053);

    assert_eq!(
        read_element_observation_bounds(&accessibility["elements"][1])
            .unwrap()
            .bounds_confidence,
        BoundsConfidence::High
    );
    for index in [2usize, 3, 4, 5] {
        let info = read_element_observation_bounds(&accessibility["elements"][index]).unwrap();
        assert_eq!(info.bounds_confidence, BoundsConfidence::Low);
        assert!(info.bounds_coordinate_mismatch);
        assert!(info.bounds_estimated_scale.is_some_and(|scale| scale > 1.2));
    }
}

#[rstest]
fn narrow_embedded_webview_overflowing_fitting_parent_is_flagged() {
    let mut accessibility = json!({
        "elements": [
            {
                "element_index": 0,
                "depth": 0,
                "offscreen": false,
                "bounds": {"x": 0, "y": 0, "width": 1404, "height": 1053}
            },
            {
                "element_index": 1,
                "depth": 1,
                "offscreen": false,
                "bounds": {"x": 100, "y": 100, "width": 400, "height": 600}
            },
            {
                "element_index": 2,
                "depth": 2,
                "offscreen": false,
                "bounds": {"x": 100, "y": 100, "width": 600, "height": 900}
            },
            {
                "element_index": 3,
                "depth": 3,
                "offscreen": false,
                "bounds": {"x": 150, "y": 200, "width": 120, "height": 40}
            }
        ]
    });

    enrich_accessibility_elements_for_space(&mut accessibility, [0, 0, 1404, 1053], 1404, 1053);

    assert_eq!(
        read_element_observation_bounds(&accessibility["elements"][1])
            .unwrap()
            .bounds_confidence,
        BoundsConfidence::High
    );
    for index in [2usize, 3] {
        let info = read_element_observation_bounds(&accessibility["elements"][index]).unwrap();
        assert_eq!(info.bounds_confidence, BoundsConfidence::Low);
        assert!(info.bounds_coordinate_mismatch);
        assert_eq!(info.bounds_estimated_scale, Some(1.5));
    }
}

#[rstest]
fn whole_tree_logical_dpi_mismatch_flags_entire_tree_with_estimated_scale() {
    let mut accessibility = json!({
        "elements": [
            {
                "element_index": 0,
                "depth": 0,
                "offscreen": false,
                "bounds": {"x": 0, "y": 0, "width": 936, "height": 702}
            },
            {
                "element_index": 1,
                "depth": 1,
                "offscreen": false,
                "bounds": {"x": 20, "y": 30, "width": 100, "height": 40}
            }
        ]
    });

    enrich_accessibility_elements_for_space(&mut accessibility, [0, 0, 1404, 1053], 1404, 1053);

    assert_eq!(accessibility["bounds_coordinate_mismatch"], true);
    assert_eq!(accessibility["bounds_mismatch_count"], 2);
    for index in [0usize, 1] {
        let info = read_element_observation_bounds(&accessibility["elements"][index]).unwrap();
        assert_eq!(info.bounds_confidence, BoundsConfidence::Low);
        assert!(info.bounds_coordinate_mismatch);
        assert_eq!(info.bounds_estimated_scale, Some(0.67));
    }
}

#[rstest]
fn scrollable_vertical_list_does_not_trigger_false_positive_mismatch() {
    let mut accessibility = json!({
        "elements": [
            {
                "element_index": 0,
                "depth": 0,
                "offscreen": false,
                "bounds": {"x": 0, "y": 0, "width": 1404, "height": 1053}
            },
            {
                "element_index": 1,
                "depth": 1,
                "offscreen": false,
                "bounds": {"x": 200, "y": 50, "width": 1000, "height": 950}
            },
            {
                "element_index": 2,
                "depth": 2,
                "offscreen": false,
                "bounds": {"x": 210, "y": 60, "width": 980, "height": 40}
            },
            {
                "element_index": 3,
                "depth": 2,
                "offscreen": true,
                "bounds": {"x": 210, "y": 1500, "width": 980, "height": 40}
            }
        ]
    });

    enrich_accessibility_elements_for_space(&mut accessibility, [0, 0, 1404, 1053], 1404, 1053);

    assert_eq!(accessibility["bounds_coordinate_mismatch"], false);
    assert_eq!(accessibility["bounds_mismatch_count"], 0);
}

#[rstest]
fn array_bounds_and_invalid_bounds_are_handled_gracefully() {
    let mut accessibility = json!({
        "elements": [
            {
                "element_index": 0,
                "depth": 0,
                "offscreen": false,
                "bounds": [10, 20, 800, 600]
            },
            {
                "element_index": 1,
                "depth": 1,
                "offscreen": false,
                "bounds": {"x": 10, "y": 20, "width": 0, "height": 40}
            },
            {
                "element_index": 2,
                "depth": 1,
                "offscreen": false,
                "bounds": null
            },
            {
                "element_index": 3,
                "depth": 1,
                "offscreen": false,
                "bounds": {"x": 950, "y": 700, "width": 60, "height": 30}
            }
        ]
    });

    enrich_accessibility_elements_for_space(&mut accessibility, [10, 20, 800, 600], 800, 600);

    let root = read_element_observation_bounds(&accessibility["elements"][0]).unwrap();
    assert_eq!(root.bounds_confidence, BoundsConfidence::High);
    assert_eq!(
        root.bounds_observation,
        ObservationRect {
            x: 0.0,
            y: 0.0,
            width: 800.0,
            height: 600.0,
        }
    );

    assert!(
        accessibility["elements"][1]
            .get("bounds_observation")
            .is_none()
    );
    assert!(
        accessibility["elements"][2]
            .get("bounds_observation")
            .is_none()
    );

    // Element 3 is non-offscreen and its center lies outside source_rect.
    let outside = read_element_observation_bounds(&accessibility["elements"][3]).unwrap();
    assert_eq!(outside.bounds_confidence, BoundsConfidence::Low);
    assert!(outside.bounds_coordinate_mismatch);
}

#[rstest]
fn observation_coordinate_space_labels_physical_source_rect_and_dpi_scale() {
    let observation = ComputerUseObservation {
        observation_id: "obs-1".into(),
        window_handle: 42,
        process_id: 7,
        window_title: "Qt App".into(),
        width: 1404,
        height: 1053,
        source_rect: [100, 200, 1404, 1053],
        capture_backend: "dcc-cua-wgc-exact-window".into(),
        capture_provenance: json!({
            "pixels_captured": true,
            "window_dpi": 144,
        }),
        session_id: "session-1".into(),
    };

    let space = observation.coordinate_space();
    assert_eq!(space["kind"], BOUNDS_OBSERVATION_COORDINATE_SPACE);
    assert_eq!(
        space["source_rect_coordinate_space"],
        PHYSICAL_DESKTOP_COORDINATE_SPACE
    );
    assert_eq!(space["window_dpi"], 144);
    assert_eq!(space["dpi_scale"], 1.5);
}

#[rstest]
#[case::inside(300.0, 230.0, 1000, 800, true)]
#[case::origin(0.0, 0.0, 1000, 800, true)]
#[case::last_column(999.0, 799.0, 1000, 800, true)]
#[case::negative_x(-5.0, 230.0, 1000, 800, false)]
#[case::negative_y(230.0, -1.0, 1000, 800, false)]
#[case::right_edge(1000.0, 230.0, 1000, 800, false)]
#[case::bottom_edge(230.0, 800.0, 1000, 800, false)]
#[case::nan(f64::NAN, 230.0, 1000, 800, false)]
#[case::infinity(f64::INFINITY, 230.0, 1000, 800, false)]
#[case::zero_width(10.0, 10.0, 0, 800, false)]
fn observation_point_in_image_accepts_only_finite_in_bounds_points(
    #[case] x: f64,
    #[case] y: f64,
    #[case] width: u32,
    #[case] height: u32,
    #[case] expected: bool,
) {
    assert_eq!(
        observation_point_in_image(ObservationPoint { x, y }, width, height),
        expected
    );
}

#[rstest]
fn high_confidence_center_in_out_of_bounds_margin_is_parsed_but_not_image_usable() {
    let mut accessibility = json!({
        "elements": [
            {
                "element_index": 0,
                "depth": 0,
                "bounds": {"x": 100.0, "y": 200.0, "width": 1000.0, "height": 800.0}
            },
            {
                "element_index": 1,
                "depth": 1,
                "bounds": {"x": 85.0, "y": 400.0, "width": 20.0, "height": 60.0}
            }
        ]
    });
    enrich_accessibility_elements_for_space(&mut accessibility, [100, 200, 1000, 800], 1000, 800);

    let parsed = read_element_observation_bounds(&accessibility["elements"][1])
        .expect("enriched element bounds");
    assert_eq!(parsed.bounds_confidence, BoundsConfidence::High);
    assert_eq!(
        parsed.center_observation,
        ObservationPoint { x: -5.0, y: 230.0 }
    );
    assert!(!observation_point_in_image(
        parsed.center_observation,
        1000,
        800
    ));
}
