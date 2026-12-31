//! Dynamic loader and validator for the versioned shared Buddy cursor contract
//! published by `dcc-mcp/artwork`.
//!
//! No character role list is hard-coded here. Profiles and approved variants are
//! discovered dynamically from the verified upstream `studio/cursors/contract.json`
//! payload, while preserving existing authorization, native pointer takeover,
//! Stop, hotspot `(4, 4)`, readback-gated terminal states (`done` / `failed`),
//! and explicit CUA v2 vector fallback fidelity notices.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Embedded immutable pin pointing at the merged `dcc-mcp/artwork` cursor contract.
pub const PINNED_ARTWORK_CURSOR_CONTRACT_JSON: &str =
    include_str!("../../../assets/cursor-theme/artwork-cursor-contract.json");

pub const SUPPORTED_CONTRACT_SCHEMA_VERSION: u32 = 1;
pub const PREFERRED_PRESENTATION_PATH: &str = "transparent_source_raster";
pub const CUA_V2_FALLBACK_PROFILE: &str = "cua-driver-actions-v2";
pub const TAKEOVER_STATE: &str = "takeover";
pub const CANONICAL_LOGICAL_SIZE: u32 = 32;
pub const CANONICAL_LOGICAL_ANCHOR: [u32; 2] = [4, 4];

/// Canonical 12 runtime action states shared across Buddy cursor presenters.
pub const CANONICAL_RUNTIME_ACTIONS: &[&str] = &[
    "idle", "observe", "click", "drag", "scroll", "text", "key", "navigate", "app", "transfer",
    "record", "system",
];

/// Canonical 4 presenter status overrides shared across Buddy cursor presenters.
pub const CANONICAL_PRESENTATION_OVERRIDES: &[&str] = &["waiting", "done", "failed", "takeover"];

/// Terminal states that may only be displayed after confirmed runtime readback.
pub const READBACK_REQUIRED_STATES: &[&str] = &["done", "failed"];

/// Errors returned when loading, verifying, or resolving a shared Buddy cursor contract.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CursorContractError {
    #[error("invalid cursor contract JSON: {0}")]
    InvalidJson(String),
    #[error("unsupported schema_version {found} (expected {SUPPORTED_CONTRACT_SCHEMA_VERSION})")]
    UnsupportedSchemaVersion { found: u32 },
    #[error("contract SHA-256 mismatch: expected {expected}, actual {actual}")]
    DigestMismatch { expected: String, actual: String },
    #[error("invalid {field}: {reason}")]
    InvalidField { field: &'static str, reason: String },
    #[error("unknown cursor role '{role}'")]
    UnknownRole { role: String },
    #[error("unknown cursor state '{state}' for role '{role}'")]
    UnknownState { role: String, state: String },
    #[error("terminal state '{state}' requires confirmed readback before presentation")]
    UnconfirmedTerminalState { state: String },
    #[error("contract pin mismatch on {field}: pinned {pinned}, contract {actual}")]
    PinMismatch {
        field: &'static str,
        pinned: String,
        actual: String,
    },
}

/// Compatible CUA v2 vector fallback policy metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CuaV2FallbackPolicy {
    pub profile: String,
    pub canvas: [u32; 2],
    pub authored_hotspot: [u32; 2],
    pub compiler_version: String,
    pub fidelity_note: String,
}

/// Presentation path selection and fallback policy declared by the contract.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuddyCursorPresentationPolicy {
    pub preferred_path: String,
    pub cua_v2_fallback: CuaV2FallbackPolicy,
    pub missing_or_unsupported: String,
}

/// Presentation invariants enforced by `dcc-cua` alongside the upstream contract.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuddyCursorInvariants {
    pub logical_size: u32,
    pub logical_anchor: [u32; 2],
    pub takeover_hides_agent_portrait: bool,
    pub terminal_states_require_readback: Vec<String>,
    pub click_flash_ms: u32,
}

