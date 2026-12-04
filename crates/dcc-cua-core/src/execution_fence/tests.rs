use super::*;
use rstest::rstest;

#[rstest]
fn auto_motion_policy_follows_system_preference_and_fails_safe_to_reduced() {
    let disabled =
        IndicatorMotionStatus::resolve_from_system(IndicatorMotionPolicy::Auto, Some(false));
    assert_eq!(disabled.resolved, ResolvedIndicatorMotion::Reduce);
    assert!(!disabled.motion_enabled);
    assert_eq!(disabled.source, IndicatorMotionSource::SystemPreference);

    let enabled =
        IndicatorMotionStatus::resolve_from_system(IndicatorMotionPolicy::Auto, Some(true));
    assert_eq!(enabled.resolved, ResolvedIndicatorMotion::Animate);
    assert!(enabled.motion_enabled);
    assert_eq!(enabled.source, IndicatorMotionSource::SystemPreference);

    let fallback = IndicatorMotionStatus::resolve_from_system(IndicatorMotionPolicy::Auto, None);
    assert_eq!(fallback.resolved, ResolvedIndicatorMotion::Reduce);
    assert!(!fallback.motion_enabled);
    assert_eq!(fallback.source, IndicatorMotionSource::SafeFallback);
}

#[rstest]
#[case("en-US", "AI is controlling Maya")]
#[case("zh-CN", "AI 正在操作 Maya")]
#[case("ja-JP", "AI が Maya を操作中")]
fn localized_control_label_respects_locale(#[case] tag: &str, #[case] expected: &str) {
    assert_eq!(
        localized_control_label_for_language(tag, "AI", "Maya"),
        expected
    );
    assert!(!localized_control_label("AI", "Maya").is_empty());
}
