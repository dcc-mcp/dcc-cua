use super::{
    companion_binary_names, install_runtime, latest_release_assets, lock_installation,
    release_archive_name, replace_companion_binary, should_install_release, update_entry_name,
};
use rstest::rstest;
use self_update::update::{Release, ReleaseAsset};
use std::path::{Path, PathBuf};
use std::{fs, io};

fn update_fixture(root: &Path) -> (PathBuf, PathBuf) {
    let name = format!("dcc-cua{}", std::env::consts::EXE_SUFFIX);
    let executable = root.join(&name);
    let extracted = root.join("extracted");
    fs::create_dir(&extracted).unwrap();
    fs::write(&executable, b"old current").unwrap();
    fs::write(extracted.join(name), b"new current").unwrap();
    (executable, extracted)
}

#[rstest]
fn update_installs_single_entry_without_touching_historical_sibling() {
    let root = tempfile::tempdir().unwrap();
    let (executable, extracted) = update_fixture(root.path());
    let historical = root.path().join(format!(
        "dcc-cua-background{}",
        std::env::consts::EXE_SUFFIX
    ));
    fs::write(&historical, b"unowned historical bytes").unwrap();
    install_single_with(&executable, &extracted, |replacement| {
        fs::rename(replacement, &executable)
    })
    .unwrap();
    assert_eq!(fs::read(executable).unwrap(), b"new current");
    assert_eq!(fs::read(historical).unwrap(), b"unowned historical bytes");
}

#[rstest]
#[case(false)]
#[case(true)]
fn invalid_archive_entry_does_not_change_installation(#[case] empty: bool) {
    let root = tempfile::tempdir().unwrap();
    let (executable, extracted) = update_fixture(root.path());
    let replacement = extracted.join(executable.file_name().unwrap());
    if empty {
        fs::write(replacement, b"").unwrap();
    } else {
        fs::remove_file(replacement).unwrap();
    }
    assert!(
        install_single_with(&executable, &extracted, |_| panic!("must validate first")).is_err()
    );
    assert_eq!(fs::read(executable).unwrap(), b"old current");
}

#[rstest]
#[case(false)]
#[case(true)]
fn failed_self_replacement_restores_missing_current(#[case] moved: bool) {
    let root = tempfile::tempdir().unwrap();
    let (executable, extracted) = update_fixture(root.path());
    let error = install_single_with(&executable, &extracted, |_| {
        if moved {
            fs::remove_file(&executable)?;
        }
        Err(io::Error::other("injected self-replacement refusal"))
    })
    .unwrap_err();
    assert!(error.to_string().contains("injected"));
    assert_eq!(fs::read(executable).unwrap(), b"old current");
}

#[rstest]
fn renamed_entry_is_refused_instead_of_guessing_which_binary_to_replace() {
    assert!(update_entry_name(Path::new("custom-cua")).is_err());
    assert!(update_entry_name(Path::new("dcc-cua-background.exe")).is_err());
}

#[rstest]
#[case("1.0.0", "1.1.0", true)]
#[case("1.1.0", "1.1.0", true)]
#[case("1.2.0", "1.1.0", false)]
fn same_version_repairs_executable_without_downgrade(
    #[case] current: &str,
    #[case] latest: &str,
    #[case] install: bool,
) {
    assert_eq!(should_install_release(current, latest).unwrap(), install);
}

#[rstest]
fn concurrent_updates_refuse_before_self_replacement() {
    let root = tempfile::tempdir().unwrap();
    let (executable, extracted) = update_fixture(root.path());
    let first = lock_installation(root.path()).unwrap();
    assert!(install_single_with(&executable, &extracted, |_| panic!("must refuse")).is_err());
    assert_eq!(fs::read(executable).unwrap(), b"old current");
    drop(first);
    assert!(lock_installation(root.path()).is_ok());
}

#[rstest]
fn incomplete_rollback_retains_recovery_bytes() {
    let root = tempfile::tempdir().unwrap();
    let (executable, extracted) = update_fixture(root.path());
    let error = install_single_with(&executable, &extracted, |_| {
        fs::remove_file(&executable)?;
        fs::create_dir(&executable)?;
        Err(io::Error::other("injected rollback obstruction"))
    })
    .unwrap_err();
    assert!(error.to_string().contains("rollback was incomplete"));
    assert!(fs::read_dir(root.path()).unwrap().any(|entry| {
        fs::read(entry.unwrap().path().join("current"))
            .ok()
            .as_deref()
            == Some(b"old current")
    }));
}