/// Immutable pin stored in `assets/cursor-theme/artwork-cursor-contract.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PinnedArtworkCursorRef {
    pub schema_version: u32,
    pub artwork_repo: String,
    pub artwork_commit: String,
    pub contract_path: String,
    pub contract_sha256: String,
    pub source_pack_sha256: String,
    pub contract_version: String,
    pub studio_version: String,
    pub presentation_policy: BuddyCursorPresentationPolicy,
    pub invariants: BuddyCursorInvariants,
}

impl PinnedArtworkCursorRef {
    /// Load and validate the embedded immutable pin shipped with `dcc-cua`.
    pub fn load_pinned() -> Result<Self, CursorContractError> {
        Self::from_json_str(PINNED_ARTWORK_CURSOR_CONTRACT_JSON)
    }

    /// Parse and validate a pin JSON string.
    pub fn from_json_str(raw: &str) -> Result<Self, CursorContractError> {
        let pin: Self = serde_json::from_str(raw)
            .map_err(|error| CursorContractError::InvalidJson(error.to_string()))?;
        pin.validate()?;
        Ok(pin)
    }

    /// Verify pin structure, commit format, SHA-256 digests, and invariants.
    pub fn validate(&self) -> Result<(), CursorContractError> {
        if self.schema_version != SUPPORTED_CONTRACT_SCHEMA_VERSION {
            return Err(CursorContractError::UnsupportedSchemaVersion {
                found: self.schema_version,
            });
        }
        if self.artwork_repo.trim().is_empty() {
            return Err(invalid("artwork_repo", "must not be empty"));
        }
        validate_lower_hex("artwork_commit", &self.artwork_commit, 40)?;
        validate_safe_relative_path("contract_path", &self.contract_path)?;
        validate_lower_hex("contract_sha256", &self.contract_sha256, 64)?;
        validate_lower_hex("source_pack_sha256", &self.source_pack_sha256, 64)?;
        validate_presentation_policy(&self.presentation_policy)?;
        if self.invariants.logical_size != CANONICAL_LOGICAL_SIZE {
            return Err(invalid(
                "invariants.logical_size",
                format!("must equal {CANONICAL_LOGICAL_SIZE}"),
            ));
        }
        if self.invariants.logical_anchor != CANONICAL_LOGICAL_ANCHOR {
            return Err(invalid(
                "invariants.logical_anchor",
                format!("must equal {CANONICAL_LOGICAL_ANCHOR:?}"),
            ));
        }
        if !self.invariants.takeover_hides_agent_portrait {
            return Err(invalid(
                "invariants.takeover_hides_agent_portrait",
                "must remain true to preserve native user cursor ownership",
            ));
        }
        for required in READBACK_REQUIRED_STATES {
            if !self
                .invariants
                .terminal_states_require_readback
                .iter()
                .any(|state| state == required)
            {
                return Err(invalid(
                    "invariants.terminal_states_require_readback",
                    format!("missing required terminal state '{required}'"),
                ));
            }
        }
        Ok(())
    }
}

/// Content-addressed asset entry referenced by a role slot or shared asset.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuddyCursorAssetRef {
    pub path: String,
    pub sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
}

/// Shared asset map from upstream `studio/cursors/contract.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuddyCursorSharedAssets {
    pub takeover: BuddyCursorAssetRef,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<BuddyCursorAssetRef>,
}

/// State contract declaring the canonical action clips and overrides.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuddyCursorStateContract {
    pub runtime_actions: Vec<String>,
    pub presentation_overrides: Vec<String>,
    pub takeover: String,
}

/// Dynamic role definition loaded from `studio/cursors/contract.json`.
///
/// Supports both `studio_profile` (`slots`) and `portrait_variant` (`sources`)
/// entries without hard-coding any character role list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuddyCursorRole {
    pub id: String,
    pub name: String,
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variant: Option<String>,
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accent: Option<String>,
    #[serde(default)]
    pub slots: BTreeMap<String, BuddyCursorAssetRef>,
    #[serde(default)]
    pub sources: BTreeMap<String, BuddyCursorAssetRef>,
    pub states: BTreeMap<String, String>,
}

