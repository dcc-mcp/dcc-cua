use crate::actions::{action_interaction_succeeded, menu_interaction_succeeded};
use rstest::rstest;
use serde_json::json;

/// Finding 1: a menu call that returns `Ok` with `success: false` must not be
/// reported as a completed interaction to Buddy.
#[rstest]
#[case(json!({"success": true, "effect": "confirmed"}), true)]
#[case(json!({"success": false, "effect": "refused"}), false)]
#[case(json!({"success": false, "effect": "partial"}), false)]
fn menu_buddy_settlement_follows_json_success(
    #[case] value: serde_json::Value,
    #[case] expected: bool,
) {
    assert_eq!(menu_interaction_succeeded(&Ok(value)), expected);
    let err: dcc_cua_core::ComputerUseResult<serde_json::Value> =
        Err(dcc_cua_core::ComputerUseError::new(
            dcc_cua_core::ComputerUseErrorCode::InvalidAction,
            "rejected before dispatch",
        ));
    assert!(!menu_interaction_succeeded(&err));
}

/// Finding 2: `Ok(Rejected)` must settle as Cancel, matching the CLI's own
/// `status == Succeeded` success contract.
#[rstest]
fn action_buddy_settlement_follows_tool_status() {
    let base = dcc_cua_core::ComputerUseToolResult {
        status: dcc_cua_core::ComputerUseToolStatus::Succeeded,
        value: json!({}),
        text: String::new(),
        images: Vec::new(),
        degraded: false,
    };
    assert!(action_interaction_succeeded(&Ok(base.clone())));
    let rejected = dcc_cua_core::ComputerUseToolResult {
        status: dcc_cua_core::ComputerUseToolStatus::Rejected,
        ..base
    };
    assert!(!action_interaction_succeeded(&Ok(rejected)));
    let err: dcc_cua_core::ComputerUseResult<dcc_cua_core::ComputerUseToolResult> =
        Err(dcc_cua_core::ComputerUseError::new(
            dcc_cua_core::ComputerUseErrorCode::InvalidAction,
            "rejected before dispatch",
        ));
    assert!(!action_interaction_succeeded(&err));
}