#[cfg(unix)]
#[rstest]
fn symlinked_replacement_is_refused_without_touching_its_target() {
    let root = tempfile::tempdir().unwrap();
    let (executable, extracted) = update_fixture(root.path());
    let replacement = extracted.join(executable.file_name().unwrap());
    fs::remove_file(&replacement).unwrap();
    let unrelated = root.path().join("unrelated");
    fs::write(&unrelated, b"unrelated bytes").unwrap();
    std::os::unix::fs::symlink(&unrelated, replacement).unwrap();
    assert!(install_single_with(&executable, &extracted, |_| panic!("must refuse")).is_err());
    assert_eq!(fs::read(executable).unwrap(), b"old current");
    assert_eq!(fs::read(unrelated).unwrap(), b"unrelated bytes");
}

#[rstest]
fn github_api_asset_urls_are_normalized_to_official_downloads() {
    let target = "x86_64-pc-windows-msvc";
    let archive = release_archive_name("1.3.2", target);
    let releases = [Release {
        version: "1.3.2".into(),
        assets: vec![
            ReleaseAsset {
                name: archive.clone(),
                download_url:
                    "https://api.github.com/repos/dcc-mcp/dcc-cua/releases/assets/522082632".into(),
            },
            ReleaseAsset {
                name: format!("{archive}.sha256"),
                download_url:
                    "https://api.github.com/repos/dcc-mcp/dcc-cua/releases/assets/522082629".into(),
            },
        ],
        ..Default::default()
    }];

    let (_, selected, checksum) = latest_release_assets(&releases, target).unwrap();
    assert_eq!(
        selected.download_url,
        format!("https://github.com/dcc-mcp/dcc-cua/releases/download/v1.3.2/{archive}")
    );
    assert_eq!(
        checksum.download_url,
        format!("https://github.com/dcc-mcp/dcc-cua/releases/download/v1.3.2/{archive}.sha256")
    );
}

#[rstest]
fn update_installs_platform_companion_artifacts_alongside_cli() {
    let root = tempfile::tempdir().unwrap();
    let (executable, extracted) = update_fixture(root.path());
    for companion in companion_binary_names() {
        fs::write(root.path().join(companion), format!("old {companion}")).unwrap();
        fs::write(extracted.join(companion), format!("new {companion}")).unwrap();
    }

    install_single_with(&executable, &extracted, |replacement| {
        fs::rename(replacement, &executable)
    })
    .unwrap();

    assert_eq!(fs::read(&executable).unwrap(), b"new current");
    for companion in companion_binary_names() {
        assert_eq!(
            fs::read(root.path().join(companion)).unwrap(),
            format!("new {companion}").into_bytes()
        );
    }
}

#[rstest]
fn invalid_platform_companion_refuses_before_replacing_cli() {
    let root = tempfile::tempdir().unwrap();
    let (executable, extracted) = update_fixture(root.path());
    let first_companion = companion_binary_names()
        .first()
        .expect("every platform has at least one companion artifact");
    fs::write(extracted.join(first_companion), b"").unwrap();

    assert!(
        install_single_with(&executable, &extracted, |_| panic!("must validate first")).is_err()
    );
    assert_eq!(fs::read(&executable).unwrap(), b"old current");
}

#[rstest]
fn later_companion_failure_rolls_back_cli_and_earlier_companions() {
    let root = tempfile::tempdir().unwrap();
    let (executable, extracted) = update_fixture(root.path());
    let companions = companion_binary_names();
    assert!(
        companions.len() >= 2,
        "every platform ships at least two companion artifacts"
    );

    // First companion pre-existed; second companion is newly added and will fail.
    let first_name = companions[0];
    let second_name = companions[1];
    fs::write(root.path().join(first_name), b"old first").unwrap();
    fs::write(extracted.join(first_name), b"new first").unwrap();
    fs::write(extracted.join(second_name), b"new second").unwrap();

    let mut calls = 0usize;
    let error = install_single_with_replacer(
        &executable,
        &extracted,
        |replacement| {
            fs::copy(replacement, &executable)?;
            Ok(())
        },
        |source, destination| {
            calls += 1;
            if calls == 1 {
                fs::copy(source, destination)?;
                Ok(())
            } else {
                Err(io::Error::other("injected companion staging failure"))
            }
        },
    )
    .expect_err("second companion failure must fail the update");

    assert!(error.to_string().contains("rolled back update"));
    assert_eq!(fs::read(&executable).unwrap(), b"old current");
    assert_eq!(
        fs::read(root.path().join(first_name)).unwrap(),
        b"old first"
    );
    assert!(!root.path().join(second_name).exists());
}

