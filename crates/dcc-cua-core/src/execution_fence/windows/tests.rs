use super::*;
use rstest::rstest;

mod capture_source_tests {
    use super::*;

    #[rstest]
    fn inactive_capture_source_refuses_before_native_exclusion_and_clone_does_not_revive_it() {
        let active = Arc::new(AtomicBool::new(false));
        let source = PlatformCaptureExclusionSource {
            active: Arc::clone(&active),
            input_capture: Arc::default(),
        };
        let cloned = source.clone();
        assert!(source.begin().is_err());
        active.store(true, Ordering::Release);
        assert!(cloned.validate_active().is_ok());
        active.store(false, Ordering::Release);
        assert!(source.validate_active().is_err());
        assert!(cloned.begin().is_err());
    }

    #[rstest]
    #[case(true, 0, false, FRAME_INTERVAL)]
    #[case(false, 2, false, FRAME_INTERVAL)]
    #[case(false, 3, false, FRAME_INTERVAL_STATIONARY)]
    #[case(false, 3, true, FRAME_INTERVAL_REMOTE_STATIONARY)]
    fn adaptive_frame_interval_backs_off_only_when_stationary(
        #[case] changed: bool,
        #[case] stationary_frames: u8,
        #[case] reduced_cadence: bool,
        #[case] expected: Duration,
    ) {
        assert_eq!(
            adaptive_frame_interval(changed, stationary_frames, reduced_cadence),
            expected
        );
    }
}
