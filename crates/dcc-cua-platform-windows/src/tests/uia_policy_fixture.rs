use rstest::rstest;
use serde_json::json;

use crate::windows::UiaWorker;

use super::{evaluate_policy_fixture, policy_fixture_test_guard};

#[rstest]
fn action_result_preserves_maya_warning_policy_context() {
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let output = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-File"])
        .arg(root.join("src/tests/uia_action_policy_context.ps1"))
        .arg(root.join("assets/windows_uia_backend.ps1"))
        .creation_flags(0x0800_0000)
        .output()
        .expect("run inert action policy context fixture");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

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
fn native_edit_prepare_routes_only_identity_drift_to_stale() {
    let _guard = policy_fixture_test_guard();
    let mut worker = UiaWorker::start().expect("start native edit route fixture worker");
    for (name, change, expected) in [
        ("readonly", json!({"can_set": false}), "uia_act"),
        ("disabled", json!({"enabled": false}), "uia_act"),
        ("offscreen", json!({"offscreen": true}), "uia_act"),
        (
            "document",
            json!({"control_type": "ControlType.Document"}),
            "uia_act",
        ),
        (
            "value_pattern",
            json!({"value_pattern": true}),
            "value_pattern",
        ),
        ("native", json!({}), "native_edit"),
    ] {
        let mut facts = json!({
            "is_password": false, "class_name": "Edit", "process_id": 42,
            "native_window_handle": 71, "enabled": true, "offscreen": false,
            "control_type": "ControlType.Edit", "root_process_id": 42,
            "root_enabled": true, "expected_handle": 71,
            "value_pattern": false, "can_set": true
        });
        for (key, value) in change.as_object().expect("fixture change object") {
            facts[key] = value.clone();
        }
        let response = evaluate_policy_fixture(
            &mut worker,
            json!({"operation": "native_edit_prepare_route", "facts": facts}),
        )
        .expect("native edit route fixture response");
        assert_eq!(response["result"]["route"], expected, "case {name}");
    }
    let response = evaluate_policy_fixture(
        &mut worker,
        json!({"operation": "native_edit_prepare_route", "facts": {
            "is_password": false, "class_name": "Edit", "process_id": 43,
            "native_window_handle": 71, "enabled": true, "offscreen": false,
            "control_type": "ControlType.Edit", "root_process_id": 42,
            "root_enabled": true, "expected_handle": 71,
            "value_pattern": false, "can_set": true
        }}),
    )
    .expect("native edit stale route fixture response");
    assert_eq!(response["result"]["error"], "stale_observation");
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
fn file_dialog_live_filter_reads_descendant_edit_when_combo_name_is_a_label() {
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    // Core's snapshot_filter_label reads the filter from a descendant Edit
    // when the 1136 ComboBox name is only "File name:". The dispatch-time
    // read must see the same value or confirmation fails as a false positive.
    let script = r#"
$ErrorActionPreference = 'Stop'
$backend = Get-Content -Raw -LiteralPath windows_uia_backend.ps1
. ([scriptblock]::Create($backend.Substring(0, $backend.IndexOf('[Console]::Out.WriteLine'))))
function ValueNode([string]$value) {
  $node = [pscustomobject]@{Kids=[System.Collections.ArrayList]::new(); Current=[pscustomobject]@{
    AutomationId=''; ClassName='Edit'; ProcessId=42; IsPassword=$false; Name=''
    Value=$value; ControlType=[System.Windows.Automation.ControlType]::Edit
  }}
  $node | Add-Member ScriptMethod FindAll { return ,$this.Kids }
  $node | Add-Member ScriptMethod TryGetCurrentPattern {
    param($patternType, $reference)
    if ($patternType -ne [System.Windows.Automation.ValuePattern]::Pattern) { return $false }
    $reference.Value = [pscustomobject]@{Current=[pscustomobject]@{Value=$this.Current.Value}}
    return $true
  }
  return $node
}
function ComboNode($child) {
  $kids = [System.Collections.ArrayList]::new()
  if ($null -ne $child) { [void]$kids.Add($child) }
  $node = [pscustomobject]@{Kids=$kids; Current=[pscustomobject]@{
    AutomationId='1136'; ClassName='ComboBox'; ProcessId=42; IsPassword=$false
    Name='File name:'; ControlType=[System.Windows.Automation.ControlType]::ComboBox
  }}
  $node | Add-Member ScriptMethod FindAll { return ,$this.Kids }
  $node | Add-Member ScriptMethod TryGetCurrentPattern { param($a, $b) return $false }
  return $node
}
$combo = ComboNode (ValueNode 'Image Files (*.png;*.jpg)')
$dialog = [pscustomobject]@{Kids=[System.Collections.ArrayList]::new(); Current=[pscustomobject]@{ProcessId=42}}
[void]$dialog.Kids.Add($combo)
$dialog | Add-Member ScriptMethod FindAll { return ,$this.Kids }
$actual = Read-Live-FileDialog-Text -root $dialog -automationId '1136'
if ($actual -cne 'Image Files (*.png;*.jpg)') { throw "descendant filter not read: [$actual]" }
# A conflicting descendant value must win over an unrelated combo Name.
$combo.Current.Name = 'File name:'
if ((Read-Live-FileDialog-Text -root $dialog -automationId '1136') -cne 'Image Files (*.png;*.jpg)') { throw 'combo label leaked' }
# A foreign-process descendant must be ignored (fail closed).
$combo.Kids[0].Current.ProcessId = 43
if ($null -ne (Read-Live-FileDialog-Text -root $dialog -automationId '1136')) { throw 'foreign descendant accepted' }
$combo.Kids[0].Current.ProcessId = 42
# Changing the descendant value changes the readback.
$combo.Kids[0] = ValueNode 'Changed (*.exe)'
if ((Read-Live-FileDialog-Text -root $dialog -automationId '1136') -cne 'Changed (*.exe)') { throw 'changed descendant not read' }
# Pre-order DFS matches snapshot traversal: Pane(Edit('Text (*.txt)')) wins over later Edit('All files (*.*)').
$pane = [pscustomobject]@{Kids=[System.Collections.ArrayList]::new(); Current=[pscustomobject]@{
  AutomationId=''; ClassName='Pane'; ProcessId=42; IsPassword=$false; Name=''
  ControlType=[System.Windows.Automation.ControlType]::Pane
}}
$pane | Add-Member ScriptMethod FindAll { return ,$this.Kids }
$pane | Add-Member ScriptMethod TryGetCurrentPattern { param($a, $b) return $false }
[void]$pane.Kids.Add((ValueNode 'Text (*.txt)'))
$combo.Kids.Clear()
[void]$combo.Kids.Add($pane)
[void]$combo.Kids.Add((ValueNode 'All files (*.*)'))
if ((Read-Live-FileDialog-Text -root $dialog -automationId '1136') -cne 'Text (*.txt)') { throw 'descendant traversal did not match pre-order DFS' }
# Descendant Edit without ValuePattern uses Try-Get-NativeEditText when eligible.
$nativeEdit = [pscustomobject]@{Kids=[System.Collections.ArrayList]::new(); Current=[pscustomobject]@{
  AutomationId=''; ClassName='Edit'; ProcessId=42; IsPassword=$false; Name=''
  ControlType=[System.Windows.Automation.ControlType]::Edit
}}
$nativeEdit | Add-Member ScriptMethod FindAll { return ,$this.Kids }
$nativeEdit | Add-Member ScriptMethod TryGetCurrentPattern { param($a, $b) return $false }
function Try-Get-NativeEditText($element) {
  if ($element.Current.IsPassword -or $element.Current.ProcessId -ne 42) { return $null }
  return 'Native (*.csv)'
}
$combo.Kids.Clear()
[void]$combo.Kids.Add($nativeEdit)
if ((Read-Live-FileDialog-Text -root $dialog -automationId '1136') -cne 'Native (*.csv)') { throw 'descendant Edit native fallback not read' }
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

#[rstest]
fn file_dialog_filter_length_limit_counts_unicode_scalars_not_utf16_units() {
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    // Build supplementary characters in-process with ConvertFromUtf32. Passing
    // them through the JSON/stdin worker would decode them with the Windows
    // console codepage, turning one scalar into several mojibake BMP chars.
    // Call the real helper directly so the assertion is codepage-independent.
    let script = r#"
$ErrorActionPreference = 'Stop'
$backend = Get-Content -Raw -LiteralPath windows_uia_backend.ps1
. ([scriptblock]::Create($backend.Substring(0, $backend.IndexOf('[Console]::Out.WriteLine'))))
function Check([string]$text, [int]$expected) {
  $actual = Get-FilterLabelScalarCount $text
  if ($actual -ne $expected) { throw "scalar count $actual != $expected for [$text]" }
}
$emoji = [char]::ConvertFromUtf32(0x1F600)
Check 'A' 1
Check $emoji 1
Check ("A" + $emoji + "B") 3
Check ('A' * 512) 512
Check ($emoji * 512) 512
Check ('A' * 513) 513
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
#[case::owned_menu(json!({"visible": true, "minimized": false, "cloaked": false, "is_child": false, "target_hwnd": 100, "window_handle": 202, "target_pid": 4200, "resolved_pid": 4200, "owner_hwnd": 100, "class_name": "#32768", "native_menu_proven": true}), true)]
#[case::verified_qt_menu(json!({"visible": true, "target_hwnd": 100, "window_handle": 207, "target_pid": 4200, "resolved_pid": 4200, "owner_hwnd": 0, "class_name": "#32768", "native_menu_proven": true}), true)]
#[case::owned_dialog(json!({"visible": true, "minimized": false, "cloaked": false, "is_child": false, "target_hwnd": 100, "window_handle": 203, "target_pid": 4200, "resolved_pid": 4200, "owner_hwnd": 100, "class_name": "#32770", "is_popup": true, "overlaps_target": false}), true)]
#[case::overlapping_same_pid_menu(json!({"visible": true, "minimized": false, "cloaked": false, "is_child": false, "target_hwnd": 100, "window_handle": 204, "target_pid": 4200, "resolved_pid": 4200, "owner_hwnd": 0, "class_name": "#32768", "is_popup": true, "overlaps_target": true}), false)]
#[case::unowned_non_menu_popup_rejected(json!({"visible": true, "minimized": false, "cloaked": false, "is_child": false, "target_hwnd": 100, "window_handle": 209, "target_pid": 4200, "resolved_pid": 4200, "owner_hwnd": 0, "class_name": "DccCuaPixelsOnlyFixture", "is_popup": true, "overlaps_target": true}), false)]
#[case::foreign_pid_rejected(json!({"visible": true, "minimized": false, "cloaked": false, "is_child": false, "target_hwnd": 100, "window_handle": 205, "target_pid": 4200, "resolved_pid": 9999, "owner_hwnd": 100, "class_name": "#32768", "is_popup": true, "overlaps_target": true}), false)]
#[case::non_overlapping_unowned_rejected(json!({"visible": true, "minimized": false, "cloaked": false, "is_child": false, "target_hwnd": 100, "window_handle": 206, "target_pid": 4200, "resolved_pid": 4200, "owner_hwnd": 0, "class_name": "Toast", "is_popup": true, "overlaps_target": false}), false)]
#[case::child_window_rejected(json!({"visible": true, "minimized": false, "cloaked": false, "is_child": true, "target_hwnd": 100, "window_handle": 207, "target_pid": 4200, "resolved_pid": 4200, "owner_hwnd": 100, "class_name": "Button", "is_popup": true, "overlaps_target": true}), false)]
#[case::shell_tray_excluded(json!({"visible": true, "minimized": false, "cloaked": false, "is_child": false, "target_hwnd": 100, "window_handle": 208, "target_pid": 4200, "resolved_pid": 4200, "owner_hwnd": 100, "class_name": "Shell_TrayWnd", "is_popup": true, "overlaps_target": true}), false)]
fn related_popup_policy_enforces_same_process_ownership_and_excludes_shell_classes(
    #[case] facts: serde_json::Value,
    #[case] expected: bool,
) {
    let _guard = policy_fixture_test_guard();
    let mut worker = UiaWorker::start().expect("start related popup fixture worker");
    let response = evaluate_policy_fixture(
        &mut worker,
        json!({
            "operation": "related_popup_allowed",
            "facts": facts,
        }),
    )
    .expect("related popup fixture response");
    assert_eq!(response["ok"], true);
    assert_eq!(response["result"], expected);
}

#[rstest]
fn uia_pattern_timeout_returns_pending_promptly_and_disabled_control_refuses() {
    let _guard = policy_fixture_test_guard();
    let mut worker = UiaWorker::start().expect("start pattern timeout fixture worker");

    let disabled = evaluate_policy_fixture(
        &mut worker,
        json!({
            "operation": "uia_pattern_timeout_and_disabled",
            "facts": {"enabled": false, "sleep_ms": 0, "timeout_ms": 100}
        }),
    )
    .expect("disabled control response")["result"]
        .clone();
    assert_eq!(disabled["ok"], false);
    assert_eq!(disabled["error"], "control_disabled");
    assert_eq!(disabled["no_raw_fallback"], true);

    let fast = evaluate_policy_fixture(
        &mut worker,
        json!({
            "operation": "uia_pattern_timeout_and_disabled",
            "facts": {"enabled": true, "sleep_ms": 1, "timeout_ms": 500}
        }),
    )
    .expect("fast pattern response")["result"]
        .clone();
    assert_eq!(fast["ok"], true);
    assert_eq!(fast["status"], "completed");
    assert_eq!(fast["modal_may_have_opened"], false);

    let started = std::time::Instant::now();
    let pending = evaluate_policy_fixture(
        &mut worker,
        json!({
            "operation": "uia_pattern_timeout_and_disabled",
            "facts": {"enabled": true, "sleep_ms": 400, "timeout_ms": 80, "project_act_response": true}
        }),
    )
    .expect("pending pattern response")["result"]
        .clone();
    assert!(
        started.elapsed() < std::time::Duration::from_millis(350),
        "timed-out UIA worker call should return promptly without waiting full 400ms sleep"
    );
    assert_eq!(pending["ok"], true);
    assert_eq!(pending["status"], "pending");
    assert_eq!(pending["modal_may_have_opened"], true);
    assert_eq!(pending["via"], "ui-automation");
    assert_eq!(pending["timeout_ms"], 80);

    let projected =
        crate::windows::completed_action_result_with_evidence(&pending, "ui_automation", 0, None)
            .expect("completed_action_result_with_evidence accepts projected pending response");
    assert_eq!(projected["status"], "pending");
    assert_eq!(projected["modal_may_have_opened"], true);
    assert_eq!(projected["via"], "ui-automation");
    assert_eq!(projected["timeout_ms"], 80);

    // Wait long enough for the timed-out runspace to complete and run its compiled
    // CLR ThreadPool cleanup callback, then verify the same worker still serves requests.
    std::thread::sleep(std::time::Duration::from_millis(550));
    let follow_up = evaluate_policy_fixture(
        &mut worker,
        json!({
            "operation": "uia_pattern_timeout_and_disabled",
            "facts": {"enabled": true, "sleep_ms": 1, "timeout_ms": 500, "project_act_response": true}
        }),
    )
    .expect("worker must survive background timeout cleanup")["result"]
        .clone();
    assert_eq!(follow_up["ok"], true);
    assert_eq!(follow_up["message"], "invoked control");
}

#[rstest]
fn maya_plugin_warning_classification_is_codepage_independent() {
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    // The localized zh-CN warning label is built in-process from numeric HTML
    // entities. Sending the literal characters through a JSON/stdin worker or
    // a -Command argument decodes them with the console codepage, so on hosts
    // with a non-UTF-8 codepage the facts mangle and the classifier falls back
    // to "ordinary". Calling the real classifier directly keeps this fixture
    // deterministic on every Windows codepage.
    let script = r#"
$ErrorActionPreference = 'Stop'
$backend = Get-Content -Raw -LiteralPath windows_uia_backend.ps1
. ([scriptblock]::Create($backend.Substring(0, $backend.IndexOf('[Console]::Out.WriteLine'))))
function Check($facts, [string]$expectedTier, [string]$expectedCategory) {
  $tier = Control-Policy-Tier-From-Facts $facts
  $category = Control-Policy-Category-From-Facts $facts
  if ($tier -cne $expectedTier) { throw "tier mismatch: got [$tier], expected [$expectedTier]" }
  if ($category -cne $expectedCategory) { throw "category mismatch: got [$category], expected [$expectedCategory]" }
}
$allowCn = [System.Net.WebUtility]::HtmlDecode("&#20801;&#35768;")
$titleCn = [System.Net.WebUtility]::HtmlDecode("&#19981;&#21463;&#20449;&#20219;&#30340;&#25554;&#20214;&#21152;&#36733; - &#23433;&#20840;&#35686;&#21578;")
$allowEn = "Allow"
$titleEn = "Untrusted Plug-in Loading - Security Warning"
Check @{name=$allowEn; control_type="ControlType.Button"; process_id=100; maya_warning=@{process_id=100; exe="maya.exe"; title=$titleEn}} "action_confirmation" "plugin_trust"
Check @{name=$allowCn; control_type="ControlType.Button"; process_id=100; maya_warning=@{process_id=100; exe="maya.exe"; title=$titleCn}} "action_confirmation" "plugin_trust"
Check @{name=$allowEn; control_type="ControlType.Button"; process_id=100; maya_warning=@{process_id=100; exe="unrelated.exe"; title=$titleEn}} "task_grant" "ordinary"
Check @{name="Apply to all plug-ins in this location"; control_type="ControlType.CheckBox"; process_id=100; maya_warning=@{process_id=100; exe="maya.exe"; title=$titleEn}} "task_grant" "ordinary"
Check @{name=$allowEn; control_type="ControlType.Button"; process_id=100; maya_warning=@{process_id=100; exe="maya.exe"; title="Different Maya dialog"}} "task_grant" "ordinary"
Check @{name=$allowEn; control_type="ControlType.Button"; process_id=101; maya_warning=@{process_id=100; exe="maya.exe"; title=$titleEn}} "task_grant" "ordinary"
Check @{name=$allowEn; control_type="ControlType.Button"; process_id=100} "task_grant" "ordinary"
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
fn nested_qdialog_derives_warning_context_for_allow_button() {
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    // A modal QDialog owned by the Maya main window is exposed as a subtree
    // node. When a lease is bound to the main window, Element-Raw receives a
    // null context at the root and must derive one from the nested QDialog.
    // This exercises the pure derivation helpers in-process so the behavior
    // is deterministic on every host (no live dialog or codepage involved).
    let script = r#"
$ErrorActionPreference = 'Stop'
$backend = Get-Content -Raw -LiteralPath windows_uia_backend.ps1
. ([scriptblock]::Create($backend.Substring(0, $backend.IndexOf('[Console]::Out.WriteLine'))))
function Category-From-Ancestor($ancestor, [string]$buttonName) {
  $context = Effective-Maya-Warning-Context $null $ancestor
  $facts = @{
    is_password = $false
    secret_marker = $false
    name = $buttonName
    automation_id = ""
    class_name = ""
    control_type = "ControlType.Button"
    process_id = [int]$ancestor.process_id
    maya_warning = $context
  }
  return Control-Policy-Category-From-Facts $facts
}
$titleEn = "Untrusted Plug-in Loading - Security Warning"
$warningDialog = @{
  class_name = "QDialog"
  name = $titleEn
  native_window_handle = 12345
  process_id = 100
  exe = "maya.exe"
}
# The nested warning dialog must supply context; Allow becomes plugin_trust.
if ((Category-From-Ancestor $warningDialog "Allow") -cne "plugin_trust") { throw "nested QDialog Allow must be plugin_trust" }
# A non-Allow button must not be plugin_trust.
if ((Category-From-Ancestor $warningDialog "Cancel") -cne "ordinary") { throw "non-Allow button must be ordinary" }
# Not a QDialog: no context derived.
$notDialog = $warningDialog.Clone(); $notDialog.class_name = "QWidget"
if ((Category-From-Ancestor $notDialog "Allow") -cne "ordinary") { throw "non-QDialog must not derive context" }
# No native window handle: no context derived.
$noHandle = $warningDialog.Clone(); $noHandle.native_window_handle = 0
if ((Category-From-Ancestor $noHandle "Allow") -cne "ordinary") { throw "zero handle must not derive context" }
# Non-Maya process exe: no context derived.
$notMaya = $warningDialog.Clone(); $notMaya.exe = "unrelated.exe"
if ((Category-From-Ancestor $notMaya "Allow") -cne "ordinary") { throw "non-Maya exe must not derive context" }
# An inherited context still wins over derivation.
$inherited = @{process_id=100; exe="maya.exe"; title=$titleEn}
$factsInherited = @{
  is_password = $false; secret_marker = $false; name = "Allow"; automation_id = ""
  class_name = ""; control_type = "ControlType.Button"; process_id = 100
  maya_warning = (Effective-Maya-Warning-Context $inherited $notDialog)
}
if ((Control-Policy-Category-From-Facts $factsInherited) -cne "plugin_trust") { throw "inherited context must win" }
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