impl BuddyCursorRole {
    /// Return the asset map for this role (`slots` for studio profiles, `sources` for portrait variants).
    #[must_use]
    pub fn assets(&self) -> &BTreeMap<String, BuddyCursorAssetRef> {
        if !self.slots.is_empty() {
            &self.slots
        } else {
            &self.sources
        }
    }
}

/// Versioned shared Buddy cursor contract loaded dynamically from upstream JSON.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuddyCursorContract {
    pub schema_version: u32,
    pub version: String,
    pub name: String,
    pub studio_version: String,
    pub logical_size: u32,
    pub logical_anchor: [u32; 2],
    pub native_cursor_sizes: Vec<u32>,
    pub shared_assets: BuddyCursorSharedAssets,
    pub state_contract: BuddyCursorStateContract,
    pub presentation_policy: BuddyCursorPresentationPolicy,
    pub roles: BTreeMap<String, BuddyCursorRole>,
}

/// Resolved presentation outcome for a `(role, state)` lookup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CursorPresentationResolution<'a> {
    /// User owns the native pointer; hide the Agent portrait immediately.
    HiddenForTakeover {
        role_id: &'a str,
        native_owner_preserved: bool,
    },
    /// Render the preferred transparent source raster asset anchored at the hotspot.
    TransparentRaster {
        role_id: &'a str,
        state: &'a str,
        asset: &'a BuddyCursorAssetRef,
        logical_size: u32,
        logical_anchor: [u32; 2],
        preferred_path: &'a str,
    },
}

impl BuddyCursorContract {
    /// Verify the exact SHA-256 digest of `bytes`, then parse and validate the contract.
    pub fn from_verified_json_bytes(
        bytes: &[u8],
        expected_sha256: &str,
    ) -> Result<Self, CursorContractError> {
        validate_lower_hex("expected_sha256", expected_sha256, 64)?;
        let actual = sha256_hex(bytes);
        if actual != expected_sha256 {
            return Err(CursorContractError::DigestMismatch {
                expected: expected_sha256.to_owned(),
                actual,
            });
        }
        Self::from_json_bytes(bytes)
    }

    /// Parse and validate raw contract bytes (for tests or already-verified payloads).
    pub fn from_json_bytes(bytes: &[u8]) -> Result<Self, CursorContractError> {
        let contract: Self = serde_json::from_slice(bytes)
            .map_err(|error| CursorContractError::InvalidJson(error.to_string()))?;
        contract.validate()?;
        Ok(contract)
    }

    /// Validate schema, invariants, state coverage, paths, and asset hashes.
    pub fn validate(&self) -> Result<(), CursorContractError> {
        if self.schema_version != SUPPORTED_CONTRACT_SCHEMA_VERSION {
            return Err(CursorContractError::UnsupportedSchemaVersion {
                found: self.schema_version,
            });
        }
        if self.logical_size == 0
            || self.logical_anchor[0] >= self.logical_size
            || self.logical_anchor[1] >= self.logical_size
        {
            return Err(invalid(
                "logical_anchor",
                format!(
                    "anchor {:?} must lie within logical_size {}",
                    self.logical_anchor, self.logical_size
                ),
            ));
        }
        validate_asset_ref("shared_assets.takeover", &self.shared_assets.takeover)?;
        if let Some(preview) = &self.shared_assets.preview {
            validate_asset_ref("shared_assets.preview", preview)?;
        }
        validate_presentation_policy(&self.presentation_policy)?;
        for required in CANONICAL_RUNTIME_ACTIONS {
            if !self
                .state_contract
                .runtime_actions
                .iter()
                .any(|action| action == required)
            {
                return Err(invalid(
                    "state_contract.runtime_actions",
                    format!("missing canonical action '{required}'"),
                ));
            }
        }
        for required in CANONICAL_PRESENTATION_OVERRIDES {
            if !self
                .state_contract
                .presentation_overrides
                .iter()
                .any(|state| state == required)
            {
                return Err(invalid(
                    "state_contract.presentation_overrides",
                    format!("missing canonical override '{required}'"),
                ));
            }
        }
        if self.roles.is_empty() {
            return Err(invalid("roles", "must contain at least one role entry"));
        }

        for (role_key, role) in &self.roles {
            if role_key.trim().is_empty() || role.id.trim().is_empty() {
                return Err(invalid("roles", "role key and id must not be empty"));
            }
            if !role.slots.is_empty() && !role.sources.is_empty() {
                return Err(invalid(
                    "roles",
                    format!("role '{role_key}' must declare either 'slots' or 'sources', not both"),
                ));
            }
            let assets = role.assets();
            if assets.is_empty() {
                return Err(invalid(
                    "roles",
                    format!("role '{role_key}' must declare at least one asset"),
                ));
            }
            for asset in assets.values() {
                validate_asset_ref("roles.assets", asset)?;
            }
            for state in CANONICAL_RUNTIME_ACTIONS
                .iter()
                .chain(CANONICAL_PRESENTATION_OVERRIDES.iter())
            {
                let target = role.states.get(*state).ok_or_else(|| {
                    invalid(
                        "roles.states",
                        format!("role '{role_key}' is missing state '{state}'"),
                    )
                })?;
                if *state == TAKEOVER_STATE {
                    if target != TAKEOVER_STATE {
                        return Err(invalid(
                            "roles.states.takeover",
                            format!(
                                "role '{role_key}' must map 'takeover' to 'takeover' (found '{target}')"
                            ),
                        ));
                    }
                    continue;
                }
                if !assets.contains_key(target) {
                    return Err(invalid(
                        "roles.states",
                        format!(
                            "role '{role_key}' maps state '{state}' to unknown asset key '{target}'"
                        ),
                    ));
                }
            }
        }
        Ok(())
    }

