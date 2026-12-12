use rstest::rstest;
use serde_json::json;

use crate::windows::UiaWorker;

use super::{evaluate_policy_fixture, policy_fixture_test_guard};

#[rstest]
fn embedded_webview_child_proof_is_narrow_and_fails_closed() {
    let _guard = policy_fixture_test_guard();
    let mut worker = UiaWorker::start().expect("start webview ownership fixture worker");
    let baseline = json!({
        "root_process_id": 42,
        "ancestor_process_id": 900,
        "target_process_id": 900,
        "process_name": "msedgewebview2",
        "native_child_verified": true,
        "offscreen": false,
        "bounds": {"x": 10, "y": 20, "width": 120, "height": 40},
    });
    let mut evaluate = |facts: serde_json::Value| {
        evaluate_policy_fixture(
            &mut worker,
            json!({"operation":"verify_embedded_webview_child","facts":facts}),
        )
        .expect("webview ownership fixture response")["result"]
            .as_bool()
            .expect("boolean ownership result")
    };

    assert!(
        evaluate(baseline.clone()),
        "verified WebView2 child must be allowed"
    );

    let mut foreign_process = baseline.clone();
    foreign_process["process_name"] = json!("unknown_embedded_process");
    assert!(
        !evaluate(foreign_process),
        "unrelated renderer process must be rejected"
    );

    let mut detached = baseline.clone();
    detached["native_child_verified"] = json!(false);
    assert!(
        !evaluate(detached),
        "detached or reparented HWND must be rejected"
    );

    let mut changed_process = baseline.clone();
    changed_process["target_process_id"] = json!(901);
    assert!(!evaluate(changed_process), "ancestor and target must agree");

    let mut offscreen = baseline.clone();
    offscreen["offscreen"] = json!(true);
    assert!(!evaluate(offscreen), "offscreen ancestor must be rejected");

    let mut invalid_bounds = baseline.clone();
    invalid_bounds["bounds"]["width"] = json!(0);
    assert!(
        !evaluate(invalid_bounds),
        "unverifiable bounds must be rejected"
    );
}

#[rstest]
fn action_ancestry_requires_scope_ownership_and_target_geometry() {
    let _guard = policy_fixture_test_guard();
    let mut worker = UiaWorker::start().expect("start action ancestry fixture worker");
    let visible_bounds = json!({"x": -240, "y": 32, "width": 120, "height": 40});
    for (root_reached, cross_process, webview_proven, target_offscreen, bounds, denied) in [
        (true, false, false, true, json!(null), false),
        (true, true, true, false, visible_bounds.clone(), false),
        (false, true, true, false, visible_bounds.clone(), true),
        (true, true, false, false, visible_bounds.clone(), true),
        (true, true, true, true, visible_bounds, true),
        (true, true, true, false, json!(null), true),
        (
            true,
            true,
            true,
            false,
            json!({"x": 8, "y": 8, "width": 0, "height": 40}),
            true,
        ),
    ] {
        let response = evaluate_policy_fixture(
            &mut worker,
            json!({"operation": "denied_action_ancestry_reason", "facts": {
                "root_reached": root_reached,
                "cross_process": cross_process,
                "webview_proven": webview_proven,
                "target_offscreen": target_offscreen,
                "target_bounds": bounds,
            }}),
        )
        .expect("action ancestry fixture response");
        assert_eq!(response["ok"], true);
        assert!(response.get("result").is_some());
        assert_eq!(response["result"].is_string(), denied, "{response}");
    }
}

#[rstest]
fn semantic_root_activation_backend_checks_root_identity_and_focusability() {
    let _guard = policy_fixture_test_guard();
    let mut worker = UiaWorker::start().expect("start existing policy fixture worker");
    for (field, value, expected) in [
        ("ready", json!(true), true),
        ("process_id", json!(43), false),
        ("window_handle", json!(78), false),
        ("control_type", json!("ControlType.Pane"), false),
        ("keyboard_focusable", json!(false), false),
        ("enabled", json!(false), false),
        ("visible", json!(false), false),
        ("offscreen", json!(true), false),
        ("minimized", json!(true), false),
        ("same_root", json!(false), false),
    ] {
        let mut facts = json!({
            "ready":true,"expected_process_id":42,"expected_window_handle":77,
            "process_id":42,"window_handle":77,"control_type":"ControlType.Window",
            "keyboard_focusable":true,"enabled":true,"visible":true,
            "offscreen":false,"minimized":false,"same_root":true
        });
        facts[field] = value;
        let response = evaluate_policy_fixture(
            &mut worker,
            json!({"operation":"exact_root_focus_allowed", "facts":facts}),
        )
        .expect("exact-root focus guard fixture response");
        assert_eq!(response["ok"], true);
        assert_eq!(response["result"], expected, "guard field {field}");
    }
}

