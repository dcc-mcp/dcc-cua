//! Cross-platform semantic tab group models, group-first lookup, and
//! browser-extension bridge request framing.
//!
//! Tab groups are strictly an indexing and lookup layer: they never grant
//! DOM interaction authority or bypass `exact_tab_binding` / `policy.json`.

use dcc_cua_core::{ComputerUseError, ComputerUseErrorCode, ComputerUseResult};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use url::Url;

pub const BROWSER_EXTENSION_PROTOCOL_SCHEMA: &str = "dcc-cua.browser-extension.v1";
pub const MAX_TAB_GROUP_TITLE_CHARS: usize = 128;
pub const MAX_TAB_GROUP_KEY_CHARS: usize = 128;
pub const MAX_TAB_GROUP_ORIGIN_PATTERNS: usize = 16;
pub const MAX_TAB_GROUP_ORIGIN_PATTERN_CHARS: usize = 256;
pub const MAX_TAB_GROUP_URL_HINT_CHARS: usize = 2_048;
pub const MAX_REQUEST_ID_CHARS: usize = 128;
pub const MAX_SESSION_NONCE_CHARS: usize = 64;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TabGroupColor {
    #[default]
    Grey,
    Blue,
    Red,
    Yellow,
    Green,
    Pink,
    Purple,
    Cyan,
    Orange,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TabGroupTrack {
    Native,
    Virtual,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TabGroupMatchKind {
    PairedTab,
    OriginHint,
    TitleHint,
    GroupTab,
    CreatedTab,
    None,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SemanticTabGroup {
    pub group_key: String,
    pub title: String,
    pub color: TabGroupColor,
    pub track: TabGroupTrack,
    pub native_group_id: Option<i64>,
    pub window_id: Option<i64>,
    pub collapsed: bool,
    pub origin_patterns: Vec<String>,
    pub paired_tab_ids: Vec<u64>,
    pub tab_ids: Vec<u64>,
    pub updated_at: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TabGroupResolution {
    pub group: SemanticTabGroup,
    pub track: TabGroupTrack,
    pub matched_by: TabGroupMatchKind,
    pub tab_id: Option<u64>,
    pub url: Option<String>,
    pub title: Option<String>,
    pub requires_explicit_pairing: bool,
    pub created: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata_unavailable: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TabCandidate {
    pub tab_id: u64,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub active: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BridgePairingContext {
    pub session_nonce: String,
    pub tab_id: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnsureTabGroupRequest {
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<TabGroupColor>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub origin_patterns: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssignTabToGroupRequest {
    pub group: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_tab_id: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<TabGroupColor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin_pattern: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolveTabInGroupRequest {
    pub group: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url_hint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title_hint: Option<String>,
    #[serde(default)]
    pub create_if_missing: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<TabGroupColor>,
}

/// Count a string in UTF-16 code units, matching JavaScript `String.length`.
/// The browser extension validates the same wire fields with `.length`, so a
/// Rust-only `chars().count()` check would let names through that the extension
/// then rejects (e.g. 65 emoji = 65 chars but 130 UTF-16 units).
fn utf16_len(value: &str) -> usize {
    value.encode_utf16().count()
}

/// Truncate to at most `max` UTF-16 code units without splitting a scalar value,
/// matching JavaScript `String.slice(0, max)` while keeping the Rust string valid.
fn take_utf16(value: &str, max: usize) -> String {
    let mut out = String::with_capacity(value.len());
    let mut used = 0usize;
    for ch in value.chars() {
        let width = ch.len_utf16();
        if used + width > max {
            break;
        }
        out.push(ch);
        used += width;
    }
    out
}

/// Normalize a human-readable group title or key into a deterministic slug.
pub fn normalize_group_key(raw: &str) -> ComputerUseResult<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || utf16_len(trimmed) > MAX_TAB_GROUP_TITLE_CHARS
        || has_control_chars(trimmed)
    {
        return Err(invalid(format!(
            "tab group name must be 1..={MAX_TAB_GROUP_TITLE_CHARS} printable characters"
        )));
    }
    let mut slug = String::with_capacity(trimmed.len());
    let mut prev_dash = false;
    for ch in trimmed.chars().flat_map(char::to_lowercase) {
        if ch.is_ascii_alphanumeric() || ('\u{4e00}'..='\u{9fff}').contains(&ch) {
            slug.push(ch);
            prev_dash = false;
        } else if !prev_dash && !slug.is_empty() {
            slug.push('-');
            prev_dash = true;
        }
    }
    while slug.ends_with('-') {
        slug.pop();
    }
    if slug.is_empty() {
        slug = trimmed.to_lowercase();
    }
    Ok(take_utf16(&slug, MAX_TAB_GROUP_KEY_CHARS))
}

/// Validate a bounded HTTP(S) URL hint with no embedded credentials.
pub fn validate_http_url_hint(raw: &str) -> ComputerUseResult<String> {
    if raw.is_empty() || utf16_len(raw) > MAX_TAB_GROUP_URL_HINT_CHARS {
        return Err(invalid(format!(
            "url_hint must be 1..={MAX_TAB_GROUP_URL_HINT_CHARS} characters"
        )));
    }
    let parsed = Url::parse(raw).map_err(|_| invalid("url_hint must be a valid HTTP(S) URL"))?;
    if !matches!(parsed.scheme(), "http" | "https")
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        return Err(invalid(
            "url_hint requires an HTTP(S) URL without embedded credentials",
        ));
    }
    let serialized: String = parsed.into();
    if serialized.chars().count() > MAX_TAB_GROUP_URL_HINT_CHARS {
        return Err(invalid(format!(
            "url_hint serialized URL exceeds {MAX_TAB_GROUP_URL_HINT_CHARS} characters"
        )));
    }
    Ok(serialized)
}

/// Validate a bounded HTTP(S) origin or URL prefix pattern with no embedded credentials.
pub fn validate_origin_pattern(raw: &str) -> ComputerUseResult<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || utf16_len(raw) > MAX_TAB_GROUP_ORIGIN_PATTERN_CHARS
        || has_control_chars(raw)
    {
        return Err(invalid(format!(
            "origin_pattern must be 1..={MAX_TAB_GROUP_ORIGIN_PATTERN_CHARS} printable characters"
        )));
    }
    let parsed = Url::parse(trimmed)
        .map_err(|_| invalid("origin_pattern must be a valid HTTP(S) origin or URL prefix"))?;
    if !matches!(parsed.scheme(), "http" | "https")
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        return Err(invalid(
            "origin_pattern requires an HTTP(S) URL without embedded credentials",
        ));
    }
    let path = parsed.path().trim_end_matches('/');
    let origin = parsed.origin().ascii_serialization();
    let normalized = if path.is_empty() {
        origin
    } else {
        format!("{origin}{path}")
    };
    if utf16_len(&normalized) > MAX_TAB_GROUP_ORIGIN_PATTERN_CHARS {
        return Err(invalid(format!(
            "origin_pattern exceeds {MAX_TAB_GROUP_ORIGIN_PATTERN_CHARS} characters"
        )));
    }
    Ok(normalized)
}

/// Resolve a tab inside a semantic group using deterministic group-first order:
/// 1. Currently paired tab if it belongs to the group AND is present in `candidates` (`requires_explicit_pairing = false`)
/// 2. Best `url_hint` match (exact URL > path prefix > same origin)
/// 3. Case-insensitive `title_hint` substring match
/// 4. Active or first tab in the group (when no unmatched hint was given)
/// 5. `None` (this helper is pure and never creates tabs; creation is extension-only)
pub fn resolve_candidate_in_group(
    group: &SemanticTabGroup,
    candidates: &[TabCandidate],
    paired_tab_id: Option<u64>,
    url_hint: Option<&str>,
    title_hint: Option<&str>,
) -> ComputerUseResult<TabGroupResolution> {
    let validated_url = url_hint.map(validate_http_url_hint).transpose()?;
    let normalized_title = title_hint
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_lowercase);

    // Priority 1: paired tab already belongs to this group AND is proven live in `candidates`.
    if let Some(paired_id) = paired_tab_id
        && (group.paired_tab_ids.contains(&paired_id) || group.tab_ids.contains(&paired_id))
        && let Some(paired_candidate) = candidates.iter().find(|tab| tab.tab_id == paired_id)
    {
        return Ok(TabGroupResolution {
            group: group.clone(),
            track: group.track,
            matched_by: TabGroupMatchKind::PairedTab,
            tab_id: Some(paired_id),
            url: paired_candidate.url.clone(),
            title: paired_candidate.title.clone(),
            requires_explicit_pairing: false,
            created: false,
            metadata_unavailable: None,
        });
    }

    let group_tabs: Vec<&TabCandidate> = candidates
        .iter()
        .filter(|tab| group.tab_ids.contains(&tab.tab_id))
        .collect();

    // Priority 2: matching URL / origin hint within the group.
    if let Some(ref hint) = validated_url {
        let mut best: Option<(&TabCandidate, u8)> = None;
        for tab in &group_tabs {
            let score = url_match_score(tab.url.as_deref(), hint);
            if score == 0 {
                continue;
            }
            let replace = match best {
                None => true,
                Some((prev, prev_score)) => {
                    score > prev_score || (score == prev_score && tab.active && !prev.active)
                }
            };
            if replace {
                best = Some((tab, score));
            }
        }
        if let Some((tab, _)) = best {
            return Ok(TabGroupResolution {
                group: group.clone(),
                track: group.track,
                matched_by: TabGroupMatchKind::OriginHint,
                tab_id: Some(tab.tab_id),
                url: tab.url.clone(),
                title: tab.title.clone(),
                requires_explicit_pairing: Some(tab.tab_id) != paired_tab_id,
                created: false,
                metadata_unavailable: None,
            });
        }
    }

    // Priority 3: matching title hint within the group.
    if let Some(ref needle) = normalized_title {
        let matched = group_tabs
            .iter()
            .copied()
            .find(|tab| {
                tab.active
                    && tab
                        .title
                        .as_deref()
                        .is_some_and(|title| title.to_lowercase().contains(needle))
            })
            .or_else(|| {
                group_tabs.iter().copied().find(|tab| {
                    tab.title
                        .as_deref()
                        .is_some_and(|title| title.to_lowercase().contains(needle))
                })
            });
        if let Some(tab) = matched {
            return Ok(TabGroupResolution {
                group: group.clone(),
                track: group.track,
                matched_by: TabGroupMatchKind::TitleHint,
                tab_id: Some(tab.tab_id),
                url: tab.url.clone(),
                title: tab.title.clone(),
                requires_explicit_pairing: Some(tab.tab_id) != paired_tab_id,
                created: false,
                metadata_unavailable: None,
            });
        }
    }

    // Priority 4: existing tab in group when no unmatched hint was requested.
    if validated_url.is_none()
        && normalized_title.is_none()
        && let Some(tab) = group_tabs
            .iter()
            .copied()
            .find(|tab| tab.active)
            .or_else(|| group_tabs.first().copied())
    {
        return Ok(TabGroupResolution {
            group: group.clone(),
            track: group.track,
            matched_by: TabGroupMatchKind::GroupTab,
            tab_id: Some(tab.tab_id),
            url: tab.url.clone(),
            title: tab.title.clone(),
            requires_explicit_pairing: Some(tab.tab_id) != paired_tab_id,
            created: false,
            metadata_unavailable: None,
        });
    }

    Ok(TabGroupResolution {
        group: group.clone(),
        track: group.track,
        matched_by: TabGroupMatchKind::None,
        tab_id: None,
        url: None,
        title: None,
        requires_explicit_pairing: true,
        created: false,
        metadata_unavailable: None,
    })
}

pub fn frame_list_tab_groups_request(
    request_id: &str,
    pairing: &BridgePairingContext,
) -> ComputerUseResult<Value> {
    validate_bridge_envelope(request_id, pairing)?;
    Ok(json!({
        "schema": BROWSER_EXTENSION_PROTOCOL_SCHEMA,
        "request_id": request_id,
        "method": "list_tab_groups",
        "session_nonce": pairing.session_nonce,
        "tab_id": pairing.tab_id,
    }))
}

pub fn frame_ensure_tab_group_request(
    request_id: &str,
    pairing: &BridgePairingContext,
    request: &EnsureTabGroupRequest,
) -> ComputerUseResult<Value> {
    validate_bridge_envelope(request_id, pairing)?;
    validate_raw_bounded_printable(&request.title, "title", MAX_TAB_GROUP_TITLE_CHARS)?;
    let _ = normalize_group_key(&request.title)?;
    if request.origin_patterns.len() > MAX_TAB_GROUP_ORIGIN_PATTERNS {
        return Err(invalid(format!(
            "origin_patterns must contain at most {MAX_TAB_GROUP_ORIGIN_PATTERNS} entries"
        )));
    }
    let validated_patterns = request
        .origin_patterns
        .iter()
        .map(|pattern| validate_origin_pattern(pattern))
        .collect::<ComputerUseResult<Vec<_>>>()?;
    let mut payload = json!({
        "schema": BROWSER_EXTENSION_PROTOCOL_SCHEMA,
        "request_id": request_id,
        "method": "ensure_tab_group",
        "session_nonce": pairing.session_nonce,
        "tab_id": pairing.tab_id,
        "title": request.title,
    });
    if let Some(color) = request.color {
        payload["color"] = json!(color);
    }
    if !validated_patterns.is_empty() {
        payload["origin_patterns"] = json!(validated_patterns);
    }
    Ok(payload)
}

pub fn frame_assign_tab_to_group_request(
    request_id: &str,
    pairing: &BridgePairingContext,
    request: &AssignTabToGroupRequest,
) -> ComputerUseResult<Value> {
    validate_bridge_envelope(request_id, pairing)?;
    validate_raw_bounded_printable(&request.group, "group", MAX_TAB_GROUP_TITLE_CHARS)?;
    let _ = normalize_group_key(&request.group)?;
    if let Some(target_tab_id) = request.target_tab_id
        && target_tab_id == 0
    {
        return Err(invalid("target_tab_id must be a positive integer"));
    }
    let validated_pattern = request
        .origin_pattern
        .as_deref()
        .map(validate_origin_pattern)
        .transpose()?;
    let mut payload = json!({
        "schema": BROWSER_EXTENSION_PROTOCOL_SCHEMA,
        "request_id": request_id,
        "method": "assign_tab_to_group",
        "session_nonce": pairing.session_nonce,
        "tab_id": pairing.tab_id,
        "group": request.group,
    });
    if let Some(target_tab_id) = request.target_tab_id {
        payload["target_tab_id"] = json!(target_tab_id);
    }
    if let Some(color) = request.color {
        payload["color"] = json!(color);
    }
    if let Some(pattern) = validated_pattern {
        payload["origin_pattern"] = json!(pattern);
    }
    Ok(payload)
}

pub fn frame_resolve_tab_in_group_request(
    request_id: &str,
    pairing: &BridgePairingContext,
    request: &ResolveTabInGroupRequest,
) -> ComputerUseResult<Value> {
    validate_bridge_envelope(request_id, pairing)?;
    validate_raw_bounded_printable(&request.group, "group", MAX_TAB_GROUP_TITLE_CHARS)?;
    let _ = normalize_group_key(&request.group)?;
    let validated_url = request
        .url_hint
        .as_deref()
        .map(validate_http_url_hint)
        .transpose()?;
    if let Some(title_hint) = request.title_hint.as_deref() {
        validate_raw_bounded_printable(title_hint, "title_hint", MAX_TAB_GROUP_TITLE_CHARS)?;
    }
    let mut payload = json!({
        "schema": BROWSER_EXTENSION_PROTOCOL_SCHEMA,
        "request_id": request_id,
        "method": "resolve_tab_in_group",
        "session_nonce": pairing.session_nonce,
        "tab_id": pairing.tab_id,
        "group": request.group,
        "create_if_missing": request.create_if_missing,
    });
    if let Some(url_hint) = validated_url {
        payload["url_hint"] = json!(url_hint);
    }
    if let Some(title_hint) = request.title_hint.as_deref() {
        payload["title_hint"] = json!(title_hint);
    }
    if let Some(color) = request.color {
        payload["color"] = json!(color);
    }
    Ok(payload)
}

fn validate_bridge_envelope(
    request_id: &str,
    pairing: &BridgePairingContext,
) -> ComputerUseResult<()> {
    if request_id.is_empty()
        || utf16_len(request_id) > MAX_REQUEST_ID_CHARS
        || has_control_chars(request_id)
    {
        return Err(invalid(format!(
            "request_id must be 1..={MAX_REQUEST_ID_CHARS} printable characters"
        )));
    }
    if pairing.session_nonce.is_empty()
        || utf16_len(&pairing.session_nonce) > MAX_SESSION_NONCE_CHARS
        || has_control_chars(&pairing.session_nonce)
    {
        return Err(invalid(format!(
            "session_nonce must be 1..={MAX_SESSION_NONCE_CHARS} printable characters"
        )));
    }
    if pairing.tab_id == 0 {
        return Err(invalid("pairing tab_id must be a positive integer"));
    }
    Ok(())
}

fn url_match_score(tab_url: Option<&str>, hint: &str) -> u8 {
    let Some(tab_url) = tab_url else {
        return 0;
    };
    let (Ok(candidate), Ok(hint_url)) = (Url::parse(tab_url), Url::parse(hint)) else {
        return 0;
    };
    if candidate.as_str() == hint_url.as_str() {
        return 3;
    }
    if candidate.origin() != hint_url.origin() {
        return 0;
    }
    let hint_path = hint_url.path().trim_end_matches('/');
    if !hint_path.is_empty()
        && (candidate.path() == hint_path
            || candidate
                .path()
                .strip_prefix(hint_path)
                .is_some_and(|rest| rest.starts_with('/')))
    {
        return 2;
    }
    1
}

fn validate_raw_bounded_printable(
    raw: &str,
    field: &str,
    max_chars: usize,
) -> ComputerUseResult<()> {
    if raw.trim().is_empty() || utf16_len(raw) > max_chars || has_control_chars(raw) {
        return Err(invalid(format!(
            "{field} must be 1..={max_chars} printable characters"
        )));
    }
    Ok(())
}

fn has_control_chars(value: &str) -> bool {
    value.chars().any(char::is_control)
}

fn invalid(message: impl Into<String>) -> ComputerUseError {
    ComputerUseError::new(ComputerUseErrorCode::InvalidAction, message)
}
