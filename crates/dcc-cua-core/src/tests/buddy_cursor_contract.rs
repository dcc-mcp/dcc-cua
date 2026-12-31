use std::collections::BTreeMap;

use rstest::rstest;
use serde_json::{Value, json};

use crate::buddy_cursor_contract::{
    BuddyCursorContract, CANONICAL_PRESENTATION_OVERRIDES, CANONICAL_RUNTIME_ACTIONS,
    CUA_V2_FALLBACK_PROFILE, CursorContractError, CursorPresentationResolution,
    PREFERRED_PRESENTATION_PATH, PinnedArtworkCursorRef, READBACK_REQUIRED_STATES, TAKEOVER_STATE,
    sha256_hex,
};

const SAMPLE_SHA: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn sample_states(default_slot: &str) -> BTreeMap<String, Value> {
    let mut states = BTreeMap::new();
    for action in CANONICAL_RUNTIME_ACTIONS {
        states.insert((*action).to_owned(), json!(default_slot));
    }
    for state in CANONICAL_PRESENTATION_OVERRIDES {
        if *state == TAKEOVER_STATE {
            states.insert((*state).to_owned(), json!(TAKEOVER_STATE));
        } else {
            states.insert((*state).to_owned(), json!(default_slot));
        }
    }
    states
}

fn sample_contract_json() -> Value {
    json!({
        "schema_version": 1,
        "version": "0.1.0",
        "name": "Test Buddy cursor contract",
        "studio_version": "0.2.0-rc.1",
        "logical_size": 32,
        "logical_anchor": [4, 4],
        "native_cursor_sizes": [24, 32, 48, 64, 96, 128],
        "shared_assets": {
            "takeover": {
                "path": "studio/cursors/variants/shared/takeover.png",
                "sha256": SAMPLE_SHA,
                "width": 128,
                "height": 128
            }
        },
        "state_contract": {
            "runtime_actions": CANONICAL_RUNTIME_ACTIONS,
            "presentation_overrides": CANONICAL_PRESENTATION_OVERRIDES,
            "takeover": "hide Agent portrait; always preserve native user cursor ownership"
        },
        "presentation_policy": {
            "preferred_path": "transparent_source_raster",
            "cua_v2_fallback": {
                "profile": "cua-driver-actions-v2",
                "canvas": [128, 128],
                "authored_hotspot": [55, 30],
                "compiler_version": "0.86.0",
                "fidelity_note": "approximate vector representation of raster source; not pixel-identical"
            },
            "missing_or_unsupported": "fallback to native host safe pointer without altering permissions or routing"
        },
        "roles": {
            "dynamic-studio-role": {
                "id": "voxy.dynamic",
                "name": "Dynamic Studio Role",
                "kind": "studio_profile",
                "source": "studio/pets/dynamic",
                "slots": {
                    "idle": {
                        "path": "studio/pets/dynamic/idle.png",
                        "sha256": SAMPLE_SHA
                    }
                },
                "states": sample_states("idle")
            },
            "dynamic-portrait-variant": {
                "id": "voxy.dynamic.portrait",
                "name": "Dynamic Portrait Variant",
                "kind": "portrait_variant",
                "variant": "portrait",
                "source": "studio/cursors/variants/dynamic-portrait",
                "sources": {
                    "idle": {
                        "path": "studio/cursors/variants/dynamic-portrait/idle.png",
                        "sha256": SAMPLE_SHA
                    }
                },
                "states": sample_states("idle")
            }
        }
    })
}

#[rstest]
fn embedded_pin_is_valid_and_immutable() {
    let pin = PinnedArtworkCursorRef::load_pinned().expect("embedded pin must validate");
    assert_eq!(pin.artwork_repo, "dcc-mcp/artwork");
    assert_eq!(pin.artwork_commit.len(), 40);
    assert_eq!(pin.contract_sha256.len(), 64);
    assert_eq!(pin.invariants.logical_anchor, [4, 4]);
    assert!(pin.invariants.takeover_hides_agent_portrait);
    assert_eq!(
        pin.presentation_policy.preferred_path,
        PREFERRED_PRESENTATION_PATH
    );
    assert!(
        pin.presentation_policy
            .cua_v2_fallback
            .fidelity_note
            .contains("not pixel-identical")
    );
}

