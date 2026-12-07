//! Observation-image pixel mapping and subtree coordinate-space self-checks
//! for accessibility elements.
//!
//! Accessibility backends (such as Windows UIA) report element rectangles in
//! `virtual_desktop` coordinates, which can disagree with the exact-window
//! observation screenshot when an embedded web view (for example Qt WebEngine
//! or QML content under display scaling) reports a different scale than its
//! native host window.
//!
//! This module maps each element's `bounds` into `exact_window_image_pixels`
//! (`bounds_observation` and `center_observation`) and runs a per-subtree
//! consistency check against `source_rect`, marking mismatched subtrees with
//! `bounds_coordinate_mismatch: true`, `bounds_estimated_scale`, and
//! `bounds_confidence: "low"`.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::contracts::ComputerUseObservation;

/// Coordinate space label for `bounds_observation` / `center_observation`.
pub const BOUNDS_OBSERVATION_COORDINATE_SPACE: &str = "exact_window_image_pixels";

/// Coordinate space label for physical desktop pixel rectangles (`list`,
/// `window-state`, and `snapshot.coordinate_space.source_rect`).
pub const PHYSICAL_DESKTOP_COORDINATE_SPACE: &str = "physical_desktop_pixels";

const SCALE_OVERFLOW_THRESHOLD: f64 = 1.10;
const SCALE_UNDERFLOW_THRESHOLD: f64 = 0.90;
const PARENT_OVERFLOW_THRESHOLD: f64 = 1.15;
const AXIS_RATIO_TOLERANCE: f64 = 0.25;
const ROOT_AXIS_RATIO_TOLERANCE: f64 = 0.20;
const MIN_PARENT_REFERENCE_EXTENT: f64 = 64.0;
const ELEMENT_OUT_OF_BOUNDS_MARGIN_PX: f64 = 16.0;

/// Confidence level assigned to an element's `bounds_observation`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BoundsConfidence {
    /// Subtree bounds agree with `source_rect` and lie within the window.
    High,
    /// Subtree or element bounds disagree with `source_rect` (for example a
    /// DPI-scaled embedded web view overflowing its native host).
    Low,
}

/// Axis-aligned rectangle in floating-point pixel coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ObservationRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// 2D point in floating-point pixel coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ObservationPoint {
    pub x: f64,
    pub y: f64,
}

/// Parsed observation-space bounds and confidence metadata for one element.
///
/// Consumers (such as element-targeted click resolution) can read this struct
/// from any enriched accessibility element via [`read_element_observation_bounds`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ElementObservationBounds {
    pub bounds_observation: ObservationRect,
    pub center_observation: ObservationPoint,
    pub bounds_confidence: BoundsConfidence,
    pub bounds_coordinate_mismatch: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bounds_estimated_scale: Option<f64>,
}

/// Convert a Windows DPI value (96 = 100%, 144 = 150%) into a rounded scale factor.
#[must_use]
pub fn dpi_scale_from_dpi(dpi: u32) -> Option<f64> {
    (dpi > 0).then(|| round_2dp(f64::from(dpi) / 96.0))
}

/// Parse an accessibility element's `bounds` field from either object
/// (`{"x", "y", "width", "height"}`) or 4-element array (`[x, y, width, height]`)
/// representation, requiring finite coordinates and positive dimensions.
#[must_use]
pub fn parse_element_bounds(value: &Value) -> Option<ObservationRect> {
    let (x, y, width, height) = if let Some(object) = value.as_object() {
        (
            object.get("x")?.as_f64()?,
            object.get("y")?.as_f64()?,
            object.get("width")?.as_f64()?,
            object.get("height")?.as_f64()?,
        )
    } else {
        let array = value.as_array()?;
        if array.len() != 4 {
            return None;
        }
        (
            array[0].as_f64()?,
            array[1].as_f64()?,
            array[2].as_f64()?,
            array[3].as_f64()?,
        )
    };
    if !x.is_finite()
        || !y.is_finite()
        || !width.is_finite()
        || !height.is_finite()
        || width <= 0.0
        || height <= 0.0
    {
        return None;
    }
    Some(ObservationRect {
        x,
        y,
        width,
        height,
    })
}

