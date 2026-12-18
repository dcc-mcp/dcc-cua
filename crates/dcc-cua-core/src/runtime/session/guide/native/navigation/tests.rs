use super::*;
use dcc_cua_platform_windows::ExactWindowPixelInstanceEvidence;
const PROFILE: NavigationProfile = NavigationProfile::WecomWorkbenchRobot;

#[test]
fn navigation_bot_only_never_accepts_step_zero_another_profile_or_replay() {
    let profile = NavigationProfile::WecomWorkbenchRobotOnly;
    assert!(!profile.permits_index(0));
    assert!(!profile.permits_executable("WeCom.exe"));
    let mut task = NavigationState::<()>::new(profile);
    assert!(task.observe(profile, 0).is_err());
    assert!(task.observe(PROFILE, 1).is_err());
    task.observe(profile, 1).unwrap();
    task.latest = ready().latest;
    assert!(task.consume(profile, 0, "one-use", Instant::now()).is_err());
    task.latest = ready().latest;
    task.consume(profile, 1, "one-use", Instant::now()).unwrap();
    assert!(task.observe(profile, 1).is_err());
    assert!(task.consume(profile, 1, "one-use", Instant::now()).is_err());
    assert!(
        NavigationState::<()>::new(PROFILE)
            .observe(PROFILE, 1)
            .is_err()
    );
}

fn ready() -> NavigationState<()> {
    let mut task = NavigationState::new(PROFILE);
    task.latest = Some(Observation {
        id: "one-use".into(),
        expires: Instant::now() + TTL,
        generation: 3,
        hit: (),
        state: ExactWindowNativeState {
            process_id: 123,
            window_handle: 456,
            bounds: Some([0, 0, 300, 400]),
            visible_bounds: Some([0, 0, 300, 400]),
            dpi: 96,
            visible: true,
            minimized: false,
            maximized: false,
            foreground: true,
            instance: ExactWindowPixelInstanceEvidence {
                process_creation_time_100ns: 1,
                window_thread_id: 1,
                window_class_hash: 2,
                owner_window_handle: 0,
            },
        },
    });
    task
}

#[test]
fn navigation_ref_requires_latest_index_lifetime_and_single_use() {
    for (index, id, offset) in [
        (1, "one-use", Duration::ZERO),
        (0, "wrong", Duration::ZERO),
        (0, "one-use", TTL),
    ] {
        let mut state = ready();
        assert!(
            state
                .consume(PROFILE, index, id, Instant::now() + offset)
                .is_err()
        );
        assert!(state.latest.is_none());
    }
    let mut state = ready();
    assert!(state.consume(PROFILE, 0, "one-use", Instant::now()).is_ok());
    assert!(
        state
            .consume(PROFILE, 0, "one-use", Instant::now())
            .is_err()
    );
    assert!(state.observe(PROFILE, 0).is_err());
    assert!(state.observe(PROFILE, 1).is_err());
}

#[test]
fn navigation_observation_replaces_old_reference_and_cannot_skip() {
    let mut state = ready();
    assert!(state.observe(PROFILE, 1).is_err());
    assert!(state.latest.is_none());
    let mut state = ready();
    state.observe(PROFILE, 0).unwrap();
    assert!(
        state
            .consume(PROFILE, 0, "one-use", Instant::now())
            .is_err()
    );
    state.next = 1;
    assert!(state.observe(PROFILE, 0).is_err());
    state.observe(PROFILE, 1).unwrap();
    state.next = 2;
    assert!(state.observe(PROFILE, 2).is_err());
}