#[rstest]
fn verified_contract_loads_dynamic_roles_and_enforces_invariants() {
    let raw = serde_json::to_vec(&sample_contract_json()).unwrap();
    let digest = sha256_hex(&raw);
    let pin = PinnedArtworkCursorRef::load_pinned().unwrap();

    let contract = BuddyCursorContract::from_verified_json_bytes(&raw, &digest)
        .expect("valid contract must pass digest and schema checks");
    contract
        .validate_against_pin(&pin)
        .expect("contract should align with pinned policy and anchor");
    assert_eq!(contract.roles.len(), 2);

    // Preferred transparent raster path for studio_profile (`slots`) and portrait_variant (`sources`).
    for role_key in ["dynamic-studio-role", "dynamic-portrait-variant"] {
        let resolved = contract
            .resolve_role_state(role_key, "observe", false)
            .expect("observe should resolve without readback gate");
        assert!(matches!(
            resolved,
            CursorPresentationResolution::TransparentRaster {
                logical_size: 32,
                logical_anchor: [4, 4],
                preferred_path: PREFERRED_PRESENTATION_PATH,
                ..
            }
        ));

        // Takeover must always hide Agent portrait and preserve native ownership.
        let takeover = contract
            .resolve_role_state(role_key, TAKEOVER_STATE, false)
            .expect("takeover must resolve");
        assert!(matches!(
            takeover,
            CursorPresentationResolution::HiddenForTakeover {
                native_owner_preserved: true,
                ..
            }
        ));

        // Terminal states require confirmed readback.
        for terminal in READBACK_REQUIRED_STATES {
            let err = contract
                .resolve_role_state(role_key, terminal, false)
                .unwrap_err();
            assert_eq!(
                err,
                CursorContractError::UnconfirmedTerminalState {
                    state: (*terminal).to_owned()
                }
            );
            assert!(matches!(
                contract.resolve_role_state(role_key, terminal, true),
                Ok(CursorPresentationResolution::TransparentRaster { .. })
            ));
        }
    }

    // Vector fallback policy stays explicit about approximate fidelity.
    let fallback = contract.cua_v2_fallback();
    assert_eq!(fallback.profile, CUA_V2_FALLBACK_PROFILE);
    assert!(fallback.fidelity_note.contains("approximate"));
}

#[rstest]
fn rejects_digest_mismatch_and_invalid_contracts() {
    let raw = serde_json::to_vec(&sample_contract_json()).unwrap();
    let err = BuddyCursorContract::from_verified_json_bytes(&raw, SAMPLE_SHA).unwrap_err();
    assert!(matches!(err, CursorContractError::DigestMismatch { .. }));

    // Unsupported schema version.
    let mut bad = sample_contract_json();
    bad["schema_version"] = json!(2);
    assert!(matches!(
        BuddyCursorContract::from_json_bytes(&serde_json::to_vec(&bad).unwrap()),
        Err(CursorContractError::UnsupportedSchemaVersion { found: 2 })
    ));

    // Takeover remapped away from hidden native ownership.
    let mut bad = sample_contract_json();
    bad["roles"]["dynamic-studio-role"]["states"]["takeover"] = json!("idle");
    assert!(matches!(
        BuddyCursorContract::from_json_bytes(&serde_json::to_vec(&bad).unwrap()),
        Err(CursorContractError::InvalidField {
            field: "roles.states.takeover",
            ..
        })
    ));

    // Path traversal rejected.
    let mut bad = sample_contract_json();
    bad["roles"]["dynamic-studio-role"]["slots"]["idle"]["path"] = json!("../escape.png");
    assert!(matches!(
        BuddyCursorContract::from_json_bytes(&serde_json::to_vec(&bad).unwrap()),
        Err(CursorContractError::InvalidField {
            field: "roles.assets",
            ..
        })
    ));

    // Out-of-bounds anchor rejected.
    let mut bad = sample_contract_json();
    bad["logical_anchor"] = json!([32, 4]);
    assert!(matches!(
        BuddyCursorContract::from_json_bytes(&serde_json::to_vec(&bad).unwrap()),
        Err(CursorContractError::InvalidField {
            field: "logical_anchor",
            ..
        })
    ));

    // Missing fallback fidelity note rejected.
    let mut bad = sample_contract_json();
    bad["presentation_policy"]["cua_v2_fallback"]["fidelity_note"] = json!(" ");
    assert!(matches!(
        BuddyCursorContract::from_json_bytes(&serde_json::to_vec(&bad).unwrap()),
        Err(CursorContractError::InvalidField {
            field: "presentation_policy.cua_v2_fallback.fidelity_note",
            ..
        })
    ));

    // Unsupported role kind rejected.
    let mut bad = sample_contract_json();
    bad["roles"]["dynamic-studio-role"]["kind"] = json!("unsupported");
    assert!(matches!(
        BuddyCursorContract::from_json_bytes(&serde_json::to_vec(&bad).unwrap()),
        Err(CursorContractError::InvalidField {
            field: "roles.kind",
            ..
        })
    ));

    // portrait_variant with slots instead of sources rejected.
    let mut bad = sample_contract_json();
    bad["roles"]["dynamic-studio-role"]["kind"] = json!("portrait_variant");
    assert!(matches!(
        BuddyCursorContract::from_json_bytes(&serde_json::to_vec(&bad).unwrap()),
        Err(CursorContractError::InvalidField { field: "roles", .. })
    ));

    // studio_profile with sources instead of slots rejected.
    let mut bad = sample_contract_json();
    bad["roles"]["dynamic-portrait-variant"]["kind"] = json!("studio_profile");
    assert!(matches!(
        BuddyCursorContract::from_json_bytes(&serde_json::to_vec(&bad).unwrap()),
        Err(CursorContractError::InvalidField { field: "roles", .. })
    ));

    // Ordinary asset key named "takeover" rejected to avoid sentinel collision.
    let mut bad = sample_contract_json();
    bad["roles"]["dynamic-studio-role"]["slots"]["takeover"] = json!({
        "path": "studio/pets/dynamic/takeover.png",
        "sha256": SAMPLE_SHA
    });
    assert!(matches!(
        BuddyCursorContract::from_json_bytes(&serde_json::to_vec(&bad).unwrap()),
        Err(CursorContractError::InvalidField {
            field: "roles.assets",
            ..
        })
    ));
}

