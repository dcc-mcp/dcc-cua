use super::*;
use dcc_cua_protocol::guide::RegionBounds;

fn state() -> ExactWindowNativeState {
    ExactWindowNativeState {
        process_id: 42,
        window_handle: 7,
        bounds: Some([0, 0, 1080, 720]),
        visible_bounds: Some([0, 0, 1080, 720]),
        dpi: 96,
        visible: true,
        minimized: false,
        maximized: false,
        foreground: true,
        instance: dcc_cua_platform_windows::ExactWindowPixelInstanceEvidence {
            process_creation_time_100ns: 1,
            window_thread_id: 2,
            window_class_hash: 3,
            owner_window_handle: 0,
        },
    }
}

fn selection() -> RegionSelection {
    RegionSelection {
        region_ref: "nonce".into(),
        user_confirmed: true,
        bounds: RegionBounds {
            x: 320,
            y: 260,
            width: 550,
            height: 280,
        },
    }
}

#[test]
fn region_lease_refuses_replay_expiry_focus_and_generation_changes() {
    let now = Instant::now();
    let fresh = || Lease::Pending {
        reference: "nonce".into(),
        expires: now + SELECTION_TTL,
        state: state(),
        generation: 3,
        layout: (),
    };
    for reason in [
        "ok",
        "expired",
        "not_confirmed",
        "wrong_ref",
        "dpi",
        "focus",
        "process",
        "interrupt",
        "move",
    ] {
        let mut grant = fresh();
        let mut request = selection();
        let mut current = state();
        let mut epoch = 3;
        let mut time = now;
        match reason {
            "expired" => time += SELECTION_TTL,
            "not_confirmed" => request.user_confirmed = false,
            "wrong_ref" => request.region_ref = "other".into(),
            "dpi" => current.dpi = 144,
            "focus" => current.foreground = false,
            "process" => current.instance.process_creation_time_100ns += 1,
            "interrupt" => epoch += 1,
            "move" => current.bounds = Some([1, 0, 1080, 720]),
            _ => {}
        }
        assert_eq!(
            grant.take().claim(&request, current, epoch, time).is_some(),
            reason == "ok"
        );
        assert!(grant.take().claim(&selection(), state(), 3, now).is_none());
    }
}

#[test]
fn region_never_publishes_pixels_text_or_action_evidence() {
    let b = selection().bounds;
    assert_eq!(
        publish(Outcome::Hint(b)),
        json!({"ok":true,"status":"hint_only","coordinate_space":"physical_desktop_pixels",
        "bounds":b,"click_allowed":false,"automatic_retry":false})
    );
    for result in [
        Outcome::Missing,
        Outcome::Ambiguous,
        Outcome::Unavailable,
        Outcome::Refused,
    ] {
        let value = publish(result);
        assert_eq!(value["ok"], false);
        assert_eq!(value["automatic_retry"], false);
        assert_eq!(value["click_allowed"], false);
        assert_eq!(value.as_object().unwrap().len(), 4);
    }
}
