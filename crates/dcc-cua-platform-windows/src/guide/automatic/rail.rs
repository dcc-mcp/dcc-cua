//! Bound inspection of the WeCom fixed navigation column. A sidebar match
//! cannot become a Workbench application target or a client-selected crop.
use super::*;
use crate::workbench_ocr::rail as ocr;

#[derive(Default, Serialize)]
pub struct Report {
    signed_layout: bool,
    embedded_view: bool,
    child_outside_strip: bool,
    child_intersects_strip: bool,
    layout_verified: bool,
    controls_clear: bool,
    strip_read: bool,
    accent_on_label: bool,
    accent_on_icon: bool,
    #[serde(flatten)]
    recognition: ocr::Checks,
}

#[derive(PartialEq, Eq)]
pub struct Target {
    host: Host,
    client: RegionBounds,
    strip: RegionBounds,
    pub(super) tile: [i32; 4],
    digest: [u8; 32],
    epoch: u32,
}
impl Target {
    pub(super) fn point(&self) -> (i32, i32) {
        let [x, y, w, h] = self.tile;
        (x + w / 2, y + h / 2)
    }
    pub(super) fn current(&self) -> bool {
        consent::current(Some(self.epoch), consent::input_epoch())
    }
    pub(super) fn owns_point(&self, state: ExactWindowNativeState) -> bool {
        self.current()
            && self.host.owns_point(state, self.point())
            && region::client(state) == Some(self.client)
            && region::rail_interior(self.client, state.dpi) == Some(self.strip)
            && region::protection::check_rail(state, self.client).is_ok()
    }
}

// An accent on the approved caption and its icon can veto input. It never
// supplies input authority or proves that the linked document has loaded.
fn accent(pixels: &[u8], width: usize, [x, y, w, h]: [i32; 4]) -> bool {
    if width == 0
        || width > 360
        || x < 0
        || y < 0
        || w < 1
        || h < 1
        || (x as usize + w as usize) > width
        || y as usize + h as usize > pixels.len() / (width * 4)
    {
        return false;
    }
    let mut blue = 0usize;
    for row in pixels
        .chunks_exact(width * 4)
        .skip(y as usize)
        .take(h as usize)
    {
        for p in row
            .as_chunks::<4>()
            .0
            .iter()
            .skip(x as usize)
            .take(w as usize)
        {
            let (b, g, r) = (u16::from(p[0]), u16::from(p[1]), u16::from(p[2]));
            blue += usize::from(b >= 145 && b > r + 60 && b > g + 20 && g > r + 10);
        }
    }
    blue >= 8 && 100 * blue >= 3 * w as usize * h as usize
}

#[test]
fn workbench_auto_rail_accent_is_only_a_local_readback_hint() {
    let mut image = vec![255; 80 * 40 * 4];
    let r = [40, 10, 36, 15];
    assert!(!accent(&image, 80, r));
    for i in 0..36 {
        let start = (11 * 80 + 40 + i) * 4;
        image[start..start + 4].copy_from_slice(&[230, 130, 40, 255]);
    }
    assert!(accent(&image, 80, r));
    assert!(!accent(&image, 80, [0, 10, 36, 15]));
    assert!(!accent(&image, 80, [40, 10, 46, 15]));
}

fn supported(native: &Probe, host_count: usize, report: &mut Report) -> bool {
    report.signed_layout = native.known_layout;
    report.embedded_view = native.has_same_process_child || native.has_other_process_child;
    report.child_intersects_strip = native.native_overlap;
    report.child_outside_strip =
        (native.same_process_visible || native.visible_foreign) && !native.native_overlap;
    // An unrelated pane to the right cannot veto or authorize a rail match.
    // A single overlapping pixel from any child invalidates the entire strip.
    report.signed_layout
        && report.embedded_view
        && !report.child_intersects_strip
        && host_count == 1
}

#[test]
fn workbench_auto_rail_rejects_child_overlap_even_if_the_owner_is_trusted() {
    let mut p = Probe {
        known_layout: true,
        has_same_process_child: true,
        same_process_visible: true,
        ..Default::default()
    };
    let mut r = Report::default();
    assert!(supported(&p, 1, &mut r) && r.child_outside_strip);
    p.visible_foreign = true;
    assert!(supported(&p, 1, &mut r));
    p.native_overlap = true;
    assert!(!supported(&p, 1, &mut r));
    p.native_overlap = false;
    assert!(!supported(&p, 2, &mut r));
    p.known_layout = false;
    assert!(!supported(&p, 1, &mut r));
}

