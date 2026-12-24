use super::*;
use rstest::rstest;
use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_dir(prefix: &str) -> std::path::PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("{prefix}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

#[rstest]
fn inspect_native_manifest_rejects_deleted_or_mismatched_executable_paths() {
    let dir = temp_dir("dcc-cua-native-host-health");
    let existing_exe = dir.join("dcc-cua-live.exe");
    let other_exe = dir.join("dcc-cua-other.exe");
    let missing_exe = dir.join("dcc-cua-deleted.exe");
    fs::write(&existing_exe, b"binary").expect("write live exe");
    fs::write(&other_exe, b"binary").expect("write other exe");

    let ext_id = "hmeciioibcmnheigjeeiojjgodaccnlm";
    let healthy = json!({
        "name": NATIVE_HOST_NAME,
        "path": existing_exe,
        "type": "stdio",
        "allowed_origins": [format!("chrome-extension://{ext_id}/")],
    });
    let status = inspect_native_manifest(
        BrowserFamily::Chrome,
        ext_id,
        Some(&healthy),
        Some(&existing_exe),
    );
    assert!(status.exact_identity);
    assert!(status.executable_exists);
    assert!(status.executable_matches_current);

    let different_live = inspect_native_manifest(
        BrowserFamily::Chrome,
        ext_id,
        Some(&healthy),
        Some(&other_exe),
    );
    assert!(different_live.exact_identity);
    assert!(different_live.executable_exists);
    assert!(!different_live.executable_matches_current);

    let stale = json!({
        "name": NATIVE_HOST_NAME,
        "path": missing_exe,
        "type": "stdio",
        "allowed_origins": [format!("chrome-extension://{ext_id}/")],
    });
    let stale_status = inspect_native_manifest(
        BrowserFamily::Chrome,
        ext_id,
        Some(&stale),
        Some(&existing_exe),
    );
    assert!(stale_status.exact_identity);
    assert!(!stale_status.executable_exists);
    assert!(!stale_status.executable_matches_current);

    let wrong_origin = json!({
        "name": NATIVE_HOST_NAME,
        "path": existing_exe,
        "type": "stdio",
        "allowed_origins": ["chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/"],
    });
    let wrong = inspect_native_manifest(
        BrowserFamily::Chrome,
        ext_id,
        Some(&wrong_origin),
        Some(&existing_exe),
    );
    assert!(!wrong.exact_identity);

    let _ = fs::remove_dir_all(&dir);
}

#[rstest]
fn refresh_stale_manifest_repairs_dead_path_without_altering_origins() {
    let dir = temp_dir("dcc-cua-native-host-refresh");
    let live_exe = dir.join("dcc-cua-live.exe");
    let missing_exe = dir.join("stale-target.exe");
    let manifest_path = dir.join("chrome.json");
    fs::write(&live_exe, b"binary").expect("write live exe");

    let origin = "chrome-extension://hmeciioibcmnheigjeeiojjgodaccnlm/";
    let initial = json!({
        "name": NATIVE_HOST_NAME,
        "description": "DCC-CUA browser extension native messaging bridge",
        "path": missing_exe,
        "type": "stdio",
        "allowed_origins": [origin],
    });
    fs::write(&manifest_path, serde_json::to_vec_pretty(&initial).unwrap())
        .expect("write stale manifest");

    assert!(refresh_stale_manifest_file(&manifest_path, &live_exe).unwrap());
    let updated: Value =
        serde_json::from_slice(&fs::read(&manifest_path).unwrap()).expect("read manifest");
    assert_eq!(updated["allowed_origins"], json!([origin]));
    assert!(Path::new(updated["path"].as_str().unwrap()).is_file());

    // Second pass is a no-op because the manifest now points to a live file.
    assert!(!refresh_stale_manifest_file(&manifest_path, &live_exe).unwrap());

    // Unrelated host names are never touched.
    let foreign_path = dir.join("foreign.json");
    let foreign = json!({
        "name": "com.example.other",
        "path": missing_exe,
        "type": "stdio",
    });
    fs::write(&foreign_path, serde_json::to_vec_pretty(&foreign).unwrap())
        .expect("write foreign manifest");
    assert!(!refresh_stale_manifest_file(&foreign_path, &live_exe).unwrap());

    // Missing replacement executable fails closed and preserves original manifest.
    let broken_path = dir.join("broken.json");
    let broken_initial = json!({
        "name": NATIVE_HOST_NAME,
        "path": "   ",
        "type": "stdio",
        "allowed_origins": [origin],
    });
    fs::write(
        &broken_path,
        serde_json::to_vec_pretty(&broken_initial).unwrap(),
    )
    .expect("write blank-path manifest");
    assert!(refresh_stale_manifest_file(&broken_path, &missing_exe).is_err());
    let preserved: Value =
        serde_json::from_slice(&fs::read(&broken_path).unwrap()).expect("read preserved manifest");
    assert_eq!(preserved, broken_initial);

    // Blank path IS repaired when given a real executable, preserving origins.
    assert!(refresh_stale_manifest_file(&broken_path, &live_exe).unwrap());
    let repaired: Value =
        serde_json::from_slice(&fs::read(&broken_path).unwrap()).expect("read repaired manifest");
    assert_eq!(repaired["allowed_origins"], json!([origin]));
    assert!(Path::new(repaired["path"].as_str().unwrap()).is_file());

    // Exact nonblank path string is preserved without stripping whitespace.
    let spaced_manifest = json!({
        "name": NATIVE_HOST_NAME,
        "path": "  /nonexistent/dcc-cua  ",
        "type": "stdio",
        "allowed_origins": [origin],
    });
    let spaced = inspect_native_manifest(
        BrowserFamily::Chrome,
        "hmeciioibcmnheigjeeiojjgodaccnlm",
        Some(&spaced_manifest),
        Some(&live_exe),
    );
    assert_eq!(
        spaced.executable_path.as_deref(),
        Some("  /nonexistent/dcc-cua  ")
    );
    assert!(!spaced.executable_exists);

    let _ = fs::remove_dir_all(&dir);
}
