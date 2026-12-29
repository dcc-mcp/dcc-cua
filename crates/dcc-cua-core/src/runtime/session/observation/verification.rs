// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Cua AI, Inc.
//
// Predicate types and pure evaluator adapted from trycua/cua Driver 0.86.0,
// crates/cua-driver-contract/src/verification.rs and
// crates/cua-driver-core/src/expectation.rs. See THIRD_PARTY_LICENSES.md.
// The session collects only fresh, bound evidence through the current SDK.
use super::*;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct BoundsExpectation {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tolerance_px: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct ElementSelector {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    role: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    label_contains: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct WindowPredicate {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    exists: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    bounds: Option<BoundsExpectation>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct ElementPredicate {
    selector: ElementSelector,
    /// Assert that at least one trusted element matches the selector.
    ///
    /// Element walks are not yet exhaustive on every platform, so absence
    /// cannot be proven. `false` is rejected instead of returning an
    /// indefinitely-unknown predicate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    exists: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    value_equals: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    selected: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct StatePredicate {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    window: Option<WindowPredicate>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    element: Option<ElementPredicate>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum VerificationStatus {
    Satisfied,
    Unsatisfied,
    Unknown,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum UnknownReason {
    InvalidPredicate,
    UnsupportedPredicate,
    UntrustedSource,
    MultiMatch,
    TargetMissing,
    ObservationUnavailable,
    StabilityUnproven,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct PredicateOutcome {
    index: u64,
    status: VerificationStatus,
    unknown_reason: Option<UnknownReason>,
    /// Normalized, bounded JSON projection of the matched state.
    observed_json: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct VerifyStateOutput {
    status: VerificationStatus,
    stable: bool,
    elapsed_ms: u64,
    samples: u64,
    predicates: Vec<PredicateOutcome>,
}

#[derive(Debug, Clone, Default)]
struct ObservationSnapshot {
    window: Option<Value>,
    elements: Option<Vec<Value>>,
    element_source_trusted: bool,
    /// True only when the platform proved that its structured element walk
    /// completed without truncation. Negative element existence needs this.
    elements_complete: bool,
}
/// The search domain of one window read: the addressable `elements`, then the
/// display-only `observations` of the same walk, each marked `display_only`
/// so the evaluator prefers an addressable match.
fn observed_elements(structured: &Value) -> Option<Vec<Value>> {
    let mut elements = structured.get("elements")?.as_array()?.clone();
    if let Some(observations) = structured.get("observations").and_then(Value::as_array) {
        elements.extend(observations.iter().cloned().map(|mut row| {
            row["display_only"] = Value::Bool(true);
            row
        }));
    }
    Some(elements)
}

/// A read proves absence only when its walk was complete, it published
/// `observations`, and they were not cut at their row cap. A read without
/// `observations` (an older daemon, the X11 fallback) did not observe the
/// display-only rows, so it cannot rule them out.
fn observed_complete(structured: &Value) -> bool {
    structured.get("elements_complete").and_then(Value::as_bool) == Some(true)
        && structured.get("observations").is_some_and(Value::is_array)
        && structured
            .get("observations_truncated")
            .and_then(Value::as_bool)
            != Some(true)
}
fn invalid_predicate_message(expect: &[StatePredicate]) -> Option<String> {
    for (index, predicate) in expect.iter().enumerate() {
        if let Some(element) = predicate.element.as_ref() {
            if element.exists == Some(false) {
                return Some(format!(
                    "verify_state predicate {index} element.exists=false is unsupported because element snapshots are not exhaustive"
                ));
            }
            for (name, value) in [
                ("role", element.selector.role.as_deref()),
                ("label_contains", element.selector.label_contains.as_deref()),
            ] {
                if value.is_some_and(|value| value.trim().is_empty()) {
                    return Some(format!(
                        "verify_state predicate {index} selector {name} must not be empty"
                    ));
                }
            }
        }
    }
    None
}

fn status_label(status: VerificationStatus) -> &'static str {
    match status {
        VerificationStatus::Satisfied => "satisfied",
        VerificationStatus::Unsatisfied => "unsatisfied",
        VerificationStatus::Unknown => "unknown",
    }
}
fn evaluate_predicates(
    expect: &[StatePredicate],
    snapshot: &ObservationSnapshot,
) -> Vec<PredicateOutcome> {
    expect
        .iter()
        .enumerate()
        .map(|(index, predicate)| {
            let (status, reason, observed) = match (&predicate.window, &predicate.element) {
                (Some(window), None) => evaluate_window(window, snapshot.window.as_ref()),
                (None, Some(element)) => evaluate_element(element, snapshot),
                _ => (
                    VerificationStatus::Unknown,
                    Some(UnknownReason::InvalidPredicate),
                    None,
                ),
            };
            PredicateOutcome {
                index: index as u64,
                status,
                unknown_reason: reason,
                observed_json: observed.map(|value| bounded_json(&value)),
            }
        })
        .collect()
}

fn evaluate_window(
    predicate: &WindowPredicate,
    window: Option<&Value>,
) -> (VerificationStatus, Option<UnknownReason>, Option<Value>) {
    if predicate.exists.is_none() && predicate.bounds.is_none() {
        return (
            VerificationStatus::Unknown,
            Some(UnknownReason::InvalidPredicate),
            None,
        );
    }
    let exists = window.is_some();
    if predicate.exists.is_some_and(|expected| exists != expected) {
        return (
            VerificationStatus::Unsatisfied,
            None,
            Some(json!({"exists": exists})),
        );
    }
    let Some(window) = window else {
        return if predicate.exists == Some(false) && predicate.bounds.is_none() {
            (
                VerificationStatus::Satisfied,
                None,
                Some(json!({"exists": false})),
            )
        } else {
            (
                VerificationStatus::Unknown,
                Some(UnknownReason::TargetMissing),
                Some(json!({"exists": false})),
            )
        };
    };
    if let Some(expected) = &predicate.bounds {
        let Some(bounds) = window.get("bounds") else {
            return (
                VerificationStatus::Unknown,
                Some(UnknownReason::UnsupportedPredicate),
                Some(json!({"exists": true})),
            );
        };
        let tolerance = expected.tolerance_px.unwrap_or(1.0);
        let observed = [
            bounds.get("x").and_then(Value::as_f64),
            bounds.get("y").and_then(Value::as_f64),
            bounds.get("width").and_then(Value::as_f64),
            bounds.get("height").and_then(Value::as_f64),
        ];
        if observed.iter().any(Option::is_none) {
            return (
                VerificationStatus::Unknown,
                Some(UnknownReason::UnsupportedPredicate),
                Some(json!({"exists": true, "bounds": bounds})),
            );
        }
        let observed = [
            observed[0].unwrap(),
            observed[1].unwrap(),
            observed[2].unwrap(),
            observed[3].unwrap(),
        ];
        let expected_values = [expected.x, expected.y, expected.width, expected.height];
        if observed
            .iter()
            .zip(expected_values)
            .any(|(actual, expected)| (actual - expected).abs() > tolerance)
        {
            return (
                VerificationStatus::Unsatisfied,
                None,
                Some(json!({"exists": true, "bounds": bounds})),
            );
        }
    }
    (
        VerificationStatus::Satisfied,
        None,
        Some(json!({"exists": true, "bounds": window.get("bounds")})),
    )
}

fn evaluate_element(
    predicate: &ElementPredicate,
    snapshot: &ObservationSnapshot,
) -> (VerificationStatus, Option<UnknownReason>, Option<Value>) {
    if predicate.exists == Some(false) {
        return (
            VerificationStatus::Unknown,
            Some(UnknownReason::InvalidPredicate),
            None,
        );
    }
    if (predicate.selector.role.is_none() && predicate.selector.label_contains.is_none())
        || predicate
            .selector
            .role
            .as_deref()
            .is_some_and(|value| value.trim().is_empty())
        || predicate
            .selector
            .label_contains
            .as_deref()
            .is_some_and(|value| value.trim().is_empty())
    {
        return (
            VerificationStatus::Unknown,
            Some(UnknownReason::InvalidPredicate),
            None,
        );
    }
    if snapshot.window.is_none() {
        return (
            VerificationStatus::Unknown,
            Some(UnknownReason::TargetMissing),
            Some(json!({"window_exists": false})),
        );
    }
    if !snapshot.element_source_trusted {
        return (
            VerificationStatus::Unknown,
            Some(UnknownReason::UntrustedSource),
            None,
        );
    }
    let Some(elements) = snapshot.elements.as_ref() else {
        return (
            VerificationStatus::Unknown,
            Some(UnknownReason::ObservationUnavailable),
            None,
        );
    };
    let all_matches: Vec<&Value> = elements
        .iter()
        .filter(|element| selector_matches(&predicate.selector, element))
        .collect();
    // Observations may include display-only rows (static text, read-only
    // values) next to the addressable controls. A control's visible caption
    // is usually such a row, so a selector that matches a control keeps
    // resolving to that control alone; display-only rows are only the target
    // when no addressable element matches.
    let (addressable, display_only): (Vec<&Value>, Vec<&Value>) = all_matches
        .into_iter()
        .partition(|element| element.get("display_only").and_then(Value::as_bool) != Some(true));
    let matches = if addressable.is_empty() {
        display_only
    } else {
        addressable
    };
    if matches.is_empty() {
        let contains_untrusted_region = elements.iter().any(|element| {
            element.get("in_web_content").and_then(Value::as_bool) == Some(true)
                || target_is_in_web_area(element, elements)
        });
        if !snapshot.elements_complete || contains_untrusted_region {
            return (
                VerificationStatus::Unknown,
                Some(if contains_untrusted_region {
                    UnknownReason::UntrustedSource
                } else {
                    UnknownReason::ObservationUnavailable
                }),
                Some(json!({
                    "matches": 0,
                    "elements_complete": snapshot.elements_complete,
                    "contains_untrusted_region": contains_untrusted_region
                })),
            );
        }
        return match predicate.exists {
            Some(true) => (
                VerificationStatus::Unsatisfied,
                None,
                Some(json!({"matches": 0})),
            ),
            _ => (
                VerificationStatus::Unknown,
                Some(UnknownReason::TargetMissing),
                Some(json!({"matches": 0})),
            ),
        };
    }
    let trusted_matches: Vec<&Value> = matches
        .iter()
        .copied()
        .filter(|element| !target_is_in_web_area(element, elements))
        .collect();
    if trusted_matches.is_empty() {
        return (
            VerificationStatus::Unknown,
            Some(UnknownReason::UntrustedSource),
            Some(json!({"matches": matches.len()})),
        );
    }
    if trusted_matches.len() > 1
        && (predicate.value_equals.is_some()
            || predicate.enabled.is_some()
            || predicate.selected.is_some())
    {
        return (
            VerificationStatus::Unknown,
            Some(UnknownReason::MultiMatch),
            Some(json!({"matches": trusted_matches.len()})),
        );
    }
    if trusted_matches.len() > 1 {
        return (
            VerificationStatus::Satisfied,
            None,
            Some(json!({"matches": trusted_matches.len()})),
        );
    }
    let element = trusted_matches[0];
    for (field, expected) in [
        (
            "value",
            predicate
                .value_equals
                .as_ref()
                .map(|value| Value::String(value.clone())),
        ),
        ("enabled", predicate.enabled.map(Value::Bool)),
        ("selected", predicate.selected.map(Value::Bool)),
    ] {
        let Some(expected) = expected else {
            continue;
        };
        let Some(actual) = element.get(field) else {
            return (
                VerificationStatus::Unknown,
                Some(UnknownReason::UnsupportedPredicate),
                Some(project_element(element)),
            );
        };
        if actual != &expected {
            return (
                VerificationStatus::Unsatisfied,
                None,
                Some(project_element(element)),
            );
        }
    }
    (
        VerificationStatus::Satisfied,
        None,
        Some(project_element(element)),
    )
}

fn selector_matches(selector: &ElementSelector, element: &Value) -> bool {
    if let Some(role) = selector.role.as_deref()
        && !element
            .get("role")
            .and_then(Value::as_str)
            .is_some_and(|actual| normalized_role(actual) == normalized_role(role))
    {
        return false;
    }
    if let Some(label) = selector.label_contains.as_deref() {
        let needle = label.to_lowercase();
        if !element
            .get("label")
            .and_then(Value::as_str)
            .is_some_and(|actual| actual.to_lowercase().contains(&needle))
        {
            return false;
        }
    }
    true
}

fn normalized_role(role: &str) -> String {
    let normalized: String = role
        .chars()
        .filter(|character| character.is_ascii_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect();
    let normalized = normalized
        .strip_prefix("ax")
        .unwrap_or(&normalized)
        .to_owned();
    match normalized.as_str() {
        "pushbutton" => "button".to_owned(),
        "pagetab" | "tabitem" => "tab".to_owned(),
        _ => normalized,
    }
}

fn target_is_in_web_area(target: &Value, elements: &[Value]) -> bool {
    let by_index: HashMap<u64, &Value> = elements
        .iter()
        .filter_map(|element| {
            element
                .get("element_index")
                .and_then(Value::as_u64)
                .map(|index| (index, element))
        })
        .collect();
    let mut current = Some(target);
    for _ in 0..32 {
        let Some(element) = current else {
            break;
        };
        if element.get("in_web_content").and_then(Value::as_bool) == Some(true) {
            return true;
        }
        if element
            .get("role")
            .and_then(Value::as_str)
            .is_some_and(|role| {
                let normalized = role.to_ascii_lowercase().replace(['_', ' '], "");
                normalized.contains("webarea")
                    || normalized.contains("document")
                    || normalized == "embedded"
            })
        {
            return true;
        }
        current = element
            .get("parent_index")
            .and_then(Value::as_u64)
            .and_then(|index| by_index.get(&index).copied());
    }
    false
}

fn project_element(element: &Value) -> Value {
    let mut projection = serde_json::Map::new();
    for key in [
        "element_index",
        "role",
        "label",
        "value",
        "enabled",
        "selected",
        "checked",
        "expanded",
        "display_only",
        "frame",
    ] {
        if let Some(value) = element.get(key) {
            projection.insert(key.to_owned(), value.clone());
        }
    }
    Value::Object(projection)
}

fn bounded_json(value: &Value) -> String {
    let encoded = value.to_string();
    if encoded.len() <= 2_000 {
        return encoded;
    }
    // A partial JSON string can corrupt escapes and nested objects. Keep a
    // small, parseable diagnostic without echoing unbounded field contents.
    json!({"truncated": true, "original_bytes": encoded.len()}).to_string()
}

fn aggregate_status(outcomes: &[PredicateOutcome]) -> VerificationStatus {
    if outcomes
        .iter()
        .any(|outcome| outcome.status == VerificationStatus::Unsatisfied)
    {
        VerificationStatus::Unsatisfied
    } else if outcomes
        .iter()
        .any(|outcome| outcome.status == VerificationStatus::Unknown)
    {
        VerificationStatus::Unknown
    } else {
        VerificationStatus::Satisfied
    }
}

fn parse_predicates(expect: Value) -> ComputerUseResult<Vec<StatePredicate>> {
    let invalid = |reason| ComputerUseError::new(ComputerUseErrorCode::InvalidAction, reason);
    let predicates: Vec<StatePredicate> = serde_json::from_value(expect)
        .map_err(|_| invalid("invalid verify_state predicates".to_owned()))?;
    if let Some(message) = invalid_predicate_message(&predicates) {
        return Err(invalid(message));
    }
    for item in &predicates {
        match (&item.window, &item.element) {
            (Some(window), None) if window.exists.is_some() || window.bounds.is_some() => {}
            (None, Some(element))
                if element.selector.role.is_some() || element.selector.label_contains.is_some() => {
            }
            _ => {
                return Err(invalid(
                    "verify_state requires one nonempty window or element predicate".to_owned(),
                ));
            }
        }
        if let Some(bounds) = item.window.as_ref().and_then(|w| w.bounds.as_ref())
            && (bounds.width <= 0.0
                || bounds.height <= 0.0
                || !(0.0..=100.0).contains(&bounds.tolerance_px.unwrap_or(1.0)))
        {
            return Err(invalid("invalid verify_state window bounds".to_owned()));
        }
    }
    Ok(predicates)
}

fn sample(target: &WindowTarget, tree: Option<&Value>) -> ObservationSnapshot {
    let [x, y, width, height] = target.bounds;
    ObservationSnapshot {
        window: Some(json!({"bounds": {"x":x, "y":y, "width":width, "height":height}})),
        elements: tree.and_then(observed_elements),
        elements_complete: tree.is_some_and(observed_complete),
        element_source_trusted: tree.is_some_and(|s| s["degraded"] != true),
    }
}

#[derive(Default)]
struct Stability {
    samples: u64,
    consecutive: u64,
}

impl Stability {
    fn observe(&mut self, outcomes: &[PredicateOutcome], required: u64) -> bool {
        self.samples += 1;
        if aggregate_status(outcomes) == VerificationStatus::Satisfied {
            self.consecutive += 1;
        } else {
            self.consecutive = 0;
        }
        self.consecutive >= required
    }

    fn finish(self, mut predicates: Vec<PredicateOutcome>, stable: bool, elapsed_ms: u64) -> Value {
        if !stable && aggregate_status(&predicates) == VerificationStatus::Satisfied {
            for result in &mut predicates {
                result.status = VerificationStatus::Unknown;
                result.unknown_reason = Some(UnknownReason::StabilityUnproven);
            }
        }
        let status = aggregate_status(&predicates);
        let output = VerifyStateOutput {
            status,
            stable,
            elapsed_ms,
            samples: self.samples,
            predicates,
        };
        let text = format!(
            "verify_state: {} after {} sample(s) in {} ms",
            status_label(status),
            self.samples,
            elapsed_ms
        );
        json!({"content":[{"type":"text","text":text}],"structuredContent":output, "isError":false})
    }
}

impl ComputerUseSession {
    /// Driver 0.88 removed the verification tool. Keep the public tri-state
    /// contract local and acquire fresh evidence from the same exact window.
    pub async fn verify_state(
        &mut self,
        expect: Value,
        timeout_ms: Option<u64>,
        stable_samples: Option<u64>,
        include_screenshot: bool,
    ) -> ComputerUseResult<ComputerUseVerification> {
        self.ensure_active()?;
        validate_verify_state_request(&expect, timeout_ms, stable_samples)?;
        self.require_current_upstream_session_for_evidence()?;
        let predicates = parse_predicates(expect)?;
        let timeout = timeout_ms.unwrap_or(5000);
        if timeout == 0 && stable_samples.is_some_and(|count| count > 1) {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::InvalidAction,
                "verify_state timeout_ms=0 permits only one sample",
            ));
        }
        let required = stable_samples.unwrap_or(if timeout == 0 { 1 } else { 2 });
        let (verification, interrupted_read) = poll_verification(
            &predicates,
            Duration::from_millis(timeout),
            required,
            self,
            include_screenshot,
        )
        .await?;
        if interrupted_read {
            self.invalidate_action_observations();
        }
        Ok(verification)
    }
}

trait VerificationReader {
    async fn verification_sample(
        &mut self,
        elements: bool,
        include_screenshot: bool,
    ) -> ComputerUseResult<(ObservationSnapshot, Option<ComputerUseImage>)>;
}

impl VerificationReader for ComputerUseSession {
    async fn verification_sample(
        &mut self,
        elements: bool,
        include_screenshot: bool,
    ) -> ComputerUseResult<(ObservationSnapshot, Option<ComputerUseImage>)> {
        self.require_current_upstream_session_for_evidence()?;
        let target = self.require_observed_target_available().await?;
        let mut tree = None;
        let mut image = None;
        if elements || include_screenshot {
            self.require_observed_exact_window_observation_available()?;
            let result = self.call_bound_tool("get_window_state", json!({
                    "pid":target.pid, "window_id":target.window_id,
                    "include_accessibility_tree":elements, "include_screenshot":include_screenshot
                })).await?;
            self.require_observed_exact_window_observation_available()?;
            let current = self.require_observed_target_available().await?;
            if current.pid != target.pid
                || current.window_id != target.window_id
                || current.bounds != target.bounds
            {
                return Err(ComputerUseError::new(
                    ComputerUseErrorCode::StaleObservation,
                    "the bound window changed during verification",
                ));
            }
            if elements && !result.degraded {
                tree = result
                    .structured_json
                    .as_deref()
                    .and_then(|raw| serde_json::from_str(raw).ok());
            }
            if include_screenshot && let Some(item) = result.images.first() {
                let data = base64::engine::general_purpose::STANDARD
                    .decode(&item.data_base64)
                    .map_err(|error| {
                        ComputerUseError::new(
                            ComputerUseErrorCode::CaptureFailed,
                            error.to_string(),
                        )
                    })?;
                image = Some(ComputerUseImage {
                    data,
                    mime_type: item.mime_type.clone(),
                });
            }
        }
        Ok((sample(&target, tree.as_ref()), image))
    }
}

// A zero timeout means exactly one read without polling. All other budgets
// include both native evidence acquisition and the delay between samples.
async fn poll_verification(
    predicates: &[StatePredicate],
    timeout: Duration,
    required: u64,
    reader: &mut impl VerificationReader,
    include_screenshot: bool,
) -> ComputerUseResult<(ComputerUseVerification, bool)> {
    use tokio::time::{Instant, sleep_until, timeout_at};
    let started = Instant::now();
    let deadline = started + timeout;
    let elements = predicates.iter().any(|p| p.element.is_some());
    let mut stability = Stability::default();
    let mut last = None;
    let mut interrupted_read = false;
    let mut stable = false;
    while timeout.is_zero() || Instant::now() < deadline {
        let read = reader.verification_sample(elements, include_screenshot);
        let (observation, image) = if timeout.is_zero() {
            read.await?
        } else {
            match timeout_at(deadline, read).await {
                Ok(result) => result?,
                Err(_) => {
                    interrupted_read = true;
                    break;
                }
            }
        };
        let outcomes = evaluate_predicates(predicates, &observation);
        // Even an immediately ready future can consume its budget before
        // yielding. Do not count late evidence as a successful sample.
        if !timeout.is_zero() && Instant::now() >= deadline {
            interrupted_read = true;
            break;
        }
        stable = stability.observe(&outcomes, required);
        last = Some((outcomes, image));
        if stable || timeout.is_zero() {
            break;
        }
        sleep_until(deadline.min(Instant::now() + Duration::from_millis(100))).await;
    }
    let (outcomes, image) = if let (false, Some(completed)) = (interrupted_read, last) {
        completed
    } else {
        let unknown = (0..predicates.len())
            .map(|index| PredicateOutcome {
                index: index as u64,
                status: VerificationStatus::Unknown,
                unknown_reason: Some(UnknownReason::ObservationUnavailable),
                observed_json: None,
            })
            .collect();
        (unknown, None)
    };
    let value = stability.finish(outcomes, stable, started.elapsed().as_millis() as u64);
    Ok((ComputerUseVerification { value, image }, interrupted_read))
}

#[cfg(test)]
mod tests;
