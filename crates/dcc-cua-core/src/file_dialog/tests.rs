use rstest::rstest;
use serde_json::{Value, json};

use super::*;

fn dialog(class: &str) -> Value {
    json!({
        "class_name": class,
        "window_id": 9000,
        "pid": 4242,
        "title": "Open",
    })
}

fn confirmation_snapshot(path: &str, filter_label: &str, token: &str) -> Value {
    json!({
        "elements": [
            {"automation_id": "1136", "class_name": "ComboBox", "name": "File name:", "depth": 2},
            {"class_name": "Edit", "value": filter_label, "depth": 3},
            {"automation_id": "1148", "class_name": "Edit", "value": path, "element_token": "edit-token", "depth": 2},
            {"automation_id": "1", "class_name": "Button", "name": "Open", "element_token": token, "depth": 2},
        ]
    })
}

#[rstest]
fn discovers_32770_owned_by_bound_window_under_different_pid() {
    let candidate = dialog(FILE_DIALOG_CLASS);
    assert!(dialog_belongs_to_owner(&candidate, 100, &[9001, 100, 1]));
}

#[rstest]
fn rejects_other_classes_and_unrelated_owners() {
    let candidate = dialog("Chrome_WidgetWin_1");
    assert!(!dialog_belongs_to_owner(&candidate, 100, &[100]));
    let candidate = dialog(FILE_DIALOG_CLASS);
    assert!(!dialog_belongs_to_owner(&candidate, 100, &[200]));
    assert!(!dialog_belongs_to_owner(&candidate, 0, &[100]));
}

#[rstest]
fn bounds_owner_walk() {
    let candidate = dialog(FILE_DIALOG_CLASS);
    let mut chain = vec![7_u64; MAX_DIALOG_OWNER_DEPTH + 4];
    chain.push(100);
    assert!(!dialog_belongs_to_owner(&candidate, 100, &chain));
}

#[rstest]
fn filter_label_reads_name_label_or_value() {
    assert_eq!(
        dialog_filter_label(Some(&json!({"name": "Image Files (*.png)"}))).as_deref(),
        Some("Image Files (*.png)")
    );
    assert_eq!(
        dialog_filter_label(Some(&json!({"value": "*.zip"}))).as_deref(),
        Some("*.zip")
    );
    assert_eq!(
        dialog_filter_label(Some(&json!({
            "name": "Text (*.txt)",
            "value": "Images (*.png)"
        })))
        .as_deref(),
        Some("Images (*.png)")
    );
    assert_eq!(dialog_filter_label(Some(&json!({"name": "  "}))), None);
    assert_eq!(dialog_filter_label(None), None);
}

#[rstest]
fn snapshot_filter_label_reads_descendant_value() {
    let snapshot = json!({"elements": [
        {"automation_id": "1136", "class_name": "ComboBox", "name": "File name:", "depth": 2},
        {"class_name": "Edit", "value": "Image Files (*.png;*.jpg)", "depth": 3},
        {"class_name": "Button", "name": "Open", "depth": 2},
    ]});
    assert_eq!(
        snapshot_filter_label(&snapshot).as_deref(),
        Some("Image Files (*.png;*.jpg)")
    );
}

#[rstest]
fn filter_verification_accepts_exact_extension_tokens() {
    assert_eq!(
        filter_admits_path(Some("Image Files (*.png;*.jpg)"), "C:/pic.PNG").unwrap(),
        "png"
    );
    assert_eq!(
        filter_admits_path(Some("压缩文件 (*.zip)"), "C:/bundle.zip").unwrap(),
        "zip"
    );
}

#[rstest]
fn filter_verification_rejects_longer_extension_prefix_match() {
    // `*.jpeg2000` must not be treated as accepting `.jpeg`.
    assert!(filter_admits_path(Some("Images (*.jpeg2000)"), "C:/pic.jpeg").is_err());
    assert_eq!(
        filter_admits_path(Some("Images (*.jpeg2000)"), "C:/pic.jpeg2000").unwrap(),
        "jpeg2000"
    );
}

#[rstest]
fn filter_verification_accepts_all_files_filters() {
    assert_eq!(
        filter_admits_path(Some("All files (*.*)"), "C:/doc.pdf").unwrap(),
        "pdf"
    );
    assert_eq!(
        filter_admits_path(Some("所有文件 (*.*)"), "C:/doc.pdf").unwrap(),
        "pdf"
    );
    // An all-files filter must accept an extensionless file as well.
    assert_eq!(
        filter_admits_path(Some("All files (*.*)"), "C:/README").unwrap(),
        ""
    );
}

