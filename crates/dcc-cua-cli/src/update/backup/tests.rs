use super::*;
use rstest::rstest;
use std::io::Read;

#[rstest]
fn rotates_one_previous_release_preserving_sdk_and_unowned_copies() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    let name = format!("dcc-cua{}", std::env::consts::EXE_SUFFIX);
    let executable = root.join(&name);
    let sdk = companion_binary_names()
        .iter()
        .find(|name| name.contains("sdk"))
        .unwrap();
    let historical = root.join("manual-backup");
    fs::write(&historical, b"user backup").unwrap();
    let staged = root.join("staged");
    fs::create_dir(&staged).unwrap();

    let update = |running, target, bytes: &'static [u8]| {
        fs::write(staged.join(&name), bytes).unwrap();
        fs::write(staged.join(sdk), bytes).unwrap();
        crate::update::install_runtime(
            &executable,
            &staged,
            |path| fs::copy(path, &executable).map(|_| ()),
            crate::update::replace_companion_binary,
            Some(ReleaseVersions { running, target }),
            None,
        )
    };
    let previous = root.join(ARCHIVE_NAME);
    let archived = |member: &str| {
        let mut archive = zip::ZipArchive::new(File::open(&previous).unwrap()).unwrap();
        let mut bytes = Vec::new();
        archive
            .by_name(member)
            .unwrap()
            .read_to_end(&mut bytes)
            .unwrap();
        bytes
    };

    fs::write(&executable, b"one").unwrap();
    fs::write(root.join(sdk), b"sdk-one").unwrap();
    update("1.0.0", "2.0.0", b"two").unwrap();
    assert_eq!(archived(&name), b"one");
    assert_eq!(archived(sdk), b"sdk-one");
    assert_eq!(
        read_metadata(&previous).unwrap().unwrap().previous_version,
        "1.0.0"
    );

    update("1.0.0", "2.0.0", b"two").unwrap();
    assert_eq!(archived(&name), b"one");
    assert!(update("1.0.0", "1.1.0", b"outdated").is_err());
    assert_eq!(fs::read(&executable).unwrap(), b"two");

    update("2.0.0", "3.0.0", b"three").unwrap();
    assert_eq!(archived(&name), b"two");
    assert_eq!(archived(sdk), b"two");
    assert_eq!(
        read_metadata(&previous).unwrap().unwrap().previous_version,
        "2.0.0"
    );
    assert_eq!(fs::read(historical).unwrap(), b"user backup");
}
