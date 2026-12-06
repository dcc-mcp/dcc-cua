//! Observation-space fallback metadata for semantic element clicks whose target
//! UIA node exposes no supported invoke/toggle/expand-collapse/legacy pattern.
//!
//! This module caches the enriched `ElementObservationBounds` produced during
//! snapshot capture (reusing [`crate::observation_bounds::read_element_observation_bounds`])
//! and attaches `bounds_observation`, `center_observation`, `bounds_confidence`,
//! `bounds_coordinate_mismatch`, `bounds_estimated_scale`, and (only when
//! confidence is `high`) `suggested_fallback: "pixel_click"` to
//! `UnsupportedAction` click errors. It never dispatches pixel input
//! automatically.

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use std::collections::HashMap;

use serde_json::Value;

use crate::observation_bounds::{
    BoundsConfidence, ElementObservationBounds, observation_point_in_image,
    read_element_observation_bounds,
};

use super::*;

/// Suggested fallback string emitted ONLY when `bounds_confidence == High`.
pub const SUGGESTED_FALLBACK_PIXEL_CLICK: &str = "pixel_click";

/// Per-observation cache of enriched element observation bounds, fenced to one
/// exact observation/session/PID/HWND.
///
/// Duplicate `element_index` or `element_token` keys resolve to `None` so an
/// ambiguous selector never returns bounds for the wrong element.
pub(super) struct ObservedElementBounds {
    observation_id: String,
    session_id: String,
    process_id: u32,
    window_handle: u64,
    observation_width: u32,
    observation_height: u32,
    by_index: HashMap<u32, Option<ElementObservationBounds>>,
    by_token: HashMap<String, Option<ElementObservationBounds>>,
}

impl ObservedElementBounds {
    fn from_snapshot(accessibility: &Value, observation: &ComputerUseObservation) -> Self {
        let mut by_index: HashMap<u32, Option<ElementObservationBounds>> = HashMap::new();
        let mut by_token: HashMap<String, Option<ElementObservationBounds>> = HashMap::new();
        for element in accessibility["elements"].as_array().into_iter().flatten() {
            let bounds = read_element_observation_bounds(element);
            if let Some(index) = element["element_index"]
                .as_u64()
                .and_then(|index| u32::try_from(index).ok())
            {
                by_index
                    .entry(index)
                    .and_modify(|existing| *existing = None)
                    .or_insert(bounds);
            }
            if let Some(token) = element["element_token"].as_str().filter(|token| {
                !token.is_empty() && token.chars().count() <= MAX_ELEMENT_TOKEN_CHARS
            }) {
                by_token
                    .entry(token.to_owned())
                    .and_modify(|existing| *existing = None)
                    .or_insert(bounds);
            }
        }
        Self {
            observation_id: observation.observation_id.clone(),
            session_id: observation.session_id.clone(),
            process_id: observation.process_id,
            window_handle: observation.window_handle,
            observation_width: observation.width,
            observation_height: observation.height,
            by_index,
            by_token,
        }
    }

    fn matches_observation(&self, observation: &ComputerUseObservation) -> bool {
        self.observation_id == observation.observation_id
            && self.session_id == observation.session_id
            && self.process_id == observation.process_id
            && self.window_handle == observation.window_handle
    }

    fn lookup(&self, action: &ComputerUseAction) -> Option<ElementObservationBounds> {
        if let Some(token) = action.element_token.as_deref() {
            return self.by_token.get(token).copied().flatten();
        }
        if let Some(index) = action.element_index {
            return self.by_index.get(&index).copied().flatten();
        }
        None
    }
}

impl ComputerUseSession {
    pub(super) fn remember_element_observation_bounds(
        &mut self,
        accessibility: &Value,
        observation: &ComputerUseObservation,
    ) {
        self.observed_element_bounds = Some(ObservedElementBounds::from_snapshot(
            accessibility,
            observation,
        ));
    }

    /// Enrich an `UnsupportedAction` error on a semantic element `click` with
    /// the cached observation-pixel bounds and confidence metadata from the
    /// matching snapshot. Never sends pixel input.
    #[cfg(any(windows, test))]
    pub(super) fn enrich_unsupported_element_click_error(
        &self,
        action: &ComputerUseAction,
        observation: &ComputerUseObservation,
        error: ComputerUseError,
    ) -> ComputerUseError {
        if action.action != "click"
            || error.code != ComputerUseErrorCode::UnsupportedAction
            || (action.element_index.is_none() && action.element_token.is_none())
        {
            return error;
        }
        let Some(cache) = self
            .observed_element_bounds
            .as_ref()
            .filter(|cache| cache.matches_observation(observation))
        else {
            return error;
        };
        let Some(bounds) = cache.lookup(action) else {
            return error;
        };
        apply_element_click_observation_fallback(
            error,
            bounds,
            cache.observation_width,
            cache.observation_height,
        )
    }
}

/// Attach observation-pixel fallback metadata to a `ComputerUseError`.
///
/// `suggested_fallback` is set to `"pixel_click"` ONLY when
/// `bounds.bounds_confidence == BoundsConfidence::High` and the center lies
/// inside the observation image. Lower confidence (for example a
/// coordinate-space mismatch in an embedded web view) or an out-of-image center
/// (high-confidence bounds may extend into the out-of-bounds margin) omits the
/// suggestion; raw bounds and center are always retained for diagnosis and are
/// never clamped.
#[cfg(any(windows, test))]
pub(super) fn apply_element_click_observation_fallback(
    error: ComputerUseError,
    bounds: ElementObservationBounds,
    observation_width: u32,
    observation_height: u32,
) -> ComputerUseError {
    let mut details = error.details.map(|existing| *existing).unwrap_or_default();
    details.bounds_observation = Some(bounds.bounds_observation);
    details.center_observation = Some(bounds.center_observation);
    details.observation_width = (observation_width > 0).then_some(observation_width);
    details.observation_height = (observation_height > 0).then_some(observation_height);
    details.bounds_confidence = Some(bounds.bounds_confidence);
    details.bounds_coordinate_mismatch = Some(bounds.bounds_coordinate_mismatch);
    details.bounds_estimated_scale = bounds.bounds_estimated_scale;
    let pixel_click_eligible = bounds.bounds_confidence == BoundsConfidence::High
        && observation_point_in_image(
            bounds.center_observation,
            observation_width,
            observation_height,
        );
    details.suggested_fallback =
        pixel_click_eligible.then(|| SUGGESTED_FALLBACK_PIXEL_CLICK.to_owned());
    ComputerUseError::new(error.code, error.message).with_details(details)
}

#[cfg(test)]
mod tests;
