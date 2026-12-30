use super::*;
use rstest::rstest;

#[rstest]
fn controller_tag_is_nonzero_and_stable() {
    let first = controller_pointer_provenance_tag();
    let second = controller_pointer_provenance_tag();
    assert_ne!(first, 0);
    assert_eq!(first, second);
}

#[rstest]
fn provenance_distinguishes_controller_physical_and_remote() {
    let tag = 0x1234_5678;

    assert_eq!(
        classify_provenance(LLMHF_INJECTED, tag, tag),
        PointerEventProvenance::ControllerInjected
    );
    assert_eq!(
        classify_provenance(0, 0, tag),
        PointerEventProvenance::HumanPhysical
    );
    // Remote/RDP human input often carries LLMHF_INJECTED without our tag.
    assert_eq!(
        classify_provenance(LLMHF_INJECTED, 0, tag),
        PointerEventProvenance::UnknownOrRemote
    );
    // Lower-IL injected event must always yield even if tag matches.
    assert_eq!(
        classify_provenance(LLMHF_INJECTED | LLMHF_LOWER_IL_INJECTED, tag, tag),
        PointerEventProvenance::UnknownOrRemote
    );
    // Zero expected tag never matches.
    assert_eq!(
        classify_provenance(LLMHF_INJECTED, 0, 0),
        PointerEventProvenance::UnknownOrRemote
    );
}

#[rstest]
fn classify_mouse_tracks_human_buttons_and_ignores_controller_buttons() {
    let tag = 0xCAFE_BABE;
    let empty = PointerButtonMask::EMPTY;

    let ctrl_down = classify_mouse_message(WM_LBUTTONDOWN, 0, LLMHF_INJECTED, tag, tag, empty)
        .expect("left down should classify");
    assert_eq!(
        ctrl_down.provenance,
        PointerEventProvenance::ControllerInjected
    );
    assert!(ctrl_down.held_buttons.is_empty());

    let human_down = classify_mouse_message(WM_LBUTTONDOWN, 0, 0, 0, tag, empty)
        .expect("physical left down should classify");
    assert_eq!(human_down.provenance, PointerEventProvenance::HumanPhysical);
    assert_eq!(human_down.held_buttons.bits(), PointerButton::Left.bit());

    let human_x2_down = classify_mouse_message(
        WM_XBUTTONDOWN,
        u32::from(XBUTTON2) << 16,
        LLMHF_INJECTED,
        0,
        tag,
        human_down.held_buttons,
    )
    .expect("remote xbutton2 down should classify");
    assert_eq!(
        human_x2_down.provenance,
        PointerEventProvenance::UnknownOrRemote
    );
    assert_eq!(
        human_x2_down.held_buttons.bits(),
        PointerButton::Left.bit() | PointerButton::X2.bit()
    );

    let human_left_up =
        classify_mouse_message(WM_LBUTTONUP, 0, 0, 0, tag, human_x2_down.held_buttons)
            .expect("left up should classify");
    assert_eq!(human_left_up.held_buttons.bits(), PointerButton::X2.bit());

    let human_x2_up = classify_mouse_message(
        WM_XBUTTONUP,
        u32::from(XBUTTON2) << 16,
        0,
        0,
        tag,
        human_left_up.held_buttons,
    )
    .expect("x2 up should classify");
    assert!(human_x2_up.held_buttons.is_empty());
}

#[rstest]
fn classify_mouse_supports_move_and_wheel_and_ignores_unknown() {
    let tag = 42;
    let move_ev = classify_mouse_message(WM_MOUSEMOVE, 0, 0, 0, tag, PointerButtonMask::EMPTY)
        .expect("move should classify");
    assert_eq!(move_ev.kind, PointerActivityKind::Move);

    let wheel_ev = classify_mouse_message(WM_MOUSEWHEEL, 120, 0, 0, tag, PointerButtonMask::EMPTY)
        .expect("wheel should classify");
    assert_eq!(wheel_ev.kind, PointerActivityKind::Wheel);

    assert!(classify_mouse_message(0xFFFF, 0, 0, 0, tag, PointerButtonMask::EMPTY).is_none());
}

#[rstest]
fn human_motion_requires_a_meaningful_path_and_direction_change() {
    let mut motion = HumanMotion::default();
    assert!(!motion.observe((0, 0), PointerActivityKind::Move));
    assert!(!motion.observe((12, 0), PointerActivityKind::Move));
    assert!(!motion.observe((28, 4), PointerActivityKind::Move));
    assert!(motion.observe((70, 40), PointerActivityKind::Move));
}

#[rstest]
fn clear_observer_global_state_does_not_clobber_replacement_observer() {
    let id_a = NEXT_OBSERVER_ID.fetch_add(1, Ordering::Relaxed);
    let id_b = NEXT_OBSERVER_ID.fetch_add(1, Ordering::Relaxed);
    let (tx_b, _rx_b) = mpsc::sync_channel(1);
    let running_b = Arc::new(AtomicBool::new(true));
    let failed_b = Arc::new(AtomicBool::new(false));

    OBSERVER_RUNNING_ID.store(id_b, Ordering::Release);
    {
        let mut slot = active_slot()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *slot = Some(ObserverDispatch {
            id: id_b,
            event_tx: tx_b,
            expected_tag: 1,
            held_buttons: PointerButtonMask::EMPTY,
            motion: HumanMotion::default(),
            running: running_b,
            handoff_failed: failed_b,
        });
    }

    // Stale cleanup for observer A must leave observer B intact.
    clear_observer_global_state(id_a);
    assert_eq!(OBSERVER_RUNNING_ID.load(Ordering::Acquire), id_b);
    assert!(
        active_slot()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
            .is_some_and(|d| d.id == id_b)
    );

    // Matching cleanup releases observer B.
    clear_observer_global_state(id_b);
    assert_eq!(OBSERVER_RUNNING_ID.load(Ordering::Acquire), 0);
    assert!(
        active_slot()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_none()
    );
}

#[rstest]
fn human_motion_accumulates_sub_threshold_1px_steps() {
    let mut motion = HumanMotion::default();
    let mut triggered = false;
    for x in 0..=100 {
        if motion.observe((x, 0), PointerActivityKind::Move) {
            triggered = true;
            break;
        }
    }
    assert!(
        triggered,
        "1px/tick slow pointer movement should accumulate past the meaningful threshold"
    );
}
