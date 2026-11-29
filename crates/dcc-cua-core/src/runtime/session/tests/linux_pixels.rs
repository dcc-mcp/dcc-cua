use super::*;
use rstest::rstest;
use x11rb::connection::Connection as _;
use x11rb::protocol::shape::{ConnectionExt as _, SK, SO};
use x11rb::protocol::xproto::{
    AtomEnum, ChangeWindowAttributesAux, ClipOrdering, ConfigureWindowAux, ConnectionExt as _,
    CreateWindowAux, PropMode, Rectangle, WindowClass,
};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

#[rstest]
#[tokio::test]
async fn linux_pixels_read_only_gates_do_not_dispatch() {
    let (mut session, calls) = counting_session();
    session.pixel_observation_route = Some(PixelObservationRoute::ExplicitPixelsOnly);
    for error in [
        session.require_observed_input_available().unwrap_err(),
        session
            .require_observed_window_activation_available()
            .unwrap_err(),
        session.activate().await.unwrap_err(),
        session
            .call_bound_tool_without_refresh("get_session_state", json!({}))
            .await
            .unwrap_err(),
        session
            .call_mutating_bound_tool_without_refresh("bring_to_front", json!({}))
            .await
            .unwrap_err(),
    ] {
        assert_eq!(error.code, ComputerUseErrorCode::BackendUnavailable);
        assert_eq!(
            structured_error_details(&error).input_sent,
            Some(ComputerUseInputState::NotSent)
        );
    }
    assert_eq!(calls.load(AtomicOrdering::SeqCst), 0);
}

struct Fixture {
    connection: RustConnection,
    root: u32,
    window: u32,
}
impl Fixture {
    fn new() -> Self {
        let (connection, screen) =
            x11rb::connect(None).expect("CI must supply an authenticated Xvfb display");
        let root = connection.setup().roots[screen].root;
        let window = connection.generate_id().unwrap();
        let fixture = Self {
            connection,
            root,
            window,
        };
        fixture.create(window, 20, 20, 0xff0000);
        fixture
    }
    fn create(&self, window: u32, x: i16, y: i16, color: u32) {
        self.connection
            .create_window(
                x11rb::COPY_DEPTH_FROM_PARENT,
                window,
                self.root,
                x,
                y,
                80,
                60,
                0,
                WindowClass::INPUT_OUTPUT,
                0,
                &CreateWindowAux::new().background_pixel(color),
            )
            .unwrap()
            .check()
            .unwrap();
        let atom = self
            .connection
            .intern_atom(false, b"_NET_WM_PID")
            .unwrap()
            .reply()
            .unwrap()
            .atom;
        self.connection
            .change_property32(
                PropMode::REPLACE,
                window,
                atom,
                AtomEnum::CARDINAL,
                &[std::process::id()],
            )
            .unwrap()
            .check()
            .unwrap();
        self.connection.map_window(window).unwrap().check().unwrap();
        self.sync();
    }
    fn sync(&self) {
        self.connection.get_input_focus().unwrap().reply().unwrap();
    }
    fn focus_child(connection: &RustConnection, parent: u32) -> u32 {
        let child = connection.generate_id().unwrap();
        connection
            .create_window(
                0,
                child,
                parent,
                -1,
                -1,
                1,
                1,
                0,
                WindowClass::INPUT_ONLY,
                0,
                &CreateWindowAux::new(),
            )
            .unwrap()
            .check()
            .unwrap();
        connection.map_window(child).unwrap().check().unwrap();
        child
    }
    fn scope(&self) -> ComputerUseTargetScope {
        ComputerUseTargetScope {
            process_id: Some(std::process::id()),
            window_handle: Some(u64::from(self.window)),
            window_title: None,
        }
    }
}