pub(super) fn inspect(
    state: ExactWindowNativeState,
    active: &dyn Fn() -> bool,
    prior: Option<&Target>,
    report: &mut Report,
) -> Result<Target, Reason> {
    if !region::same(state, active) {
        return Err(Reason::Target);
    }
    let client = region::client(state).ok_or(Reason::Target)?;
    let strip = region::rail_interior(client, state.dpi).ok_or(Reason::AreaUnverified)?;
    let epoch = consent::input_epoch().ok_or(Reason::Interrupted)?;
    let same = || {
        active()
            && consent::input_epoch() == Some(epoch)
            && region::same(state, active)
            && region::client(state) == Some(client)
    };
    if prior.is_some_and(|old| old.client != client || old.strip != strip || old.epoch != epoch) {
        return Err(Reason::Changed);
    }
    let mut native = Probe::default();
    let hosts = host::discover(state, rect(strip), &mut native, &same)?;
    if !supported(&native, hosts.len(), report) {
        return Err(Reason::RootStructure);
    }
    let host = hosts[0];
    report.layout_verified = true;
    region::protection::check_rail(state, client)?;
    // Exclude any dialog, password editor or conflicting control. The
    // protected app-area code still vetoes every caret, including one
    // positively located well outside this separately authorized rail.
    region::protection::inspect(state, strip, Some(strip), &same).map_err(|_| {
        if same() {
            Reason::SensitiveContext
        } else {
            Reason::Changed
        }
    })?;
    report.controls_clear = true;
    let current =
        || same() && host.live(state) && region::protection::check_rail(state, client).is_ok();
    let (icons, columns) =
        region::capture::read_icons(state, client, &current).ok_or(Reason::Occluded)?;
    if !ocr::horizontal(&icons, columns, state.dpi, &mut report.recognition) {
        return Err(Reason::AreaUnverified);
    }
    let pixels = region::capture::read_rail(state, client, &current).ok_or(Reason::Occluded)?;
    if !icons
        .chunks_exact(columns * 4)
        .zip(pixels.chunks_exact(strip.width as usize * 4))
        .all(|(a, b)| a == &b[..a.len()])
    {
        return Err(Reason::Changed);
    }
    drop(icons);
    report.strip_read = true;
    let digest: [u8; 32] = Sha256::digest(&*pixels).into();
    let tile = if let Some(old) = prior {
        if digest != old.digest || host != old.host {
            return Err(Reason::Changed);
        }
        old.tile
    } else {
        let [dx, dy, w, h] = ocr::recognize(
            &pixels,
            strip.width as u32,
            strip.height as u32,
            state.dpi,
            &mut report.recognition,
        )
        .map_err(|e| match e {
            RecognitionError::Unavailable => Reason::OcrUnavailable,
            RecognitionError::Invalid => Reason::Ineligible,
            RecognitionError::Ambiguous => Reason::Ambiguous,
        })?
        .ok_or(Reason::Missing)?;
        report.accent_on_label = accent(&pixels, strip.width as usize, [dx, dy, w, h]);
        report.accent_on_icon = accent(&pixels, strip.width as usize, [0, dy, dx, h]);
        [
            strip.x.checked_add(dx).ok_or(Reason::Changed)?,
            strip.y.checked_add(dy).ok_or(Reason::Changed)?,
            w,
            h,
        ]
    };
    drop(pixels);
    let target = Target {
        host,
        client,
        strip,
        tile,
        digest,
        epoch,
    };
    if !hints::contains(rect(strip), tile)
        || !current()
        || !target.owns_point(state)
        || prior.is_some_and(|old| old != &target)
    {
        return Err(Reason::Changed);
    }
    Ok(target)
}

impl Report {
    pub(super) fn highlighted(&self) -> bool {
        self.accent_on_label && self.accent_on_icon
    }
}

pub(super) fn query(
    state: ExactWindowNativeState,
    active: &dyn Fn() -> bool,
    inspect_only: bool,
    prior: Option<&Target>,
) -> ResultKind {
    let mut report = Report::default();
    let result = inspect(state, active, prior, &mut report);
    if inspect_only {
        ResultKind::RailReport(report, result.err().unwrap_or(Reason::Ready))
    } else {
        match result {
            Ok(t) if report.accent_on_icon && report.accent_on_label => {
                ResultKind::Hint(bounds(t.tile))
            }
            Ok(_) if report.accent_on_icon || report.accent_on_label => {
                ResultKind::Refused(Reason::Ambiguous)
            }
            Ok(t) => ResultKind::Unique(Candidate::Rail(t)),
            Err(code) => ResultKind::Refused(code),
        }
    }
}

#[test]
fn workbench_auto_rail_excludes_avatar_conversations_footer_and_app_area() {
    for dpi in [96, 120, 144, 168, 192, 240, 288, 384] {
        let d = |n: i32| n * dpi / 96;
        let c = bounds([-2720, -65, d(1200), d(950)]);
        let r = region::rail_interior(c, dpi as u32).unwrap();
        assert!(r.x >= c.x + d(6) && r.x + r.width <= c.x + d(96));
        assert!(r.y >= c.y + d(104) && r.y + r.height <= c.y + c.height - d(132));
        assert!(
            crate::occlusion::intersection(rect(r), rect(region::inset(c, dpi as u32).unwrap()))
                .is_none()
        );
    }
    assert!(region::rail_interior(bounds([0, 0, 530, 640]), 96).is_none());
    assert!(region::rail_interior(bounds([0, 0, 1640, 540]), 96).is_none());
    assert!(region::rail_interior(bounds([i32::MAX - 8, 0, 1400, 900]), 96).is_none());
}