/// Map a virtual-desktop rectangle into `exact_window_image_pixels` using
/// `source_rect` (`[x, y, width, height]` in physical desktop pixels) and the
/// observation image dimensions.
#[must_use]
pub fn map_rect_to_observation(
    bounds: ObservationRect,
    source_rect: [i32; 4],
    observation_width: u32,
    observation_height: u32,
) -> Option<ObservationRect> {
    if source_rect[2] <= 0
        || source_rect[3] <= 0
        || observation_width == 0
        || observation_height == 0
    {
        return None;
    }
    let src_x = f64::from(source_rect[0]);
    let src_y = f64::from(source_rect[1]);
    let src_w = f64::from(source_rect[2]);
    let src_h = f64::from(source_rect[3]);
    let scale_x = f64::from(observation_width) / src_w;
    let scale_y = f64::from(observation_height) / src_h;
    Some(ObservationRect {
        x: round_2dp((bounds.x - src_x) * scale_x),
        y: round_2dp((bounds.y - src_y) * scale_y),
        width: round_2dp(bounds.width * scale_x),
        height: round_2dp(bounds.height * scale_y),
    })
}

/// Return the center point of an [`ObservationRect`].
#[must_use]
pub fn rect_center(rect: ObservationRect) -> ObservationPoint {
    ObservationPoint {
        x: round_2dp(rect.x + rect.width / 2.0),
        y: round_2dp(rect.y + rect.height / 2.0),
    }
}

/// Whether a point lies inside an observation image's pixel coordinates.
///
/// Pixel coordinate validation accepts finite points in `[0, width) x [0, height)`.
/// High-confidence bounds can still have a center in the out-of-bounds margin
/// (`Extent::contains_center`); such a center is preserved for diagnosis
/// but must not be recommended as a pixel-click coordinate.
#[must_use]
pub fn observation_point_in_image(point: ObservationPoint, width: u32, height: u32) -> bool {
    width > 0
        && height > 0
        && point.x.is_finite()
        && point.y.is_finite()
        && point.x >= 0.0
        && point.y >= 0.0
        && point.x < f64::from(width)
        && point.y < f64::from(height)
}

/// Read the enriched observation-space bounds and confidence metadata back from
/// an accessibility element JSON object.
#[must_use]
pub fn read_element_observation_bounds(element: &Value) -> Option<ElementObservationBounds> {
    let bounds_observation = parse_element_bounds(element.get("bounds_observation")?)?;
    let center_obj = element.get("center_observation")?.as_object()?;
    let cx = center_obj.get("x")?.as_f64()?;
    let cy = center_obj.get("y")?.as_f64()?;
    if !cx.is_finite() || !cy.is_finite() {
        return None;
    }
    let bounds_confidence = match element.get("bounds_confidence")?.as_str()? {
        "high" => BoundsConfidence::High,
        "low" => BoundsConfidence::Low,
        _ => return None,
    };
    let bounds_coordinate_mismatch = element
        .get("bounds_coordinate_mismatch")
        .and_then(Value::as_bool)
        .unwrap_or(bounds_confidence == BoundsConfidence::Low);
    let bounds_estimated_scale = element
        .get("bounds_estimated_scale")
        .and_then(Value::as_f64)
        .filter(|scale| scale.is_finite() && *scale > 0.0);
    Some(ElementObservationBounds {
        bounds_observation,
        center_observation: ObservationPoint { x: cx, y: cy },
        bounds_confidence,
        bounds_coordinate_mismatch,
        bounds_estimated_scale,
    })
}

/// Enrich `accessibility["elements"]` in place with `bounds_observation`,
/// `center_observation`, `bounds_confidence`, `bounds_coordinate_mismatch`, and
/// `bounds_estimated_scale` using the observation's `source_rect` and image
/// dimensions.
pub fn enrich_accessibility_observation_bounds(
    accessibility: &mut Value,
    observation: &ComputerUseObservation,
) {
    enrich_accessibility_elements_for_space(
        accessibility,
        observation.source_rect,
        observation.width,
        observation.height,
    );
}

