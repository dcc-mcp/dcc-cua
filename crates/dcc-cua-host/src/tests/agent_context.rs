use crate::AgentContext;
use rstest::rstest;

#[rstest]
fn feedback_follows_logical_thread_and_exact_window_only() {
    let key = |thread, pid, hwnd| {
        AgentContext::window_feedback(thread, pid, hwnd)
            .unwrap()
            .session_id
    };
    let owner = key("opaque-thread", 2, 3);
    assert_eq!(owner, key(" opaque-thread ", 2, 3));
    assert_ne!(owner, key("different", 2, 3));
    assert_ne!(owner, key("opaque-thread", 4, 3));
    assert_ne!(owner, key("opaque-thread", 2, 4));
    assert!(!owner.contains("opaque-thread"));
    assert!(AgentContext::window_feedback("", 2, 3).is_none());
    assert!(AgentContext::window_feedback("x", 0, 3).is_none());
}