#[rstest]
fn filter_verification_matches_compound_extensions_in_full() {
    assert_eq!(
        filter_admits_path(Some("Archives (*.tar.gz)"), "C:/archive.tar.gz").unwrap(),
        "gz"
    );
    // A bare .tar file must not be accepted by an explicit *.tar.gz filter.
    assert!(filter_admits_path(Some("Archives (*.tar.gz)"), "C:/archive.tar").is_err());
    assert_eq!(
        filter_admits_path(Some("Archives (*.tar.gz;*.zip)"), "C:/bundle.zip").unwrap(),
        "zip"
    );
}

#[rstest]
fn filter_verification_rejects_mismatch_and_missing_extension() {
    assert!(filter_admits_path(Some("Images (*.png)"), "C:/doc.pdf").is_err());
    assert!(filter_admits_path(None, "C:/noextension").is_err());
}

#[rstest]
fn filter_verification_fails_closed_on_unreadable_filter() {
    assert!(filter_admits_path(None, "C:/doc.pdf").is_err());
    assert!(filter_admits_path(Some("  "), "C:/doc.pdf").is_err());
    assert!(filter_admits_path(Some("File name:"), "C:/doc.pdf").is_err());
}

#[rstest]
fn finds_control_by_automation_id_and_class() {
    let snapshot = json!({"elements": [
        {"automation_id": "1148", "class_name": "Edit", "element_token": "t1"},
        {"automation_id": "1", "class_name": "Button", "element_token": "t2"},
        {"automation_id": "1136", "class_name": "ComboBox", "element_token": "t3"},
    ]});
    assert_eq!(
        dialog_control(&snapshot, "1148", Some("edit")).and_then(|e| e["element_token"].as_str()),
        Some("t1")
    );
    assert_eq!(
        dialog_control(&snapshot, "1", Some("Button")).and_then(|e| e["element_token"].as_str()),
        Some("t2")
    );
    assert!(dialog_control(&snapshot, "1148", Some("Button")).is_none());
}

#[rstest]
fn verifies_path_readback_with_optional_newline() {
    let path = "C:/pictures/photo.png";
    assert!(path_readback_matches(
        Some(&json!({"value": path, "name": "File name:"})),
        path
    ));
    assert!(path_readback_matches(
        Some(&json!({"value": "photo.png\r\n"})),
        "photo.png"
    ));
    assert!(!path_readback_matches(
        Some(&json!({"value": "other.png"})),
        path
    ));
    assert!(!path_readback_matches(None, path));
}

#[rstest]
fn verified_confirmation_uses_single_snapshot_token() {
    let path = "C:/pictures/photo.png";
    let snapshot = confirmation_snapshot(path, "Images (*.png)", "fresh-token");
    assert_eq!(
        verified_confirmation_token(&snapshot, path, None).unwrap(),
        "fresh-token"
    );
}

#[rstest]
fn verified_confirmation_rejects_changed_filename_in_same_snapshot() {
    let snapshot = confirmation_snapshot("C:/pictures/other.png", "Images (*.png)", "fresh-token");
    let error = verified_confirmation_token(&snapshot, "C:/pictures/photo.png", None).unwrap_err();
    assert!(error.contains("readback did not match"));
}

#[rstest]
fn verified_confirmation_rejects_changed_filter_in_same_snapshot() {
    let path = "C:/pictures/photo.jpg";
    let snapshot = confirmation_snapshot(path, "Images (*.png)", "fresh-token");
    let error = verified_confirmation_token(&snapshot, path, None).unwrap_err();
    assert!(error.contains("does not accept"));
}

#[rstest]
fn verified_confirmation_rechecks_expected_filter_at_confirmation() {
    let path = "C:/pictures/photo.png";
    let snapshot = confirmation_snapshot(path, "Images (*.png)", "fresh-token");
    assert_eq!(
        verified_confirmation_token(&snapshot, path, Some("PNG")).unwrap(),
        "fresh-token"
    );
    let error = verified_confirmation_token(&snapshot, path, Some("JPEG")).unwrap_err();
    assert!(error.contains("does not contain expected"));
}

#[rstest]
fn check_expected_filter_rejects_missing_or_empty_expectation() {
    assert!(check_expected_filter(Some("Images (*.png)"), None).is_ok());
    assert!(check_expected_filter(Some("Images (*.png)"), Some("png")).is_ok());
    assert!(check_expected_filter(None, Some("png")).is_err());
    assert!(check_expected_filter(Some("Images (*.png)"), Some("jpeg")).is_err());
}

#[rstest]
fn metadata_exposes_filter_and_identity() {
    let candidate = dialog(FILE_DIALOG_CLASS);
    let meta = dialog_metadata(&candidate, Some("Images (*.png)"));
    assert_eq!(meta["class_name"], FILE_DIALOG_CLASS);
    assert_eq!(meta["window_id"], 9000);
    assert_eq!(meta["filter_automation_id"], FILE_FILTER_AUTOMATION_ID);
    assert_eq!(meta["filter_label"], "Images (*.png)");
}