    /// Cross-check a loaded contract against the repository's immutable pin.
    pub fn validate_against_pin(
        &self,
        pin: &PinnedArtworkCursorRef,
    ) -> Result<(), CursorContractError> {
        pin.validate()?;
        if self.version != pin.contract_version {
            return Err(CursorContractError::PinMismatch {
                field: "contract_version",
                pinned: pin.contract_version.clone(),
                actual: self.version.clone(),
            });
        }
        if self.logical_size != pin.invariants.logical_size {
            return Err(CursorContractError::PinMismatch {
                field: "logical_size",
                pinned: pin.invariants.logical_size.to_string(),
                actual: self.logical_size.to_string(),
            });
        }
        if self.logical_anchor != pin.invariants.logical_anchor {
            return Err(CursorContractError::PinMismatch {
                field: "logical_anchor",
                pinned: format!("{:?}", pin.invariants.logical_anchor),
                actual: format!("{:?}", self.logical_anchor),
            });
        }
        if self.presentation_policy.preferred_path != pin.presentation_policy.preferred_path {
            return Err(CursorContractError::PinMismatch {
                field: "presentation_policy.preferred_path",
                pinned: pin.presentation_policy.preferred_path.clone(),
                actual: self.presentation_policy.preferred_path.clone(),
            });
        }
        if self.presentation_policy.cua_v2_fallback.profile
            != pin.presentation_policy.cua_v2_fallback.profile
        {
            return Err(CursorContractError::PinMismatch {
                field: "presentation_policy.cua_v2_fallback.profile",
                pinned: pin.presentation_policy.cua_v2_fallback.profile.clone(),
                actual: self.presentation_policy.cua_v2_fallback.profile.clone(),
            });
        }
        Ok(())
    }

