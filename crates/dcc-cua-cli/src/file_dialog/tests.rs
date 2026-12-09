use rstest::rstest;

use super::validate_absolute_path;

#[rstest]
fn accepts_platform_absolute_path() {
    #[cfg(windows)]
    let absolute = "C:/pictures/photo.png";
    #[cfg(not(windows))]
    let absolute = "/tmp/photo.png";
    assert!(validate_absolute_path(absolute).is_ok());
}

#[rstest]
fn rejects_relative_path() {
    assert!(validate_absolute_path("relative/photo.png").is_err());
}

#[rstest]
fn rejects_path_with_line_breaks() {
    #[cfg(windows)]
    assert!(validate_absolute_path("C:/a\nC:/b").is_err());
    #[cfg(not(windows))]
    assert!(validate_absolute_path("/a\n/b").is_err());
}