/// Enrich `accessibility["elements"]` in place for an explicit `source_rect`
/// and observation image size.
pub fn enrich_accessibility_elements_for_space(
    accessibility: &mut Value,
    source_rect: [i32; 4],
    observation_width: u32,
    observation_height: u32,
) {
    if source_rect[2] <= 0
        || source_rect[3] <= 0
        || observation_width == 0
        || observation_height == 0
    {
        return;
    }
    let Some(root_obj) = accessibility.as_object_mut() else {
        return;
    };
    let Some(elements) = root_obj.get_mut("elements").and_then(Value::as_array_mut) else {
        return;
    };

    let nodes: Vec<NodeInfo> = elements.iter().map(NodeInfo::from_value).collect();
    let tree = TreeStructure::from_nodes(&nodes);
    let visible_extents = compute_visible_extents(&nodes, &tree);
    let src = Extent::from_source_rect(source_rect);
    let (subtree_mismatch, subtree_scale) =
        detect_mismatched_subtrees(&nodes, &tree, &visible_extents, src);

    let mut mismatch_count = 0usize;
    for (index, element) in elements.iter_mut().enumerate() {
        let Some(element_obj) = element.as_object_mut() else {
            continue;
        };
        let Some(raw_bounds) = nodes[index].bounds else {
            continue;
        };
        let Some(obs_rect) = map_rect_to_observation(
            raw_bounds,
            source_rect,
            observation_width,
            observation_height,
        ) else {
            continue;
        };
        let center = rect_center(obs_rect);
        let center_outside = !nodes[index].offscreen && !src.contains_center(raw_bounds);
        let is_mismatch = subtree_mismatch[index] || center_outside;
        let confidence = if is_mismatch {
            mismatch_count += 1;
            BoundsConfidence::Low
        } else {
            BoundsConfidence::High
        };
        element_obj.insert(
            "bounds_observation".into(),
            json!({
                "x": obs_rect.x,
                "y": obs_rect.y,
                "width": obs_rect.width,
                "height": obs_rect.height,
            }),
        );
        element_obj.insert(
            "center_observation".into(),
            json!({
                "x": center.x,
                "y": center.y,
            }),
        );
        element_obj.insert("bounds_confidence".into(), json!(confidence));
        element_obj.insert("bounds_coordinate_mismatch".into(), json!(is_mismatch));
        if is_mismatch && let Some(scale) = subtree_scale[index] {
            element_obj.insert("bounds_estimated_scale".into(), json!(scale));
        }
    }

    root_obj.insert(
        "bounds_observation_coordinate_space".into(),
        json!(BOUNDS_OBSERVATION_COORDINATE_SPACE),
    );
    root_obj.insert(
        "bounds_coordinate_mismatch".into(),
        json!(mismatch_count > 0),
    );
    root_obj.insert("bounds_mismatch_count".into(), json!(mismatch_count));
}

#[derive(Debug, Clone, Copy)]
struct NodeInfo {
    depth: Option<u32>,
    bounds: Option<ObservationRect>,
    offscreen: bool,
}