#[rstest]
fn check_output_json_preserves_legacy_fields_and_adds_policy_metadata() {
    let same_major = super::check_output_json(
        "1.28.0",
        "1.29.0",
        "dcc-cua-1.29.0-x86_64-pc-windows-msvc.zip",
        super::policy::UpdatePolicy::Auto,
    );
    assert_eq!(same_major["current"], "1.28.0");
    assert_eq!(same_major["latest"], "1.29.0");
    assert_eq!(
        same_major["asset"],
        "dcc-cua-1.29.0-x86_64-pc-windows-msvc.zip"
    );
    assert_eq!(same_major["current_version"], "1.28.0");
    assert_eq!(same_major["latest_version"], "1.29.0");
    assert_eq!(same_major["update_available"], true);
    assert_eq!(same_major["policy"], "auto");
    assert_eq!(same_major["same_major"], true);
    assert_eq!(same_major["auto_eligible"], true);
    assert_eq!(same_major["update_command"], "dcc-cua update apply");
    assert_eq!(
        same_major["policy_command"],
        "dcc-cua update policy set auto --yes"
    );
    assert_eq!(same_major["refreshes_skills"], true);

    let major_bump = super::check_output_json(
        "1.28.0",
        "2.0.0",
        "dcc-cua-2.0.0-x86_64-pc-windows-msvc.zip",
        super::policy::UpdatePolicy::Auto,
    );
    assert_eq!(major_bump["update_available"], true);
    assert_eq!(major_bump["same_major"], false);
    assert_eq!(major_bump["auto_eligible"], false);

    let ask_policy = super::check_output_json(
        "1.28.0",
        "1.29.0",
        "dcc-cua-1.29.0-x86_64-pc-windows-msvc.zip",
        super::policy::UpdatePolicy::Ask,
    );
    assert_eq!(ask_policy["update_available"], true);
    assert_eq!(ask_policy["same_major"], true);
    assert_eq!(ask_policy["auto_eligible"], false);

    let off_policy = super::check_output_json(
        "1.28.0",
        "1.29.0",
        "dcc-cua-1.29.0-x86_64-pc-windows-msvc.zip",
        super::policy::UpdatePolicy::Off,
    );
    assert_eq!(off_policy["auto_eligible"], false);
}

#[rstest]
fn apply_report_json_carries_skills_refreshed_and_reload_required() {
    let refreshed = super::apply_report_json(
        true,
        "1.28.0",
        "1.29.0",
        2,
        1,
        Some("0.19.146"),
        &["synced chrome extension".to_owned()],
    );
    assert_eq!(refreshed["ok"], true);
    assert_eq!(refreshed["updated"], true);
    assert_eq!(refreshed["previous_version"], "1.28.0");
    assert_eq!(refreshed["installed_version"], "1.29.0");
    assert_eq!(refreshed["skills_refreshed"], 2);
    assert_eq!(refreshed["skills_unchanged"], 1);
    assert_eq!(refreshed["skill_version"], "0.19.146");
    assert_eq!(refreshed["reload_required"], true);

    let unchanged_skills =
        super::apply_report_json(true, "1.28.0", "1.29.0", 0, 1, Some("0.19.146"), &[]);
    assert_eq!(unchanged_skills["updated"], true);
    assert_eq!(unchanged_skills["skills_refreshed"], 0);
    assert_eq!(unchanged_skills["reload_required"], false);
    assert_eq!(unchanged_skills["reconnect_required"], true);

    let up_to_date = super::apply_report_json(false, "1.28.0", "1.28.0", 0, 0, None, &[]);
    assert_eq!(up_to_date["ok"], true);
    assert_eq!(up_to_date["updated"], false);
    assert_eq!(up_to_date["skills_refreshed"], 0);
    assert_eq!(up_to_date["reload_required"], false);
    assert_eq!(up_to_date["reconnect_required"], false);
}