#[rstest]
#[case(false)]
#[case(true)]
#[tokio::test]
#[ignore = "requires a private authenticated Xvfb display"]
async fn linux_pixels_native_interruption_preserves_pre_dispatch_details(
    #[case] after_input: bool,
) {
    use x11rb::protocol::xproto::{ConnectionExt as _, EventMask, InputFocus};

    let fixture = Fixture::new();
    fixture
        .connection
        .change_window_attributes(
            fixture.window,
            &ChangeWindowAttributesAux::new().event_mask(EventMask::KEY_RELEASE),
        )
        .unwrap()
        .check()
        .unwrap();
    fixture
        .connection
        .set_input_focus(InputFocus::PARENT, fixture.window, x11rb::CURRENT_TIME)
        .unwrap()
        .check()
        .unwrap();
    let (mut session, calls) = counting_session();
    session.active = false;
    session.scope = fixture.scope();
    session.live_observation = None;
    eprintln!(
        "provider=dcc-cua runtime={} pid={} hwnd={}",
        env!("CARGO_PKG_VERSION"),
        std::process::id(),
        fixture.window
    );
    session.start_pixels_only().await.unwrap();
    let lease = Arc::new(crate::RecordingAuthorization::new(u64::MAX));
    session
        .enable_guarded_unix_input(lease.clone())
        .await
        .unwrap();
    let snapshot = session.screenshot_pixels_only().await.unwrap();
    let action = serde_json::from_value(json!({
        "action": "key_sequence",
        "keys": ["A", "B"],
        "delay_ms": if after_input { 400 } else { 0 },
        "observation_id": snapshot.observation.observation_id
    }))
    .unwrap();
    let outcome =
        crate::runtime::unix_pixels::operate(session.unix_pixels.clone().unwrap(), move |bound| {
            bound.guarded_action(
                action,
                snapshot.observation,
                Instant::now() + Duration::from_secs(5),
                dcc_cua_interrupt::interrupt_generation(),
                Arc::new(std::sync::atomic::AtomicBool::new(!after_input)),
            )
        });
    let revoke = async {
        if after_input {
            let until = Instant::now() + Duration::from_secs(3);
            loop {
                if fixture
                    .connection
                    .poll_for_event()
                    .unwrap()
                    .is_some_and(|event| matches!(event, x11rb::protocol::Event::KeyRelease(_)))
                {
                    break;
                }
                assert!(
                    Instant::now() < until,
                    "the first chord was never delivered"
                );
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        }
        lease.revoke();
    };
    let (error, ()) = tokio::join!(outcome, revoke);
    let error = error.unwrap_err();
    let details = structured_error_details(&error);
    assert_eq!(
        error.code,
        if after_input {
            ComputerUseErrorCode::InvalidAction
        } else {
            ComputerUseErrorCode::UserInterrupted
        }
    );
    assert_eq!(
        details.phase,
        Some(if after_input {
            ComputerUseErrorPhase::ActionDispatch
        } else {
            ComputerUseErrorPhase::PreDispatch
        })
    );
    assert_eq!(details.action_attempted, Some(after_input));
    assert_eq!(
        details.input_sent,
        Some(if after_input {
            ComputerUseInputState::Unknown
        } else {
            ComputerUseInputState::NotSent
        })
    );
    assert_eq!(
        details.completion,
        Some(if after_input {
            ComputerUseCompletionState::Unknown
        } else {
            ComputerUseCompletionState::Known
        })
    );
    assert_eq!(details.effect_unknown, Some(after_input));
    assert_eq!(details.blind_retry, Some(false));
    assert_eq!(details.fresh_observation_required, Some(true));
    assert!(session.stop().await.unwrap().success);
    assert_eq!(calls.load(AtomicOrdering::SeqCst), 0);
}

#[rstest]
#[case("focus", Some(ComputerUseErrorCode::TargetUnavailable))]
#[case("focus_return", Some(ComputerUseErrorCode::TargetUnavailable))]
#[case("focus_return_grab", Some(ComputerUseErrorCode::TargetUnavailable))]
#[case("grab", None)]
#[case("child_focus", Some(ComputerUseErrorCode::TargetUnavailable))]
#[case("cover", Some(ComputerUseErrorCode::CaptureFailed))]
#[case("revoke", Some(ComputerUseErrorCode::InvalidAction))]
#[case("escape", Some(ComputerUseErrorCode::UserInterrupted))]
#[case("modifier", Some(ComputerUseErrorCode::InvalidAction))]
#[case("lock", Some(ComputerUseErrorCode::InvalidAction))]
#[case("keymap", Some(ComputerUseErrorCode::InvalidAction))]
#[tokio::test]
#[ignore = "requires a private authenticated Xvfb display"]
async fn linux_pixels_native_sequence_revalidates_after_delivered_prefix(
    #[case] cause: &'static str,
    #[case] expected: Option<ComputerUseErrorCode>,
    #[values("key_sequence", "drag")] operation: &str,
    #[values(false, true)] child_focus: bool,
) {
    use x11rb::protocol::Event;
    use x11rb::protocol::xproto::{
        GrabMode, GrabStatus, InputFocus, KEY_PRESS_EVENT, KEY_RELEASE_EVENT,
    };
    use x11rb::protocol::xtest::ConnectionExt as _;

    let fixture = Fixture::new();
    let other = fixture.connection.generate_id().unwrap();
    fixture.create(other, 180, 20, 0);
    let child = Fixture::focus_child(&fixture.connection, fixture.window);
    let receiver = if child_focus { child } else { fixture.window };
    fixture
        .connection
        .set_input_focus(InputFocus::PARENT, receiver, x11rb::CURRENT_TIME)
        .unwrap()
        .check()
        .unwrap();
    let lease = Arc::new(crate::RecordingAuthorization::new(u64::MAX));
    let (mut session, _) = counting_session();
    session.active = false;
    session.scope = fixture.scope();
    session.live_observation = None;
    eprintln!(
        "provider=dcc-cua runtime={} pid={} hwnd={}",
        env!("CARGO_PKG_VERSION"),
        std::process::id(),
        fixture.window
    );
    session.start_pixels_only().await.unwrap();
    session
        .enable_guarded_unix_input(lease.clone())
        .await
        .unwrap();
    let snapshot = session.screenshot_pixels_only().await.unwrap();
    let mut fields = if operation == "drag" {
        json!({"path":[{"x":5,"y":5},{"x":55,"y":35}],"duration_ms":600,"steps":2})
    } else {
        json!({"keys":["A","B"],"delay_ms":200})
    };
    fields["action"] = json!(operation);
    fields["input_kind"] = json!("raw_input");
    fields["intent"] = json!("ordinary_edit");
    fields["delivery_mode"] = json!("foreground");
    fields["observation_id"] = json!(snapshot.observation.observation_id);
    let action = serde_json::from_value(fields).unwrap();
    let baseline = fixture
        .connection
        .query_tree(fixture.root)
        .unwrap()
        .reply()
        .unwrap()
        .children;
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut held_modifier = None;
    let mut original_keymap = None;
    let intervene = async {
        loop {
            let recipient = match fixture.connection.poll_for_event().unwrap() {
                Some(Event::KeyRelease(key)) if operation == "key_sequence" => Some(key.event),
                Some(Event::ButtonPress(down)) if operation == "drag" => Some(down.event),
                _ => None,
            };
            if let Some(window) = recipient {
                assert_eq!(
                    window,
                    if operation == "key_sequence" {
                        receiver
                    } else {
                        fixture.window
                    }
                );
                break;
            }
            assert!(
                Instant::now() < deadline,
                "initial input was never delivered"
            );
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        assert_eq!(
            fixture
                .connection
                .query_tree(fixture.root)
                .unwrap()
                .reply()
                .unwrap()
                .children
                .len(),
            baseline.len() + 4
        );
        match cause {
            "focus_return" | "focus_return_grab" | "grab" => {
                fixture.connection.grab_server().unwrap().check().unwrap();
                if cause != "focus_return" {
                    let reply = fixture
                        .connection
                        .grab_keyboard(
                            false,
                            other,
                            x11rb::CURRENT_TIME,
                            GrabMode::ASYNC,
                            GrabMode::ASYNC,
                        )
                        .unwrap()
                        .reply()
                        .unwrap();
                    assert_eq!(reply.status, GrabStatus::SUCCESS);
                }
                if cause != "grab" {
                    for focus in [other, receiver] {
                        fixture
                            .connection
                            .set_input_focus(InputFocus::PARENT, focus, x11rb::CURRENT_TIME)
                            .unwrap()
                            .check()
                            .unwrap();
                    }
                }
                if cause != "focus_return" {
                    fixture
                        .connection
                        .ungrab_keyboard(x11rb::CURRENT_TIME)
                        .unwrap()
                        .check()
                        .unwrap();
                }
                fixture.connection.ungrab_server().unwrap().check().unwrap();
            }
            "focus" => fixture
                .connection
                .set_input_focus(InputFocus::PARENT, other, x11rb::CURRENT_TIME)
                .unwrap()
                .check()
                .unwrap(),
            "child_focus" => {
                let changed = if child_focus { fixture.window } else { child };
                fixture
                    .connection
                    .set_input_focus(InputFocus::PARENT, changed, x11rb::CURRENT_TIME)
                    .unwrap()
                    .check()
                    .unwrap();
            }
            "cover" => fixture
                .connection
                .configure_window(other, &ConfigureWindowAux::new().x(20).y(20))
                .unwrap()
                .check()
                .unwrap(),
            "revoke" => lease.revoke(),
            "keymap" => {
                let first = fixture.connection.setup().min_keycode;
                let count = fixture.connection.setup().max_keycode - first + 1;
                let map = fixture
                    .connection
                    .get_keyboard_mapping(first, count)
                    .unwrap()
                    .reply()
                    .unwrap();
                let mut changed = map.keysyms.clone();
                let escape = changed.iter().position(|symbol| *symbol == 0xff1b).unwrap();
                changed[escape] = 0xffc9;
                fixture
                    .connection
                    .change_keyboard_mapping(count, first, map.keysyms_per_keycode, &changed)
                    .unwrap()
                    .check()
                    .unwrap();
                original_keymap = Some((first, count, map));
            }
            "escape" | "modifier" | "lock" => {
                let first = fixture.connection.setup().min_keycode;
                let count = fixture.connection.setup().max_keycode - first + 1;
                let map = fixture
                    .connection
                    .get_keyboard_mapping(first, count)
                    .unwrap()
                    .reply()
                    .unwrap();
                let symbol = match (cause, operation) {
                    ("escape", _) => 0xff1b,
                    ("lock", _) | (_, "key_sequence") => 0xffe5,
                    _ => 0xffe1,
                };
                let keycode = first
                    + map
                        .keysyms
                        .chunks_exact(usize::from(map.keysyms_per_keycode))
                        .position(|keys| keys[0] == symbol)
                        .unwrap() as u8;
                let kinds = if cause == "escape" {
                    &[KEY_PRESS_EVENT, KEY_RELEASE_EVENT][..]
                } else {
                    held_modifier = Some(keycode);
                    &[KEY_PRESS_EVENT][..]
                };
                for &kind in kinds {
                    fixture
                        .connection
                        .xtest_fake_input(kind, keycode, 0, fixture.root, 0, 0, 0)
                        .unwrap()
                        .check()
                        .unwrap();
                }
            }
            _ => unreachable!(),
        }
    };
    let (result, ()) = tokio::join!(
        session.perform_action_with_deadline(&action, Some(deadline)),
        intervene
    );
    if let Some(keycode) = held_modifier {
        fixture
            .connection
            .xtest_fake_input(KEY_RELEASE_EVENT, keycode, 0, fixture.root, 0, 0, 0)
            .unwrap()
            .check()
            .unwrap();
    }
    if let Some((first, count, map)) = original_keymap {
        fixture
            .connection
            .change_keyboard_mapping(count, first, map.keysyms_per_keycode, &map.keysyms)
            .unwrap()
            .check()
            .unwrap();
    }
    if let Some(expected) = expected {
        let error = result.unwrap_err();
        assert_eq!(error.code, expected);
        assert_eq!(
            structured_error_details(&error).action_attempted,
            Some(true)
        );
        assert_eq!(structured_error_details(&error).blind_retry, Some(false));
    } else {
        result.unwrap();
    }
    assert!(session.stop().await.unwrap().success);
    assert_eq!(
        fixture
            .connection
            .query_tree(fixture.root)
            .unwrap()
            .reply()
            .unwrap()
            .children,
        baseline
    );
    let mut releases = Vec::new();
    let mut continued = Vec::new();
    while let Some(event) = fixture.connection.poll_for_event().unwrap() {
        if let Event::ButtonRelease(up) = &event {
            releases.push((up.event, up.detail, up.event_x, up.event_y));
        }
        match event {
            Event::KeyPress(key) if key.response_type & 0x80 != 0 => {
                continued.push((key.event, "key_press"))
            }
            Event::KeyRelease(key) if key.response_type & 0x80 != 0 => {
                continued.push((key.event, "key_release"))
            }
            Event::MotionNotify(motion) if motion.response_type & 0x80 != 0 => {
                continued.push((motion.event, "motion"))
            }
            _ => {}
        }
    }
    let expected_continued = if expected.is_some() {
        Vec::new()
    } else if operation == "key_sequence" {
        vec![(receiver, "key_press"), (receiver, "key_release")]
    } else {
        vec![(fixture.window, "motion"); 2]
    };
    assert_eq!(continued, expected_continued);
    if operation == "drag" {
        let (x, y) = if expected.is_some() { (5, 5) } else { (55, 35) };
        assert_eq!(releases, [(fixture.window, 1, x, y)]);
        if cause == "lock" {
            let pointer = fixture
                .connection
                .query_pointer(fixture.window)
                .unwrap()
                .reply()
                .unwrap();
            assert_eq!((pointer.win_x, pointer.win_y), (5, 5));
        }
    } else {
        assert!(releases.is_empty());
    }
}

#[rstest]
#[case(true)]
#[case(false)]
#[tokio::test]
#[ignore = "requires a private authenticated Xvfb display"]
async fn linux_pixels_native_click_only_reaches_a_same_client_child(#[case] same_client: bool) {
    use x11rb::protocol::Event;
    use x11rb::protocol::xproto::InputFocus;
    let fixture = Fixture::new();
    let (foreign, _) = x11rb::connect(None).unwrap();
    let creator = if same_client {
        &fixture.connection
    } else {
        &foreign
    };
    let child = creator.generate_id().unwrap();
    creator
        .create_window(
            x11rb::COPY_DEPTH_FROM_PARENT,
            child,
            fixture.window,
            5,
            5,
            20,
            20,
            0,
            WindowClass::INPUT_OUTPUT,
            0,
            &CreateWindowAux::new(),
        )
        .unwrap()
        .check()
        .unwrap();
    creator.map_window(child).unwrap().check().unwrap();
    fixture
        .connection
        .set_input_focus(InputFocus::PARENT, fixture.window, x11rb::CURRENT_TIME)
        .unwrap()
        .check()
        .unwrap();
    let (mut session, _) = counting_session();
    session.active = false;
    session.scope = fixture.scope();
    session.live_observation = None;
    eprintln!(
        "provider=dcc-cua runtime={} pid={} hwnd={}",
        env!("CARGO_PKG_VERSION"),
        std::process::id(),
        fixture.window
    );
    session.start_pixels_only().await.unwrap();
    session
        .enable_guarded_unix_input(Arc::new(crate::RecordingAuthorization::new(u64::MAX)))
        .await
        .unwrap();
    let observation = session.screenshot_pixels_only().await.unwrap().observation;
    let action = ComputerUseAction {
        action: "click".into(),
        x: Some(8.),
        y: Some(9.),
        observation_id: Some(observation.observation_id),
        ..Default::default()
    };
    let result = session
        .perform_action_with_deadline(&action, Some(Instant::now() + Duration::from_secs(3)))
        .await;
    if same_client {
        result.unwrap();
        let mut coordinates = None;
        while let Some(event) = creator.poll_for_event().unwrap() {
            if let Event::ButtonRelease(button) = event {
                coordinates = Some((button.event, button.event_x, button.event_y));
            }
        }
        assert_eq!(coordinates, Some((child, 3, 4)));
    } else {
        let error = result.unwrap_err();
        assert_eq!(
            structured_error_details(&error).input_sent,
            Some(ComputerUseInputState::NotSent)
        );
        assert_eq!(error.code, ComputerUseErrorCode::TargetUnavailable);
    }
    assert!(session.stop().await.unwrap().success);
}

#[rstest]
#[case("move")]
#[case("click")]
#[case("drag")]
#[tokio::test]
#[ignore = "requires a private authenticated Xvfb display"]
async fn linux_pixels_native_held_button_refuses_before_pointer_motion(#[case] operation: &str) {
    use x11rb::protocol::Event;
    use x11rb::protocol::xproto::{BUTTON_PRESS_EVENT, BUTTON_RELEASE_EVENT, InputFocus};
    use x11rb::protocol::xtest::ConnectionExt as _;

    let fixture = Fixture::new();
    fixture
        .connection
        .set_input_focus(InputFocus::PARENT, fixture.window, x11rb::CURRENT_TIME)
        .unwrap()
        .check()
        .unwrap();
    fixture
        .connection
        .warp_pointer(x11rb::NONE, fixture.window, 0, 0, 0, 0, 1, 1)
        .unwrap()
        .check()
        .unwrap();
    let (mut session, _) = counting_session();
    session.active = false;
    session.scope = fixture.scope();
    session.live_observation = None;
    eprintln!(
        "provider=dcc-cua runtime={} pid={} hwnd={}",
        env!("CARGO_PKG_VERSION"),
        std::process::id(),
        fixture.window
    );
    session.start_pixels_only().await.unwrap();
    session
        .enable_guarded_unix_input(Arc::new(crate::RecordingAuthorization::new(u64::MAX)))
        .await
        .unwrap();
    let snapshot = session.screenshot_pixels_only().await.unwrap();
    fixture
        .connection
        .xtest_fake_input(
            BUTTON_PRESS_EVENT,
            1,
            x11rb::CURRENT_TIME,
            fixture.root,
            0,
            0,
            0,
        )
        .unwrap()
        .check()
        .unwrap();
    let mut fields = if operation == "drag" {
        json!({"path":[{"x":5,"y":5},{"x":55,"y":35}],"duration_ms":200,"steps":2})
    } else {
        json!({"x":5,"y":5})
    };
    fields["action"] = json!(operation);
    fields["observation_id"] = json!(snapshot.observation.observation_id);
    let action = serde_json::from_value(fields).unwrap();
    let result = session
        .perform_action_with_deadline(&action, Some(Instant::now() + Duration::from_secs(3)))
        .await;
    fixture
        .connection
        .xtest_fake_input(
            BUTTON_RELEASE_EVENT,
            1,
            x11rb::CURRENT_TIME,
            fixture.root,
            0,
            0,
            0,
        )
        .unwrap()
        .check()
        .unwrap();
    let position = fixture
        .connection
        .query_pointer(fixture.window)
        .unwrap()
        .reply()
        .unwrap();
    let error = result.unwrap_err();
    assert_eq!(error.code, ComputerUseErrorCode::InvalidAction);
    assert_eq!(
        structured_error_details(&error).action_attempted,
        Some(false)
    );
    assert_eq!(
        structured_error_details(&error).input_sent,
        Some(ComputerUseInputState::NotSent)
    );
    assert_eq!((position.win_x, position.win_y), (1, 1));
    while let Some(event) = fixture.connection.poll_for_event().unwrap() {
        let response_type = match event {
            Event::MotionNotify(event) => Some(event.response_type),
            Event::ButtonPress(event) | Event::ButtonRelease(event) => Some(event.response_type),
            _ => None,
        };
        assert!(response_type.is_none_or(|response_type| response_type & 0x80 == 0));
    }
    assert!(session.stop().await.unwrap().success);
}

#[rstest]
#[tokio::test]
#[ignore = "requires a private authenticated Xvfb display"]
async fn linux_pixels_native_capture_reports_exact_owned_focus() {
    use x11rb::protocol::xproto::InputFocus;

    let fixture = Fixture::new();
    let first = Fixture::focus_child(&fixture.connection, fixture.window);
    let second = Fixture::focus_child(&fixture.connection, fixture.window);
    fixture
        .connection
        .set_input_focus(InputFocus::PARENT, first, x11rb::CURRENT_TIME)
        .unwrap()
        .check()
        .unwrap();
    let (mut session, _) = counting_session();
    session.active = false;
    session.scope = fixture.scope();
    session.live_observation = None;
    session.start_pixels_only().await.unwrap();
    for focus in [first, second] {
        fixture
            .connection
            .set_input_focus(InputFocus::PARENT, focus, x11rb::CURRENT_TIME)
            .unwrap()
            .check()
            .unwrap();
        let capture = session.screenshot_pixels_only().await.unwrap();
        assert_eq!(
            capture.observation.capture_provenance["focus_window"],
            u64::from(focus)
        );
        assert_eq!(session.window_state().await.unwrap()["foreground"], true);
    }
    assert!(session.stop().await.unwrap().success);
}

#[rstest]
#[case("top", true)]
#[case("child", true)]
#[case("child_before_action", true)]
#[case("grandchild", true)]
#[case("foreign_child", false)]
#[case("foreign_parent", false)]
#[case("sibling", false)]
#[case("deep", false)]
#[tokio::test]
#[ignore = "requires a private authenticated Xvfb display"]
async fn linux_pixels_native_keys_require_owned_bounded_focus(
    #[case] topology: &str,
    #[case] accepted: bool,
) {
    use x11rb::protocol::Event;
    use x11rb::protocol::xproto::InputFocus;

    let fixture = Fixture::new();
    let (foreign, _) = x11rb::connect(None).unwrap();
    let child = Fixture::focus_child(&fixture.connection, fixture.window);
    let mut focused = match topology {
        "top" => fixture.window,
        "child" | "child_before_action" => child,
        "grandchild" => Fixture::focus_child(&fixture.connection, child),
        "foreign_child" => Fixture::focus_child(&foreign, fixture.window),
        "foreign_parent" => {
            let bridge = Fixture::focus_child(&foreign, fixture.window);
            Fixture::focus_child(&fixture.connection, bridge)
        }
        "sibling" => {
            let sibling = fixture.connection.generate_id().unwrap();
            fixture.create(sibling, 180, 20, 0);
            sibling
        }
        "deep" => {
            let mut parent = child;
            for _ in 0..32 {
                parent = Fixture::focus_child(&fixture.connection, parent);
            }
            parent
        }
        _ => unreachable!(),
    };
    fixture
        .connection
        .set_input_focus(InputFocus::PARENT, focused, x11rb::CURRENT_TIME)
        .unwrap()
        .check()
        .unwrap();
    let (mut session, _) = counting_session();
    session.active = false;
    session.scope = fixture.scope();
    session.live_observation = None;
    eprintln!(
        "provider=dcc-cua runtime={} pid={} hwnd={}",
        env!("CARGO_PKG_VERSION"),
        std::process::id(),
        fixture.window
    );
    session.start_pixels_only().await.unwrap();
    session
        .enable_guarded_unix_input(Arc::new(crate::RecordingAuthorization::new(u64::MAX)))
        .await
        .unwrap();
    assert_eq!(
        session.window_state().await.unwrap()["foreground"],
        accepted
    );
    let snapshot = session.screenshot_pixels_only().await.unwrap();
    if topology == "child_before_action" {
        focused = Fixture::focus_child(&fixture.connection, fixture.window);
        fixture
            .connection
            .set_input_focus(InputFocus::PARENT, focused, x11rb::CURRENT_TIME)
            .unwrap()
            .check()
            .unwrap();
    }
    let mut action = ComputerUseAction {
        action: "key_sequence".into(),
        keys: vec!["CTRL+SHIFT+U".into(), "5".into()],
        observation_id: Some(snapshot.observation.observation_id),
        ..Default::default()
    };
    let result = session
        .perform_action_with_deadline(&action, Some(Instant::now() + Duration::from_secs(3)))
        .await;
    if accepted {
        result.unwrap();
        action.observation_id = Some(
            session
                .screenshot_pixels_only()
                .await
                .unwrap()
                .observation
                .observation_id,
        );
        session
            .perform_action_with_deadline(&action, Some(Instant::now() + Duration::from_secs(3)))
            .await
            .unwrap();
    } else {
        let error = result.unwrap_err();
        assert_eq!(error.code, ComputerUseErrorCode::TargetUnavailable);
        let details = structured_error_details(&error);
        assert_eq!(details.action_attempted, Some(false));
        assert_eq!(details.input_sent, Some(ComputerUseInputState::NotSent));
    }
    fixture.sync();
    let mut events = Vec::new();
    while let Some(event) = fixture.connection.poll_for_event().unwrap() {
        match event {
            Event::KeyPress(key) => events.push((true, key.event, key.detail)),
            Event::KeyRelease(key) => events.push((false, key.event, key.detail)),
            _ => {}
        }
    }
    if accepted {
        let setup = fixture.connection.setup();
        let mapping = fixture
            .connection
            .get_keyboard_mapping(setup.min_keycode, setup.max_keycode - setup.min_keycode + 1)
            .unwrap()
            .reply()
            .unwrap();
        let codes = [0xffe3, 0xffe1, u32::from(b'u'), u32::from(b'5')].map(|symbol| {
            setup.min_keycode
                + mapping
                    .keysyms
                    .chunks_exact(usize::from(mapping.keysyms_per_keycode))
                    .position(|keys| keys[0] == symbol)
                    .unwrap() as u8
        });
        let [ctrl, shift, u, five] = codes;
        let expected_sequence = [
            (true, ctrl),
            (true, shift),
            (true, u),
            (false, u),
            (false, shift),
            (false, ctrl),
            (true, five),
            (false, five),
        ]
        .map(|(pressed, code)| (pressed, focused, code));
        assert_eq!(events, expected_sequence.repeat(2));
    } else {
        assert!(events.is_empty());
        assert!(foreign.poll_for_event().unwrap().is_none());
    }
    assert!(session.stop().await.unwrap().success);
}

#[rstest]
#[case("key_sequence")]
#[case("drag")]
#[tokio::test]
#[ignore = "requires a private authenticated Xvfb display"]
async fn linux_pixels_native_recreated_focus_xid_stops_a_guarded_sequence(#[case] operation: &str) {
    use x11rb::protocol::Event;
    use x11rb::protocol::xproto::InputFocus;

    let fixture = Fixture::new();
    let child = Fixture::focus_child(&fixture.connection, fixture.window);
    let lease = Arc::new(crate::RecordingAuthorization::new(u64::MAX));
    let (mut session, _) = counting_session();
    session.active = false;
    session.scope = fixture.scope();
    session.live_observation = None;
    eprintln!(
        "provider=dcc-cua runtime={} pid={} hwnd={}",
        env!("CARGO_PKG_VERSION"),
        std::process::id(),
        fixture.window
    );
    fixture
        .connection
        .set_input_focus(InputFocus::PARENT, child, x11rb::CURRENT_TIME)
        .unwrap()
        .check()
        .unwrap();
    session.start_pixels_only().await.unwrap();
    session.enable_guarded_unix_input(lease).await.unwrap();
    let snapshot = session.screenshot_pixels_only().await.unwrap();
    let mut fields = if operation == "drag" {
        json!({"path":[{"x":5,"y":5},{"x":55,"y":35}],"duration_ms":600,"steps":2})
    } else {
        json!({"keys":["CTRL+SHIFT+A","B"],"delay_ms":200})
    };
    fields["action"] = json!(operation);
    fields["observation_id"] = json!(snapshot.observation.observation_id);
    let action = serde_json::from_value(fields).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    let recreate = async {
        let mut pressed = Vec::new();
        let mut released = Vec::new();
        loop {
            match fixture.connection.poll_for_event().unwrap() {
                Some(Event::KeyPress(key)) => {
                    assert_eq!(key.event, child);
                    pressed.push(key.detail);
                    break;
                }
                Some(Event::ButtonPress(button)) if operation == "drag" => {
                    assert_eq!((button.event, button.detail), (fixture.window, 1));
                    break;
                }
                _ => {}
            }
            if Instant::now() >= deadline {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        // Request the native barrier at the first event. The runtime's fence
        // finishes the whole first group before this grab can be acknowledged.
        fixture.connection.grab_server().unwrap().check().unwrap();
        if operation == "key_sequence" {
            while let Some(event) = fixture.connection.poll_for_event().unwrap() {
                match event {
                    Event::KeyPress(key) => {
                        assert_eq!(key.event, child);
                        pressed.push(key.detail);
                    }
                    Event::KeyRelease(key) => {
                        assert_eq!(key.event, child);
                        released.push(key.detail);
                    }
                    _ => {}
                }
            }
            assert_eq!(pressed.len(), 3, "only the first chord may reach the child");
            pressed.reverse();
            assert_eq!(pressed, released, "the first chord must be balanced");
        }
        // The next group remains behind this barrier until replacement ends.
        fixture
            .connection
            .destroy_window(child)
            .unwrap()
            .check()
            .unwrap();
        fixture
            .connection
            .create_window(
                0,
                child,
                fixture.window,
                -1,
                -1,
                1,
                1,
                0,
                WindowClass::INPUT_ONLY,
                0,
                &CreateWindowAux::new(),
            )
            .unwrap()
            .check()
            .unwrap();
        fixture
            .connection
            .map_window(child)
            .unwrap()
            .check()
            .unwrap();
        fixture
            .connection
            .set_input_focus(InputFocus::PARENT, child, x11rb::CURRENT_TIME)
            .unwrap()
            .check()
            .unwrap();
        fixture.connection.ungrab_server().unwrap().check().unwrap();
        true
    };
    let (result, recreated) = tokio::join!(
        session.perform_action_with_deadline(&action, Some(deadline)),
        recreate
    );
    assert!(recreated, "initial input was never delivered: {result:?}");
    let error = result.unwrap_err();
    assert_eq!(error.code, ComputerUseErrorCode::InvalidTarget);
    assert_eq!(
        structured_error_details(&error).action_attempted,
        Some(true)
    );
    assert_eq!(structured_error_details(&error).blind_retry, Some(false));
    assert_eq!(
        structured_error_details(&error).input_sent,
        Some(ComputerUseInputState::Unknown)
    );
    assert_eq!(
        structured_error_details(&error).completion,
        Some(ComputerUseCompletionState::Unknown)
    );
    fixture.sync();
    let mut button_releases = Vec::new();
    while let Some(event) = fixture.connection.poll_for_event().unwrap() {
        if let Event::ButtonRelease(button) = &event {
            button_releases.push((button.event, button.detail, button.event_x, button.event_y));
        }
        assert!(
            !matches!(
                event,
                Event::KeyPress(_) | Event::KeyRelease(_) | Event::MotionNotify(_)
            ),
            "synthetic input continued after the focused receiver was replaced"
        );
    }
    if operation == "drag" {
        assert_eq!(button_releases, [(fixture.window, 1, 5, 5)]);
    } else {
        assert!(button_releases.is_empty());
    }
    assert!(session.stop().await.unwrap().success);
}

// This is not silently skipped when a display is missing: CI invokes this
// ignored native test explicitly, in its own authenticated Xvfb display.
#[ignore = "requires a private non-composited X11 display; exercised in Linux CI"]
#[rstest]
#[tokio::test]
async fn linux_pixels_native_window_lifecycle_and_freshness() {
    let fixture = Fixture::new();
    let (mut session, calls) = counting_session();
    session.active = false;
    session.scope = fixture.scope();
    session.live_observation = None;
    session.start_pixels_only().await.unwrap();
    assert_eq!(session.status()["upstream_session"]["state"], "pixels_only");
    assert_eq!(session.status()["upstream_session"]["read_only"], true);
    let first = session.screenshot_pixels_only().await.unwrap();
    assert_eq!(
        (first.observation.width, first.observation.height),
        (80, 60)
    );
    assert_eq!(first.observation.process_id, std::process::id());
    assert_eq!(first.observation.window_handle, u64::from(fixture.window));
    assert_eq!(first.observation.capture_provenance["read_only"], true);
    assert_eq!(first.accessibility["accessibility_available"], false);
    fixture
        .connection
        .change_window_attributes(
            fixture.window,
            &ChangeWindowAttributesAux::new().background_pixel(0x0000ff),
        )
        .unwrap()
        .check()
        .unwrap();
    fixture
        .connection
        .clear_area(false, fixture.window, 0, 0, 0, 0)
        .unwrap()
        .check()
        .unwrap();
    fixture.sync();
    let second = session.screenshot().await.unwrap();
    assert_ne!(
        first.data, second.data,
        "a new GetImage must observe repainted pixels"
    );
    assert_eq!(
        second.observation.capture_provenance["capture_generation"],
        2
    );
    assert!(session.activate().await.is_err());
    assert_eq!(
        calls.load(AtomicOrdering::SeqCst),
        0,
        "no accessibility/provider or input calls"
    );
    // Destroy and immediately reuse exactly the same XID and PID. A new
    // stat/property lookup alone would incorrectly accept the replacement.
    fixture
        .connection
        .destroy_window(fixture.window)
        .unwrap()
        .check()
        .unwrap();
    fixture.create(fixture.window, 20, 20, 0xff0000);
    assert_eq!(
        session.screenshot_pixels_only().await.unwrap_err().code,
        ComputerUseErrorCode::InvalidTarget
    );
    assert!(session.observation.is_none());
    let stopped = session.stop().await.unwrap();
    assert!(stopped.success);
    assert_eq!(calls.load(AtomicOrdering::SeqCst), 0);
}

#[ignore = "requires a private non-composited X11 display; exercised in Linux CI"]
#[rstest]
#[tokio::test]
async fn linux_pixels_native_bounding_shape_must_intersect_the_target_to_occlude() {
    let fixture = Fixture::new();
    let overlay = fixture.connection.generate_id().unwrap();
    fixture.create(overlay, 0, 0, 0x00ff00);
    fixture
        .connection
        .configure_window(overlay, &ConfigureWindowAux::new().width(640).height(480))
        .unwrap()
        .check()
        .unwrap();
    // Input passthrough never exempts visible pixels from occlusion.
    fixture
        .connection
        .shape_rectangles(
            SO::SET,
            SK::INPUT,
            ClipOrdering::UNSORTED,
            overlay,
            0,
            0,
            &[],
        )
        .unwrap()
        .check()
        .unwrap();
    let set_shape = |rectangles: &[Rectangle]| {
        fixture
            .connection
            .shape_rectangles(
                SO::SET,
                SK::BOUNDING,
                ClipOrdering::UNSORTED,
                overlay,
                0,
                0,
                rectangles,
            )
            .unwrap()
            .check()
            .unwrap();
        fixture.sync();
    };
    // The upstream Linux cursor renderer maps exactly this kind of empty
    // full-screen backing window before any cursor has been made visible.
    set_shape(&[]);
    let (mut session, calls) = counting_session();
    session.active = false;
    session.scope = fixture.scope();
    session.live_observation = None;
    session.start_pixels_only().await.unwrap();
    session.screenshot_pixels_only().await.unwrap();
    // A zero-input, full-screen sibling may paint only a few pixels outside the target.
    set_shape(&[Rectangle {
        x: 0,
        y: 0,
        width: 4,
        height: 1,
    }]);
    session.screenshot_pixels_only().await.unwrap();
    set_shape(&[Rectangle {
        x: 99,
        y: 79,
        width: 1,
        height: 1,
    }]);
    assert_eq!(
        session.screenshot_pixels_only().await.unwrap_err().code,
        ComputerUseErrorCode::CaptureFailed
    );
    assert!(session.observation.is_none());
    assert!(session.stop().await.unwrap().success);
    assert_eq!(calls.load(AtomicOrdering::SeqCst), 0);
}

#[ignore = "requires a private X11 server; no real desktop is ever grabbed"]
#[rstest]
#[tokio::test]
async fn linux_pixels_native_cancel_and_stalled_server_drain_without_publication() {
    let fixture = Fixture::new();
    let (mut session, calls) = counting_session();
    session.active = false;
    session.scope = fixture.scope();
    session.live_observation = None;
    session.start_pixels_only().await.unwrap();
    session.screenshot_pixels_only().await.unwrap();
    // Freeze only this private Xvfb server from its fixture connection. The
    // capture connection must time out at transport level, not detach forever.
    fixture.connection.grab_server().unwrap().check().unwrap();
    let canceled =
        tokio::time::timeout(Duration::from_millis(40), session.screenshot_pixels_only()).await;
    assert!(canceled.is_err());
    assert!(
        session.observation.is_none(),
        "cancellation must consume earlier evidence before await"
    );
    let stopped = tokio::time::timeout(Duration::from_secs(6), session.stop())
        .await
        .expect("transport deadline must drain without releasing the fixture grab")
        .unwrap();
    fixture.connection.ungrab_server().unwrap().check().unwrap();
    assert!(stopped.success);
    assert!(session.unix_pixels.is_none());
    assert!(session.observation.is_none());
    assert_eq!(calls.load(AtomicOrdering::SeqCst), 0);
}