#[rstest]
fn semantic_root_activation_high_bit_uia_handle_matches_only_its_native_low_bits() {
    let _guard = policy_fixture_test_guard();
    let mut worker = UiaWorker::start().expect("start existing policy fixture worker");
    let native_handle = 0x8000_0001_i64;
    let signed_uia_handle = i64::from(i32::MIN + 1);
    for (uia_handle, expected) in [(signed_uia_handle, true), (signed_uia_handle + 1, false)] {
        let facts = json!({
            "ready":true,"expected_process_id":42,"expected_window_handle":native_handle,
            "process_id":42,"window_handle":uia_handle,"control_type":"ControlType.Window",
            "keyboard_focusable":true,"enabled":true,"visible":true,
            "offscreen":false,"minimized":false,"same_root":true
        });
        let response = evaluate_policy_fixture(
            &mut worker,
            json!({"operation":"exact_root_focus_allowed", "facts":facts}),
        )
        .expect("signed UIA HWND fixture response");
        assert_eq!(response["ok"], true);
        assert_eq!(response["result"], expected, "UIA HWND {uia_handle}");
    }
}

#[rstest]
fn native_edit_set_text_policy_requires_visible_enabled_non_password_edit_handle() {
    let _guard = policy_fixture_test_guard();
    let mut worker = UiaWorker::start().expect("start native edit set_text fixture worker");
    for (field, value, expected) in [
        ("handle_nonzero", json!(true), true),
        ("handle_nonzero", json!(false), false),
        ("same_process", json!(false), false),
        ("class_name", json!("edit"), true),
        ("class_name", json!("RichEditD2DPT"), false),
        ("class_name", json!("Button"), false),
        ("visible", json!(false), false),
        ("enabled", json!(false), false),
        ("is_password", json!(true), false),
        ("is_read_only", json!(true), false),
    ] {
        let mut facts = json!({
            "handle_nonzero": true,
            "same_process": true,
            "class_name": "Edit",
            "visible": true,
            "enabled": true,
            "is_password": false,
            "is_read_only": false,
        });
        facts[field] = value;
        let response = evaluate_policy_fixture(
            &mut worker,
            json!({"operation": "native_edit_set_text_allowed", "facts": facts}),
        )
        .expect("native edit set_text fixture response");
        assert_eq!(response["ok"], true);
        assert_eq!(response["result"], expected, "guard field {field}");
    }
}

