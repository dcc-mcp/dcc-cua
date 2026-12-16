use super::*;
use crate::update::tests::write_archive;
use rstest::rstest;

#[rstest]
fn stages_only_runtime_files_and_router_skill() {
    let fixture = tempfile::tempdir().unwrap();
    let archive = fixture.path().join("release");
    let extracted = fixture.path().join("extracted");
    let router = format!("{SKILL_PREFIX}/SKILL.md");
    write_archive(
        &archive,
        &[
            ("dcc-cua", b"native"),
            (router.as_str(), b"router"),
            ("README.md", b"unrelated"),
        ],
    );
    let staged = stage(&archive, &extracted, "dcc-cua", false).unwrap();
    assert_eq!(fs::read(extracted.join("dcc-cua")).unwrap(), b"native");
    assert_eq!(fs::read(extracted.join(router)).unwrap(), b"router");
    assert_eq!(staged.len(), 1);
    assert_eq!(staged[0].path, Path::new("SKILL.md"));
    assert!(!extracted.join("README.md").exists());
}

#[rstest]
fn refuses_noncanonical_filepaths() {
    for path in [
        "skills/../outside",
        "skills/a\\..\\outside",
        "skills/a:stream",
        "plugins//entry",
        "/assets/absolute",
    ] {
        assert!(!canonical_path(path));
    }
}
