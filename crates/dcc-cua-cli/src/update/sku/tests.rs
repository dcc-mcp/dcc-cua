use super::*;

#[cfg(windows)]
pub(in crate::update) fn write_archive(archive: &Path, files: &[(&str, &[u8])]) {
    use std::io::Write;

    let mut zip = zip::ZipWriter::new(File::create(archive).unwrap());
    for &(name, data) in files {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(data).unwrap();
    }
    zip.finish().unwrap();
}

#[cfg(not(windows))]
pub(in crate::update) fn write_archive(archive: &Path, files: &[(&str, &[u8])]) {
    let gzip = flate2::write::GzEncoder::new(
        File::create(archive).unwrap(),
        flate2::Compression::default(),
    );
    let mut tar = tar::Builder::new(gzip);
    for &(name, data) in files {
        let mut header = tar::Header::new_gnu();
        header.set_size(data.len() as u64);
        header.set_mode(0o755);
        tar.append_data(&mut header, name, data).unwrap();
    }
    tar.into_inner().unwrap().finish().unwrap();
}

#[test]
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
    let staged = stage(&archive, &extracted, "dcc-cua").unwrap();
    assert_eq!(fs::read(extracted.join("dcc-cua")).unwrap(), b"native");
    assert_eq!(fs::read(extracted.join(router)).unwrap(), b"router");
    assert_eq!(staged.len(), 1);
    assert_eq!(staged[0].path, Path::new("SKILL.md"));
    assert!(!extracted.join("README.md").exists());
}

#[test]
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
