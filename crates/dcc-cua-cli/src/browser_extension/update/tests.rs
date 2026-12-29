use std::fs;
use std::path::Path;

use rstest::rstest;
use serde_json::{Value, json};
use tempfile::TempDir;

use super::{
    apply_staged_extension_dir, compute_unpacked_extension_id, read_installed_version,
    stage_from_source_dir, validate_staged_extension_dir,
};

fn write_valid_mv3_bundle(dir: &Path, version: &str) {
    fs::create_dir_all(dir.join("icons")).unwrap();
    fs::write(
        dir.join("manifest.json"),
        serde_json::to_vec_pretty(&json!({
            "manifest_version": 3,
            "name": "DCC-CUA Browser Provider",
            "version": version,
            "permissions": ["activeTab", "nativeMessaging", "scripting", "storage"],
            "icons": { "16": "icons/icon-16.png" },
            "background": { "service_worker": "background.js" }
        }))
        .unwrap(),
    )
    .unwrap();
    fs::write(dir.join("background.js"), b"console.log('ok');").unwrap();
    fs::write(dir.join("icons/icon-16.png"), b"\x89PNG\r\n\x1a\n").unwrap();
}

#[rstest]
fn staged_validation_accepts_minimal_mv3_and_rejects_blanket_hosts() {
    let tmp = TempDir::new().unwrap();
    let valid = tmp.path().join("valid");
    write_valid_mv3_bundle(&valid, "0.4.2");
    let info = validate_staged_extension_dir(&valid).unwrap();
    assert_eq!(info.version, "0.4.2");
    assert_eq!(info.file_count, 3);

    let bad_hosts = tmp.path().join("bad-hosts");
    write_valid_mv3_bundle(&bad_hosts, "0.4.2");
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(bad_hosts.join("manifest.json")).unwrap()).unwrap();
    manifest["host_permissions"] = json!(["<all_urls>"]);
    fs::write(
        bad_hosts.join("manifest.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    assert!(validate_staged_extension_dir(&bad_hosts).is_err());

    let bad_perms = tmp.path().join("bad-perms");
    write_valid_mv3_bundle(&bad_perms, "0.4.2");
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(bad_perms.join("manifest.json")).unwrap()).unwrap();
    manifest["permissions"] = json!([
        "activeTab",
        "nativeMessaging",
        "scripting",
        "storage",
        "cookies"
    ]);
    fs::write(
        bad_perms.join("manifest.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    assert!(validate_staged_extension_dir(&bad_perms).is_err());
}

#[rstest]
fn atomic_swap_updates_target_dir_preserving_deterministic_extension_id() {
    let tmp = TempDir::new().unwrap();
    let src_v1 = tmp.path().join("src-v1");
    let src_v2 = tmp.path().join("src-v2");
    let target = tmp.path().join("managed").join("chrome");
    write_valid_mv3_bundle(&src_v1, "0.4.1");
    write_valid_mv3_bundle(&src_v2, "0.4.2");
    fs::write(src_v2.join("tab-bridge.js"), b"// new bridge").unwrap();

    let (_tx1, staged1, _) = stage_from_source_dir(&src_v1, tmp.path()).unwrap();
    apply_staged_extension_dir(&staged1, &target).unwrap();
    let id_v1 = compute_unpacked_extension_id(&target);
    assert_eq!(read_installed_version(&target).as_deref(), Some("0.4.1"));

    let (_tx2, staged2, _) = stage_from_source_dir(&src_v2, tmp.path()).unwrap();
    apply_staged_extension_dir(&staged2, &target).unwrap();
    let id_v2 = compute_unpacked_extension_id(&target);
    assert_eq!(id_v1, id_v2);
    assert_eq!(read_installed_version(&target).as_deref(), Some("0.4.2"));
    assert!(target.join("tab-bridge.js").is_file());
}

#[rstest]
fn cli_flag_allowlist_accepts_browser_extension_update_flags() {
    let flags: Vec<String> = [
        "update",
        "--browser",
        "chrome",
        "--apply",
        "--source-dir",
        "C:\\ext",
        "--target-dir",
        "C:\\managed",
        "--register-native-host",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    crate::cli_args::reject_unknown_flags("browser-extension", &flags).unwrap();
}

#[rstest]
fn extension_discovery_requires_matching_tag_archive_and_official_checksum() {
    use super::{
        BrowserFamily, EXTENSION_TAG_PREFIX, Release, ReleaseAsset, find_latest_extension_release,
        official_extension_asset_url,
    };
    let version = "0.10.1";
    let tag = format!("{EXTENSION_TAG_PREFIX}{version}");
    let archive = format!("dcc-cua-browser-extension-{version}-chrome.zip");
    let asset = |name: &str| ReleaseAsset {
        name: name.into(),
        download_url: official_extension_asset_url(&tag, name),
    };
    let mut release = Release {
        name: tag.clone(),
        version: version.to_owned(),
        assets: vec![asset(&archive)],
    };
    let check = |item: &Release| {
        find_latest_extension_release(std::slice::from_ref(item), BrowserFamily::Chrome)
    };
    assert!(check(&release).is_none());
    release.assets.push(asset(&format!("{archive}.sha256")));
    assert_eq!(check(&release).unwrap().0, version);
    release.version = "0.10.2".to_owned();
    assert!(check(&release).is_none());
    release.version = version.to_owned();
    release.assets[1].download_url = "https://example.invalid/checksum".into();
    assert!(check(&release).is_none());
}

#[rstest]
fn detached_extension_discovery_owns_a_temporary_runtime() {
    let version = std::thread::spawn(|| {
        assert!(tokio::runtime::Handle::try_current().is_err());
        let result = super::run_discovery(async {
            tokio::time::sleep(std::time::Duration::from_millis(1)).await;
            Ok("0.10.1")
        })
        .unwrap();
        assert!(tokio::runtime::Handle::try_current().is_err());
        result
    })
    .join()
    .unwrap();
    assert_eq!(version, "0.10.1");
}

#[rstest]
#[tokio::test]
async fn management_discovery_reuses_the_existing_runtime_on_a_blocking_worker() {
    let current = tokio::runtime::Handle::current().id();
    crate::update::run_worker(move || {
        let actual = super::run_discovery(async { Ok(tokio::runtime::Handle::current().id()) })?;
        assert_eq!(current, actual);
        Ok(())
    })
    .await
    .unwrap();
}
