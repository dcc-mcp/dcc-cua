use super::*;
use rstest::rstest;
use windows::Win32::Graphics::Gdi::{CreateCompatibleDC, DeleteDC, GetClipRgn, PtInRegion};

#[rstest]
fn native_clip_contains_only_sampled_neighborhoods() {
    // SAFETY: this private memory DC is never used to access desktop content.
    let dc = unsafe { CreateCompatibleDC(None) };
    assert!(!dc.0.is_null());
    let crop = [-117, 12, 133, 133];
    let samples = [[-117, 12, 33, 33], [-67, 62, 33, 33], [-17, 112, 33, 33]];
    assert!(select(dc, crop, &[]).is_err());
    assert!(select(dc, crop, &[[-118, 12, 33, 33]]).is_err());
    assert!(select(dc, crop, &samples).is_ok());
    let actual = Region::empty().unwrap();
    // SAFETY: read the DC's own copy after the temporary regions were freed.
    let obtained = unsafe { GetClipRgn(dc, actual.0) };
    unsafe {
        let _ = DeleteDC(dc);
    }
    assert_eq!(obtained, 1);
    for (x, y, expected) in [
        (0, 0, true),
        (32, 32, true),
        (33, 32, false),
        (60, 72, true),
        (132, 132, true),
        (110, 10, false),
        (10, 110, false),
    ] {
        assert_eq!(unsafe { PtInRegion(actual.0, x, y) }.as_bool(), expected);
    }
}