#[rstest]
fn rejects_unknown_role_state_and_pin_mismatch() {
    let contract =
        BuddyCursorContract::from_json_bytes(&serde_json::to_vec(&sample_contract_json()).unwrap())
            .unwrap();
    assert!(matches!(
        contract.resolve_role_state("unregistered-role", "idle", true),
        Err(CursorContractError::UnknownRole { .. })
    ));
    assert!(matches!(
        contract.resolve_role_state("dynamic-studio-role", "nonexistent", true),
        Err(CursorContractError::UnknownState { .. })
    ));

    // A non-takeover state whose target happens to be "takeover" in an unvalidated struct
    // must not be treated as a takeover event.
    let mut unvalidated = contract.clone();
    unvalidated
        .roles
        .get_mut("dynamic-studio-role")
        .unwrap()
        .states
        .insert("idle".to_owned(), TAKEOVER_STATE.to_owned());
    assert!(matches!(
        unvalidated.resolve_role_state("dynamic-studio-role", "idle", true),
        Err(CursorContractError::UnknownState { .. })
    ));

    let mut pin = PinnedArtworkCursorRef::load_pinned().unwrap();
    pin.contract_version = "9.9.9".to_owned();
    assert!(matches!(
        contract.validate_against_pin(&pin),
        Err(CursorContractError::PinMismatch {
            field: "contract_version",
            ..
        })
    ));

    let mut pin = PinnedArtworkCursorRef::load_pinned().unwrap();
    pin.studio_version = "9.9.9".to_owned();
    assert!(matches!(
        contract.validate_against_pin(&pin),
        Err(CursorContractError::PinMismatch {
            field: "studio_version",
            ..
        })
    ));

    let mut pin = PinnedArtworkCursorRef::load_pinned().unwrap();
    pin.presentation_policy.cua_v2_fallback.canvas = [0, 0];
    assert!(matches!(
        contract.validate_against_pin(&pin),
        Err(CursorContractError::PinMismatch {
            field: "presentation_policy.cua_v2_fallback",
            ..
        })
    ));

    let mut pin = PinnedArtworkCursorRef::load_pinned().unwrap();
    pin.presentation_policy.cua_v2_fallback.authored_hotspot = [999, 999];
    assert!(matches!(
        contract.validate_against_pin(&pin),
        Err(CursorContractError::PinMismatch {
            field: "presentation_policy.cua_v2_fallback",
            ..
        })
    ));
}