#[rstest]
fn file_dialog_live_tree_uses_the_scoped_native_edit_and_full_combo_name() {
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    // Exercise the real PS lookup, binding and readback with no desktop access.
    // Only the final Win32 call is replaced by a process/handle-checking spy.
    let script = r#"
$ErrorActionPreference = 'Stop'
class DccMcpNativeUi {
  static [string] $Text
  static [string] TryGetNativeEditText([IntPtr]$handle, [uint32]$processId) {
    if ($handle.ToInt64() -ne 71 -or $processId -ne 42) { throw 'wrong native edit' }
    return [DccMcpNativeUi]::Text
  }
}
$backend = Get-Content -Raw -LiteralPath windows_uia_backend.ps1
. ([scriptblock]::Create($backend.Substring(0, $backend.IndexOf('[Console]::Out.WriteLine'))))
$helpers = Get-Content -Raw -LiteralPath windows_uia_helpers.ps1
. ([scriptblock]::Create($helpers.Substring($helpers.IndexOf('function Try-Get-NativeEditText('))))
function Node($id, $className, $child) {
  $kids = [System.Collections.ArrayList]::new()
  if ($null -ne $child) { [void]$kids.Add($child) }
  $node = [pscustomobject]@{Kids=$kids; Current=[pscustomobject]@{
    AutomationId=$id; ClassName=$className; ProcessId=42; IsPassword=$false
    NativeWindowHandle=0; Name=''; ControlType=[System.Windows.Automation.ControlType]::Pane
  }}
  $node | Add-Member ScriptMethod FindAll { return ,$this.Kids }
  $node | Add-Member ScriptMethod GetCurrentPropertyValue { return $this.Current.AutomationId }
  $node | Add-Member ScriptMethod TryGetCurrentPattern { return $false }
  return $node
}
$edit = Node '1148' 'Edit' $null
$edit.Current.NativeWindowHandle = 71
$dialog = Node '' '#32770' (Node '1148' 'ComboBoxEx32' (Node '1148' 'ComboBox' $edit))
$combo = Node '1136' 'ComboBox' $null
[void]$dialog.Kids.Add($combo)
$label = ('A' * 212) + ' (*.txt)'
$combo.Current.Name = $label
$path = 'C:\fixture\a b.txt'
$script:payload = @{action=@{action='click'; expected_file_path=$path; expected_filter=$label}}
$edit.Current.Name = $path
[DccMcpNativeUi]::Text = $path
$button = [pscustomobject]@{calls=0}
$button | Add-Member ScriptMethod TryGetCurrentPattern {
  param($patternType, $reference)
  if ($patternType -ne [System.Windows.Automation.InvokePattern]::Pattern) { throw 'unexpected pattern' }
  $reference.Value = $this
  return $true
}
$button | Add-Member ScriptMethod Invoke { $this.calls++ }
$root = $null
function Check([bool]$allowed) {
  $before = $button.calls
  $result = Invoke-Action -element $button -scopedRoot $dialog
  if ($button.calls -ne ($before + [int]$allowed)) { throw 'unexpected button invocation' }
  if ($result.ok -ne $allowed -or (!$allowed -and $result.error -ne 'stale_observation')) {
    throw "unexpected verification at $($MyInvocation.ScriptLineNumber)"
  }
}
Check $true
[DccMcpNativeUi]::Text = 'C:\fixture\changed.txt'
Check $false
[DccMcpNativeUi]::Text = $path
$combo.Current.Name = $label + ' (*.exe)'
Check $false
$combo.Current.Name = $label
$edit.Current.IsPassword = $true
Check $false
$edit.Current.IsPassword = $false
$edit.Current.ProcessId = 43
Check $false
$edit.Current.ProcessId = 42
$edit.Current.NativeWindowHandle = 0
Check $false
$edit.Current.NativeWindowHandle = 71
Check $true
"#;
    let output = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .current_dir(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets"))
        .creation_flags(0x0800_0000)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[rstest]
fn file_dialog_dispatch_assertions_fail_closed_on_changed_path_or_filter() {
    let _guard = policy_fixture_test_guard();
    let mut worker = UiaWorker::start().expect("start file-dialog assertion fixture worker");

    fn assert_fixture(
        worker: &mut UiaWorker,
        operation: &str,
        live: serde_json::Value,
        expected: &str,
    ) -> bool {
        evaluate_policy_fixture(
            worker,
            json!({"operation":operation,"live":live,"expected":expected}),
        )
        .expect("file-dialog assertion fixture response")["result"]
            .as_bool()
            .expect("boolean assertion result")
    }

    let path = "C:/pictures/photo.png";
    for (id, role, class, accepted) in [
        ("1148", "ControlType.ComboBox", "ComboBox", false),
        ("1148", "ControlType.Edit", "Edit", true),
        ("1148", "ControlType.Pane", "ComboBoxEx32", false),
        ("1148", "ControlType.Pane", "ComboBox", false),
        ("1148", "ControlType.Pane", "Edit", true),
        ("1148", "ControlType.Edit", "ComboBox", false),
        ("1148", "ControlType.Button", "Edit", false),
        ("1148", "ControlType.Pane", "", false),
        ("1136", "ControlType.Edit", "Edit", false),
        ("1136", "ControlType.ComboBox", "ComboBox", true),
        ("1136", "ControlType.Pane", "ComboBox", true),
        ("1136", "ControlType.Pane", "DirectUIHWND", false),
        ("1", "ControlType.Button", "Button", false),
    ] {
        let actual = evaluate_policy_fixture(
            &mut worker,
            json!({
                "operation":"file_dialog_live_role", "automation_id":id, "role":role, "class_name":class
            }),
        )
        .unwrap();
        assert_eq!(actual["result"], accepted, "{id} {role} {class}");
    }
    for (value, name, combo, accepted) in [
        (json!(null), "自定义文件 (*.md;*.txt)", true, true),
        (json!(""), "Text (*.TXT)", true, true),
        (json!(null), "Text (*.txt)", false, false),
        (json!(null), "File name", true, false),
        (json!("Images (*.png)"), "Text (*.txt)", true, false),
        (json!("Text (*.txt)"), "File type", true, true),
        (json!(null), "图片 (*.png)", true, false),
    ] {
        let actual = evaluate_policy_fixture(
            &mut worker,
            json!({
                "operation":"file_dialog_live_filter", "value":value, "name":name,
                "combo":combo, "expected":"*.txt"
            }),
        )
        .unwrap();
        assert_eq!(actual["result"], accepted, "{name}");
    }
    assert!(assert_fixture(
        &mut worker,
        "file_dialog_path_matches",
        json!(path),
        path
    ));
    assert!(assert_fixture(
        &mut worker,
        "file_dialog_path_matches",
        json!(format!("{path}\r\n")),
        path
    ));
    assert!(!assert_fixture(
        &mut worker,
        "file_dialog_path_matches",
        json!("C:/pictures/other.png"),
        path
    ));
    assert!(!assert_fixture(
        &mut worker,
        "file_dialog_path_matches",
        json!(null),
        path
    ));

    assert!(assert_fixture(
        &mut worker,
        "file_dialog_filter_matches",
        json!("Images (*.png)"),
        "png"
    ));
    assert!(assert_fixture(
        &mut worker,
        "file_dialog_filter_matches",
        json!("Images (*.PNG)"),
        "Png"
    ));
    assert!(!assert_fixture(
        &mut worker,
        "file_dialog_filter_matches",
        json!("Images (*.png)"),
        "jpeg"
    ));
    assert!(!assert_fixture(
        &mut worker,
        "file_dialog_filter_matches",
        json!(null),
        "png"
    ));
}
