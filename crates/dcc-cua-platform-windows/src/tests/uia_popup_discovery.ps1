param([string]$BackendPath)
$ErrorActionPreference = "Stop"

# Exercise the actual enumeration loop with synthetic handles only. No native
# window functions are invoked. Compile the fallback with Windows PowerShell.
$native = Get-Content -Raw (Join-Path (Split-Path $BackendPath) 'windows_uia_native.cs')
Add-Type -TypeDefinition $native
$start = $native.IndexOf('public sealed class RelatedPopupEnumeration {')
$end = $native.IndexOf('public static bool IsVerifiedChildWindow(', $start)
$method = $native.Substring($start, $end - $start)
if ($method.Contains('DllImport')) { throw 'unexpected native import in fixture' }
$limit = [regex]::Match($native, 'private const int MaxRelatedPopups = \d+;').Value
Add-Type -TypeDefinition @"
using System;
public static class FixtureNativeUi {
  $limit
  private const int GwlStyle = 0, WsChild = 1, GetWindowOwner = 2;
  private struct NativeRect { public int Left, Right, Top, Bottom; }
  public static int Count;
  public static string Mode;
  public static uint ResolveRealWindowProcessId(IntPtr hwnd) { return 42; }
  private static bool EnumWindows(Func<IntPtr, IntPtr, bool> visit, IntPtr data) {
    if (Mode == "throw") throw new InvalidOperationException();
    for (int i = 1; i <= Count; ++i) {
      if (!visit(new IntPtr(i), data)) return false;
    }
    return Mode != "failure";
  }
  private static bool IsWindowVisible(IntPtr hwnd) { return true; }
  private static bool IsIconic(IntPtr hwnd) { return false; }
  private static bool IsWindowCloaked(IntPtr hwnd) { return false; }
  private static int GetWindowLong(IntPtr hwnd, int field) { return 0; }
  private static string ReadClassName(IntPtr hwnd) { return "Sample"; }
  private static bool IsExcludedShellClass(string name) { return false; }
  private static bool IsActiveOwnedStandardMenuPopup(IntPtr root, IntPtr popup, uint pid) { return false; }
  private static IntPtr GetWindow(IntPtr hwnd, int field) {
    return Mode == "unrelated" && hwnd.ToInt32() == 17 ? IntPtr.Zero : new IntPtr(90);
  }
  private static bool GetWindowRect(IntPtr hwnd, out NativeRect rect) {
    rect = new NativeRect { Left = 0, Top = 0, Right = 5, Bottom = 5 };
    return (Mode != "bounds" || hwnd.ToInt32() != 2) && (Mode != "unrelated" || hwnd.ToInt32() != 17);
  }
  $method
}
"@
$tokens = $null
$errors = $null
$ast = [System.Management.Automation.Language.Parser]::ParseFile($BackendPath, [ref]$tokens, [ref]$errors)
if ($errors.Count) { throw "Backend parse failed" }
$fn = $ast.Find({ param($n)
  $n -is [System.Management.Automation.Language.FunctionDefinitionAst] -and
  $n.Name -eq 'Find-Related-Popup-Roots'
}, $false)
$definition = $fn.Extent.Text.Replace('[System.Windows.Automation.AutomationElement]$root', '$root')
$definition = $definition.Replace('[DccMcpNativeUi]', '[FixtureNativeUi]')
$definition = $definition.Replace('[System.Windows.Automation.AutomationElement]::FromHandle($popupHandle)', 'Read-Popup $popupHandle')
if ($definition.Contains('System.Windows.Automation') -or $definition.Contains('DccMcpNativeUi')) { throw 'unexpected UIA dependency' }
. ([scriptblock]::Create($definition))
function Read-Popup($handle) {
  if ($handle.ToInt32() -eq 2) {
    if ([FixtureNativeUi]::Mode -eq 'lookup') { throw 'unavailable' }
    if ([FixtureNativeUi]::Mode -eq 'null') { return $null }
  }
  return $handle
}
function Get-UiaAnchor($processId, $handle) { return @{ kind = "popup" } }
function Read-UiaRoot($handle) { return Read-Popup ([IntPtr]::new([long]$handle)) }
function Test-UiaExactRoot($element, $handle) { return $true }
function Exact-Root-Uia-Window-Handle($handle) { return [long]$handle }
function Denied-Target-Reason($element) {
  if ([FixtureNativeUi]::Mode -eq 'excluded' -and $element.ToInt32() -eq 2) { return 'excluded' }
}
function Assert-Popups($mode, $count, $expected, $truncated) {
  [FixtureNativeUi]::Count = $count
  [FixtureNativeUi]::Mode = $mode
  $script:snapshotTruncated = $false
  $result = @(Find-Related-Popup-Roots @{ Current = @{ NativeWindowHandle = 90 } })
  if ($result.Count -ne $expected -or $script:snapshotTruncated -ne $truncated) {
    throw "Unexpected popup evidence for $mode with $count handles"
  }
}
Assert-Popups normal 0 0 $false
Assert-Popups normal 16 16 $false
Assert-Popups normal 17 16 $true
Assert-Popups unrelated 17 16 $false
Assert-Popups excluded 3 2 $false
Assert-Popups bounds 3 2 $true
Assert-Popups lookup 3 2 $true
Assert-Popups null 3 2 $true
Assert-Popups failure 1 1 $true
Assert-Popups throw 1 0 $true