    /// Resolve a role key and semantic state into a presentation action while enforcing
    /// native pointer takeover ownership and readback-gated terminal states.
    pub fn resolve_role_state<'a>(
        &'a self,
        role_key: &str,
        state: &'a str,
        readback_confirmed: bool,
    ) -> Result<CursorPresentationResolution<'a>, CursorContractError> {
        let role = self
            .roles
            .get(role_key)
            .ok_or_else(|| CursorContractError::UnknownRole {
                role: role_key.to_owned(),
            })?;
        let target = role
            .states
            .get(state)
            .ok_or_else(|| CursorContractError::UnknownState {
                role: role_key.to_owned(),
                state: state.to_owned(),
            })?;
        if state == TAKEOVER_STATE || target == TAKEOVER_STATE {
            return Ok(CursorPresentationResolution::HiddenForTakeover {
                role_id: &role.id,
                native_owner_preserved: true,
            });
        }
        if READBACK_REQUIRED_STATES.contains(&state) && !readback_confirmed {
            return Err(CursorContractError::UnconfirmedTerminalState {
                state: state.to_owned(),
            });
        }
        let asset = role
            .assets()
            .get(target)
            .ok_or_else(|| CursorContractError::UnknownState {
                role: role_key.to_owned(),
                state: state.to_owned(),
            })?;
        Ok(CursorPresentationResolution::TransparentRaster {
            role_id: &role.id,
            state,
            asset,
            logical_size: self.logical_size,
            logical_anchor: self.logical_anchor,
            preferred_path: &self.presentation_policy.preferred_path,
        })
    }

    /// Return the compatible CUA v2 vector fallback policy along with its fidelity note.
    #[must_use]
    pub fn cua_v2_fallback(&self) -> &CuaV2FallbackPolicy {
        &self.presentation_policy.cua_v2_fallback
    }
}

fn invalid(field: &'static str, reason: impl Into<String>) -> CursorContractError {
    CursorContractError::InvalidField {
        field,
        reason: reason.into(),
    }
}

fn validate_lower_hex(
    field: &'static str,
    value: &str,
    expected_len: usize,
) -> Result<(), CursorContractError> {
    if value.len() != expected_len
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err(invalid(
            field,
            format!("must be {expected_len} lowercase hex characters"),
        ));
    }
    Ok(())
}

fn validate_safe_relative_path(field: &'static str, path: &str) -> Result<(), CursorContractError> {
    if path.is_empty()
        || path.starts_with('/')
        || path.contains('\\')
        || path.contains(':')
        || path.contains('\0')
        || path
            .split('/')
            .any(|seg| seg.is_empty() || seg == "." || seg == "..")
    {
        return Err(invalid(field, format!("unsafe relative path '{path}'")));
    }
    Ok(())
}

fn validate_asset_ref(
    field: &'static str,
    asset: &BuddyCursorAssetRef,
) -> Result<(), CursorContractError> {
    validate_safe_relative_path(field, &asset.path)?;
    validate_lower_hex(field, &asset.sha256, 64)?;
    Ok(())
}

fn validate_presentation_policy(
    policy: &BuddyCursorPresentationPolicy,
) -> Result<(), CursorContractError> {
    if policy.preferred_path != PREFERRED_PRESENTATION_PATH {
        return Err(invalid(
            "presentation_policy.preferred_path",
            format!("must be '{PREFERRED_PRESENTATION_PATH}'"),
        ));
    }
    if policy.cua_v2_fallback.profile != CUA_V2_FALLBACK_PROFILE {
        return Err(invalid(
            "presentation_policy.cua_v2_fallback.profile",
            format!("must be '{CUA_V2_FALLBACK_PROFILE}'"),
        ));
    }
    if policy.cua_v2_fallback.fidelity_note.trim().is_empty() {
        return Err(invalid(
            "presentation_policy.cua_v2_fallback.fidelity_note",
            "must explicitly state vector fallback is approximate",
        ));
    }
    if policy.missing_or_unsupported.trim().is_empty() {
        return Err(invalid(
            "presentation_policy.missing_or_unsupported",
            "must describe safe native pointer fallback",
        ));
    }
    Ok(())
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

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

    #[test]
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

    #[test]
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

    #[test]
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
    }

    #[test]
    fn rejects_unknown_role_state_and_pin_mismatch() {
        let contract = BuddyCursorContract::from_json_bytes(
            &serde_json::to_vec(&sample_contract_json()).unwrap(),
        )
        .unwrap();
        assert!(matches!(
            contract.resolve_role_state("unregistered-role", "idle", true),
            Err(CursorContractError::UnknownRole { .. })
        ));
        assert!(matches!(
            contract.resolve_role_state("dynamic-studio-role", "nonexistent", true),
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
    }
}