impl NodeInfo {
    fn from_value(value: &Value) -> Self {
        Self {
            depth: value
                .get("depth")
                .and_then(Value::as_u64)
                .and_then(|d| u32::try_from(d).ok()),
            bounds: value.get("bounds").and_then(parse_element_bounds),
            offscreen: value
                .get("offscreen")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Extent {
    min_x: f64,
    min_y: f64,
    max_x: f64,
    max_y: f64,
}

impl Extent {
    fn from_rect(rect: ObservationRect) -> Self {
        Self {
            min_x: rect.x,
            min_y: rect.y,
            max_x: rect.x + rect.width,
            max_y: rect.y + rect.height,
        }
    }

    fn from_source_rect(source_rect: [i32; 4]) -> Self {
        let x = f64::from(source_rect[0]);
        let y = f64::from(source_rect[1]);
        let w = f64::from(source_rect[2]);
        let h = f64::from(source_rect[3]);
        Self {
            min_x: x,
            min_y: y,
            max_x: x + w,
            max_y: y + h,
        }
    }

    fn width(self) -> f64 {
        self.max_x - self.min_x
    }

    fn height(self) -> f64 {
        self.max_y - self.min_y
    }

    fn union(self, other: Self) -> Self {
        Self {
            min_x: self.min_x.min(other.min_x),
            min_y: self.min_y.min(other.min_y),
            max_x: self.max_x.max(other.max_x),
            max_y: self.max_y.max(other.max_y),
        }
    }

    fn overflows_horizontal(self, reference: Self) -> bool {
        let ref_w = reference.width();
        self.width() > ref_w * SCALE_OVERFLOW_THRESHOLD
            || self.max_x > reference.max_x + ref_w * (SCALE_OVERFLOW_THRESHOLD - 1.0)
            || self.min_x < reference.min_x - ref_w * (SCALE_OVERFLOW_THRESHOLD - 1.0)
    }

    fn overflows_vertical(self, reference: Self) -> bool {
        let ref_h = reference.height();
        self.height() > ref_h * SCALE_OVERFLOW_THRESHOLD
            || self.max_y > reference.max_y + ref_h * (SCALE_OVERFLOW_THRESHOLD - 1.0)
            || self.min_y < reference.min_y - ref_h * (SCALE_OVERFLOW_THRESHOLD - 1.0)
    }

    fn overflows_both_axes(self, reference: Self) -> bool {
        self.overflows_horizontal(reference) && self.overflows_vertical(reference)
    }

    fn overflows_either_axis(self, reference: Self) -> bool {
        self.overflows_horizontal(reference) || self.overflows_vertical(reference)
    }

    fn fits_within(self, reference: Self) -> bool {
        !self.overflows_either_axis(reference)
    }

    fn contains_center(self, rect: ObservationRect) -> bool {
        let cx = rect.x + rect.width / 2.0;
        let cy = rect.y + rect.height / 2.0;
        cx >= self.min_x - ELEMENT_OUT_OF_BOUNDS_MARGIN_PX
            && cx <= self.max_x + ELEMENT_OUT_OF_BOUNDS_MARGIN_PX
            && cy >= self.min_y - ELEMENT_OUT_OF_BOUNDS_MARGIN_PX
            && cy <= self.max_y + ELEMENT_OUT_OF_BOUNDS_MARGIN_PX
    }
}

struct TreeStructure {
    parent: Vec<Option<usize>>,
    children: Vec<Vec<usize>>,
}

impl TreeStructure {
    fn from_nodes(nodes: &[NodeInfo]) -> Self {
        let len = nodes.len();
        let mut parent = vec![None; len];
        let mut children = vec![Vec::new(); len];
        let mut stack: Vec<(usize, u32)> = Vec::new();

        for (index, node) in nodes.iter().enumerate() {
            let Some(depth) = node.depth else {
                continue;
            };
            while stack
                .last()
                .is_some_and(|&(_, prev_depth)| prev_depth >= depth)
            {
                stack.pop();
            }
            if let Some(&(parent_index, _)) = stack.last() {
                parent[index] = Some(parent_index);
                children[parent_index].push(index);
            }
            stack.push((index, depth));
        }

        Self { parent, children }
    }
}

fn compute_visible_extents(nodes: &[NodeInfo], tree: &TreeStructure) -> Vec<Option<Extent>> {
    let len = nodes.len();
    let mut extents: Vec<Option<Extent>> = nodes
        .iter()
        .map(|node| {
            (!node.offscreen)
                .then_some(node.bounds)
                .flatten()
                .map(Extent::from_rect)
        })
        .collect();

    for index in (0..len).rev() {
        if let Some(child_extent) = extents[index]
            && let Some(parent_index) = tree.parent[index]
        {
            extents[parent_index] = Some(match extents[parent_index] {
                Some(existing) => existing.union(child_extent),
                None => child_extent,
            });
        }
    }

    extents
}

fn detect_mismatched_subtrees(
    nodes: &[NodeInfo],
    tree: &TreeStructure,
    visible_extents: &[Option<Extent>],
    src: Extent,
) -> (Vec<bool>, Vec<Option<f64>>) {
    let len = nodes.len();
    let mut is_mismatch = vec![false; len];
    let mut estimated_scale: Vec<Option<f64>> = vec![None; len];

    for index in 0..len {
        if let Some(parent_index) = tree.parent[index]
            && is_mismatch[parent_index]
        {
            is_mismatch[index] = true;
            estimated_scale[index] = estimated_scale[parent_index];
            continue;
        }
        if nodes[index].offscreen {
            continue;
        }

        if nodes[index].depth == Some(0) {
            if let Some(scale) = detect_root_scale_mismatch(nodes[index].bounds, src) {
                is_mismatch[index] = true;
                estimated_scale[index] = Some(scale);
            }
            continue;
        }

        if let Some(scale) =
            detect_non_root_subtree_mismatch(index, nodes, tree, visible_extents, src)
        {
            is_mismatch[index] = true;
            estimated_scale[index] = Some(scale);
        }
    }

    (is_mismatch, estimated_scale)
}

fn detect_root_scale_mismatch(root_bounds: Option<ObservationRect>, src: Extent) -> Option<f64> {
    let bounds = root_bounds?;
    let rw = bounds.width / src.width();
    let rh = bounds.height / src.height();
    let both_large = rw > SCALE_OVERFLOW_THRESHOLD && rh > SCALE_OVERFLOW_THRESHOLD;
    let both_small = rw < SCALE_UNDERFLOW_THRESHOLD && rh < SCALE_UNDERFLOW_THRESHOLD;
    if (both_large || both_small) && (rw / rh - 1.0).abs() <= ROOT_AXIS_RATIO_TOLERANCE {
        Some(round_2dp((rw + rh) / 2.0))
    } else {
        None
    }
}

fn detect_non_root_subtree_mismatch(
    index: usize,
    nodes: &[NodeInfo],
    tree: &TreeStructure,
    visible_extents: &[Option<Extent>],
    src: Extent,
) -> Option<f64> {
    let own_extent = nodes[index].bounds.map(Extent::from_rect);
    let subtree_extent = visible_extents[index];

    if let Some(own) = own_extent {
        if own.overflows_both_axes(src) {
            return Some(estimate_overflow_scale(index, own, nodes, tree, src));
        }
        if let Some(scale) = detect_parent_scale_mismatch(index, own, nodes, tree, src) {
            return Some(scale);
        }
    }

    if let Some(sub) = subtree_extent
        && sub.overflows_both_axes(src)
    {
        // When this node's own bounds fit cleanly inside `source_rect` and a
        // single child subtree accounts for all overflow, defer to that child
        // so native sibling controls remain high confidence.
        let own_fits = own_extent.is_some_and(|own| own.fits_within(src));
        if own_fits && single_child_explains_overflow(index, tree, visible_extents, src) {
            return None;
        }
        return Some(estimate_overflow_scale(index, sub, nodes, tree, src));
    }

    None
}

fn single_child_explains_overflow(
    index: usize,
    tree: &TreeStructure,
    visible_extents: &[Option<Extent>],
    src: Extent,
) -> bool {
    let mut overflowing_children = 0usize;
    for &child in &tree.children[index] {
        if let Some(child_extent) = visible_extents[child]
            && child_extent.overflows_either_axis(src)
        {
            overflowing_children += 1;
            if overflowing_children > 1 {
                return false;
            }
        }
    }
    overflowing_children == 1
}

fn detect_parent_scale_mismatch(
    index: usize,
    own: Extent,
    nodes: &[NodeInfo],
    tree: &TreeStructure,
    src: Extent,
) -> Option<f64> {
    let parent_index = tree.parent[index]?;
    let parent_bounds = nodes[parent_index].bounds?;
    let parent_extent = Extent::from_rect(parent_bounds);
    if !parent_extent.fits_within(src)
        || parent_bounds.width < MIN_PARENT_REFERENCE_EXTENT
        || parent_bounds.height < MIN_PARENT_REFERENCE_EXTENT
    {
        return None;
    }
    let rw = own.width() / parent_bounds.width;
    let rh = own.height() / parent_bounds.height;
    if rw > PARENT_OVERFLOW_THRESHOLD
        && rh > PARENT_OVERFLOW_THRESHOLD
        && (rw / rh - 1.0).abs() <= AXIS_RATIO_TOLERANCE
    {
        Some(round_2dp((rw + rh) / 2.0))
    } else {
        None
    }
}

fn estimate_overflow_scale(
    index: usize,
    extent: Extent,
    nodes: &[NodeInfo],
    tree: &TreeStructure,
    src: Extent,
) -> f64 {
    let mut cursor = tree.parent[index];
    while let Some(ancestor) = cursor {
        if let Some(bounds) = nodes[ancestor].bounds {
            let ancestor_extent = Extent::from_rect(bounds);
            if ancestor_extent.fits_within(src)
                && bounds.width >= MIN_PARENT_REFERENCE_EXTENT
                && bounds.height >= MIN_PARENT_REFERENCE_EXTENT
                && extent.width() > bounds.width * SCALE_OVERFLOW_THRESHOLD
                && extent.height() > bounds.height * SCALE_OVERFLOW_THRESHOLD
            {
                let rw = extent.width() / bounds.width;
                let rh = extent.height() / bounds.height;
                return round_2dp((rw + rh) / 2.0);
            }
        }
        cursor = tree.parent[ancestor];
    }
    let rw = extent.width() / src.width();
    let rh = extent.height() / src.height();
    round_2dp((rw + rh) / 2.0)
}

fn round_2dp(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

#[cfg(test)]
mod tests;
