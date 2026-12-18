//! Resolve a *verified* app area. A label by itself has no delivery path.
use super::*;
use crate::workbench_grid::{GridError, GridHit, locate_grid};

pub(super) fn bounded_area(safe: [i32; 4], area: [i32; 4], dpi: u32) -> bool {
    let [_, _, w, h] = area;
    (72..=480).contains(&dpi)
        && hints::contains(safe, area)
        && safe != area
        && (32..=4096).contains(&w)
        && (12..=4096).contains(&h)
        && w * h <= 1_500_000
        && w * 96 >= 180 * dpi as i32
        && h * 96 >= 120 * dpi as i32
}

pub(super) fn lookup(
    image: &[u8],
    width: i32,
    height: i32,
    dpi: u32,
    prior: Option<&Evidence>,
) -> Result<GridHit, Reason> {
    // The caller has already checked equality of both the entire source
    // rectangle's digest and every bound UIA identity on the delivery path.
    if let Some(old) = prior {
        return old.visual.clone().ok_or(Reason::Changed);
    }
    locate_grid(image, width as u32, height as u32, dpi)
        .map_err(|e| match e {
            GridError::Invalid => Reason::CardsUnverified,
            GridError::Ambiguous => Reason::Ambiguous,
            GridError::Unavailable => Reason::OcrUnavailable,
        })?
        .ok_or(Reason::Missing)
}

fn mapped(area: [i32; 4], hit: &GridHit) -> Option<([i32; 4], (i32, i32))> {
    let [x, y, w, h] = area;
    let [tx, ty, tw, th] = hit.tile;
    let [ix, iy, iw, ih] = hit.icon;
    if hit.rows < 2
        || hit.cols < 2
        || hit.rows.checked_mul(hit.cols)? > 48
        || !hints::contains([0, 0, w, h], hit.tile)
        || !hints::contains(hit.tile, hit.icon)
        || !hints::contains(hit.tile, hit.caption)
        || crate::occlusion::intersection(hit.icon, hit.caption).is_some()
    {
        return None;
    }
    let tile = [x.checked_add(tx)?, y.checked_add(ty)?, tw, th];
    let point = (
        x.checked_add(ix)?.checked_add(iw / 2)?,
        y.checked_add(iy)?.checked_add(ih / 2)?,
    );
    Some((tile, point))
}

pub(super) fn resolve(
    state: ExactWindowNativeState,
    grid: Grid,
    hit: GridHit,
    digest: [u8; 32],
    prior: Option<&Evidence>,
    active: &dyn Fn() -> bool,
) -> Result<ResultKind, Reason> {
    let (tile, point) = mapped(grid.area, &hit).ok_or(Reason::CardsUnverified)?;
    let consent_epoch = if grid.proposed_client.is_some() {
        Some(consent::input_epoch().ok_or(Reason::Changed)?)
    } else {
        None
    };
    let evidence = Evidence {
        grid,
        tile,
        point,
        visual: Some(hit),
        digest: Some(digest),
        consent_epoch,
    };
    if prior.is_some_and(|old| old != &evidence) || !active() || !evidence.owns_point(state) {
        return Err(Reason::Changed);
    }
    Ok(ResultKind::Unique(Candidate::Apps(Box::new(evidence))))
}

#[test]
fn workbench_auto_rejects_unverified_visual_geometry() {
    let area = [-980, 150, 480, 340];
    let mut hit = GridHit {
        tile: [14, 18, 108, 86],
        icon: [46, 18, 42, 42],
        caption: [14, 76, 108, 28],
        rows: 2,
        cols: 3,
    };
    assert_eq!(
        mapped(area, &hit),
        Some(([-966, 168, 108, 86], (-913, 189)))
    );
    hit.cols = 1;
    assert_eq!(mapped(area, &hit), None);
    hit.cols = 3;
    hit.caption = hit.icon;
    assert_eq!(mapped(area, &hit), None);
    hit.caption = [14, 76, 108, 29];
    assert_eq!(mapped(area, &hit), None);
}
