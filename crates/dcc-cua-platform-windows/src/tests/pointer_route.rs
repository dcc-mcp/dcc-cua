use rstest::rstest;

mod pointer_route_tests {
    use crate::visible_capture::pointer_route::*;
    #[rstest]
    fn rejects_incomplete_or_interactive_covering_stacks() {
        let r = [-100, 20, 300, 200];
        let roots = vec![(11, r, true), (12, r, true), (33, r, true)];
        assert!(all_pass_through(33, (3, 88), &roots, |_| true));
        assert!(!all_pass_through(33, (3, 88), &roots, |id| id == 11));
        assert!(!all_pass_through(44, (3, 88), &roots, |_| true));
        assert!(!all_pass_through(33, (201, 88), &roots, |_| true));
        assert!(!all_pass_through(33, (3, 88), &vec![(33, r, true)], |_| {
            true
        }));
    }
    #[rstest]
    fn style_and_actual_recipient_are_independent_requirements() {
        let visible = 0x10000000;
        assert!(passive_style(visible, PASS_THROUGH));
        for flag in [WS_EX_LAYERED, WS_EX_TRANSPARENT, WS_EX_NOACTIVATE] {
            assert!(!passive_style(visible, PASS_THROUGH & !flag));
        }
        assert!(!passive_style(visible | WS_DISABLED, PASS_THROUGH));
        assert!(!passive_style(0, PASS_THROUGH));
        assert!(recipient_is_bound_window(
            5,
            7,
            Some(9),
            Some(5),
            Some(7),
            true
        ));
        for (hit, pid, root, child) in [
            (None, Some(5), Some(7), true),
            (Some(9), Some(6), Some(7), true),
            (Some(9), Some(5), Some(11), true),
            (Some(9), Some(5), Some(7), false),
        ] {
            assert!(!recipient_is_bound_window(5, 7, hit, pid, root, child));
        }
    }
}