#[rstest]
fn latest_release_assets_skips_prerelease_versions() {
    let target = "x86_64-pc-windows-msvc";
    let pre_archive = release_archive_name("1.4.0-rc.1", target);
    let stable_archive = release_archive_name("1.3.0", target);
    let releases = [
        Release {
            version: "1.4.0-rc.1".into(),
            assets: vec![
                ReleaseAsset {
                    name: pre_archive.clone(),
                    download_url: super::official_asset_url("1.4.0-rc.1", &pre_archive),
                },
                ReleaseAsset {
                    name: format!("{pre_archive}.sha256"),
                    download_url: super::official_asset_url(
                        "1.4.0-rc.1",
                        &format!("{pre_archive}.sha256"),
                    ),
                },
            ],
            ..Default::default()
        },
        Release {
            version: "1.3.0".into(),
            assets: vec![
                ReleaseAsset {
                    name: stable_archive.clone(),
                    download_url: super::official_asset_url("1.3.0", &stable_archive),
                },
                ReleaseAsset {
                    name: format!("{stable_archive}.sha256"),
                    download_url: super::official_asset_url(
                        "1.3.0",
                        &format!("{stable_archive}.sha256"),
                    ),
                },
            ],
            ..Default::default()
        },
    ];

    let (selected_release, _, _) = latest_release_assets(&releases, target).unwrap();
    assert_eq!(selected_release.version, "1.3.0");
}

#[rstest]
fn update_mode_routes_canonical_subcommands_aliases_and_rejects_invalid_combinations() {
    assert_eq!(
        super::update_mode(&["check".into()]).unwrap(),
        super::UpdateMode::Check
    );
    assert_eq!(
        super::update_mode(&["apply".into()]).unwrap(),
        super::UpdateMode::Apply
    );
    assert_eq!(
        super::update_mode(&["--check".into()]).unwrap(),
        super::UpdateMode::Check
    );
    assert_eq!(
        super::update_mode(&["--apply".into()]).unwrap(),
        super::UpdateMode::Apply
    );
    assert_eq!(
        super::update_mode(&["policy".into()]).unwrap(),
        super::UpdateMode::Policy
    );
    assert_eq!(
        super::update_mode(&["policy".into(), "set".into(), "auto".into(), "--yes".into()])
            .unwrap(),
        super::UpdateMode::Policy
    );
    assert!(super::update_mode(&["--check".into(), "--apply".into()]).is_err());
    assert!(super::update_mode(&["check".into(), "--check".into()]).is_err());
    assert!(super::update_mode(&["check".into(), "--apply".into()]).is_err());
    assert!(super::update_mode(&["apply".into(), "--check".into()]).is_err());
    assert!(super::update_mode(&["apply".into(), "--apply".into()]).is_err());
    assert!(super::update_mode(&["policy".into(), "--check".into()]).is_err());
    assert!(super::update_mode(&["policy".into(), "--apply".into()]).is_err());
    assert!(super::update_mode(&["--check".into(), "check".into()]).is_err());
    assert!(super::update_mode(&["--apply".into(), "apply".into()]).is_err());
    assert!(super::update_mode(&["--check".into(), "policy".into()]).is_err());
    assert!(super::update_mode(&["check".into(), "extra".into()]).is_err());
    assert!(super::update_mode(&["apply".into(), "--yes".into()]).is_err());
    assert!(super::update_mode(&["--yes".into()]).is_err());
}

/// Replace the canonical executable and any extracted platform companion
/// binaries (such as `dcc-cua-uia.exe` on Windows), preserving the
/// installation lock and recovery bytes. Historical unowned sibling binaries
/// are never adopted or deleted.
pub(super) fn install_single_with(
    executable: &Path,
    extracted: &Path,
    replace_current: impl Fn(&Path) -> io::Result<()>,
) -> io::Result<()> {
    install_single_with_replacer(
        executable,
        extracted,
        replace_current,
        replace_companion_binary,
    )
}

fn install_single_with_replacer(
    executable: &Path,
    extracted: &Path,
    replace_current: impl Fn(&Path) -> io::Result<()>,
    replace_companion: impl FnMut(&Path, &Path) -> io::Result<()>,
) -> io::Result<()> {
    install_runtime(
        executable,
        extracted,
        replace_current,
        replace_companion,
        None,
        None,
    )
}

#[cfg(windows)]
pub(super) fn write_archive(archive: &Path, files: &[(&str, &[u8])]) {
    use std::io::Write;

    let mut zip = zip::ZipWriter::new(fs::File::create(archive).unwrap());
    for &(name, data) in files {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(data).unwrap();
    }
    zip.finish().unwrap();
}

#[cfg(not(windows))]
pub(super) fn write_archive(archive: &Path, files: &[(&str, &[u8])]) {
    let gzip = flate2::write::GzEncoder::new(
        fs::File::create(archive).unwrap(),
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
