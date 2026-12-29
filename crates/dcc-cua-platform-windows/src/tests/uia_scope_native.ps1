param([string]$BackendPath)
# Compile just the production predicates with inert OS adapters. These tests
# never enumerate live windows, process information or native menus.
$ErrorActionPreference = 'Stop'
$source = Get-Content -Raw -LiteralPath (Join-Path (Split-Path $BackendPath) 'windows_uia_native.cs')
function Part($start, $end) {
  $a = $source.IndexOf($start, [StringComparison]::Ordinal)
  $b = $source.IndexOf($end, $a, [StringComparison]::Ordinal)
  if ($a -lt 0 -or $b -le $a) {throw 'Missing scope predicate'}
  $code = $source.Substring($a, $b-$a)
  if ($code -match 'DllImport|extern |WindowsIdentity|OpenProcess|\.dll') { throw 'Unexpected native dependency' }
  return $code
}
$fact = Part 'public sealed class ProcessFact' 'private static ProcessFact ReadProcess'
$lineage = Part 'public static long VerifyLineage' 'public static long VerifiedProcessBirth'
$child = Part 'public static bool IsVerifiedChildWindow' '[DllImport'
$menu = Part 'public static bool IsActiveOwnedStandardMenuPopup' 'public static bool CanSetNativeEditText'
$gui = Part 'private struct NativeRect' '[DllImport'
Add-Type -TypeDefinition @"
using System;
using System.Text;
using System.Runtime.InteropServices;
public static class OfflineUiaScope {
  const uint GetWindowRoot = 2, GetWindowOwner = 4, GuiInMenuMode = 4, GuiPopupMenuMode = 16;
  static readonly IntPtr Host = new IntPtr(10), Panel = new IntPtr(11), Menu = new IntPtr(15);
  static string mode;
  $fact
  $lineage
  [StructLayout(LayoutKind.Sequential)]
  $gui
  $child
  $menu
  static ProcessFact Fake(uint pid) {
    if (pid == 100) return new ProcessFact { Pid=100, Session=5, Born=1000 };
    if (pid == 111 && mode == "cycle") return new ProcessFact { Pid=111, Session=5, Born=1200, Parent=110, WebView=true };
    if (pid == 111) return new ProcessFact { Pid=111, Session=5, Born=mode=="reused" ? 1300 : 1100, Parent=100, WebView=true };
    if (pid != 110 || mode == "unknown") return null;
    return new ProcessFact { Pid=110, Session=mode=="other-session" ? 6u : 5u,
      Born=mode=="older" ? 999 : 1200, WebView=mode!="other-image",
      Parent=mode=="other-host" ? 200u : (mode=="direct" ? 100u : 111u) };
  }
  public static long Birth(string scenario) {
    mode = scenario;
    return VerifyLineage(100, mode=="host-reused" ? 1001 : 1000, 110, Fake);
  }
  static uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid) {
    pid = hwnd.ToInt32()==12 ? 110u : 100u;
    if (hwnd == Panel && mode=="other-pid") pid = 200;
    return hwnd==Panel && mode=="other-thread" ? 9u : 8u;
  }
  static IntPtr GetAncestor(IntPtr hwnd, uint flag) {
    if (hwnd==Panel || hwnd.ToInt32()==12) return mode=="sibling" ? new IntPtr(20) : Host;
    return hwnd;
  }
  static bool IsChild(IntPtr root, IntPtr hwnd) {
    return mode!="detached" && root==Host && (hwnd==Panel || hwnd.ToInt32()==12);
  }
  static bool IsIconic(IntPtr hwnd) {return false;}
  static bool IsWindowCloaked(IntPtr hwnd) {return mode=="cloaked";}
  static bool IsWindowVisible(IntPtr hwnd) {return mode!="hidden";}
  static string ReadClassName(IntPtr hwnd) {return hwnd==Menu ? "#32768" : "QtPanel";}
  static int GetClassName(IntPtr hwnd, StringBuilder buffer, int capacity) {
    buffer.Append(ReadClassName(hwnd)); return buffer.Length;
  }
  static IntPtr GetWindow(IntPtr hwnd, uint key) {
    if (mode=="direct") return Host;
    if (mode=="other-owner") return new IntPtr(20);
    return IntPtr.Zero;
  }
  static bool EnumThreadWindows(uint tid, Func<IntPtr,IntPtr,bool> visit, IntPtr arg) {
    if (!visit(Menu, arg)) return false;
    if (mode=="multiple") return visit(Menu, arg);
    return mode!="enum-error";
  }
  static bool GetGUIThreadInfo(uint tid, ref GuiThreadInfo info) {
    info.Flags = mode=="idle" ? 0u : 20u;
    info.ActiveWindow = mode=="other-active" ? new IntPtr(20) : Host;
    info.CaptureWindow = mode=="foreign-capture" ? new IntPtr(20) : Panel;
    info.MenuOwnerWindow = mode=="direct" ? Host : Panel;
    return true;
  }
  public static bool Popup(string scenario) {
    mode=scenario;
    return WindowKind(Host, 100, Menu, 100)=="menu";
  }
  public static bool Embedded(string scenario) {
    mode=scenario;
    return WindowKind(Host,100,new IntPtr(12),110)=="webview";
  }
}
"@
foreach ($scenario in @('direct','nested')) {
  if ([OfflineUiaScope]::Birth($scenario) -ne 1200) {throw "Verified lineage refused: $scenario"}
}
foreach ($scenario in @('other-host','other-session','other-image','older','reused','cycle','unknown','host-reused')) {
  if ([OfflineUiaScope]::Birth($scenario) -ne 0) {throw "Unverified lineage accepted: $scenario"}
}
foreach ($scenario in @('direct','qt-panel')) {
  if (![OfflineUiaScope]::Popup($scenario)) {throw "Verified menu refused: $scenario"}
}
foreach ($scenario in @('other-owner','other-active','other-pid','other-thread','sibling','detached','hidden','cloaked','idle','multiple','enum-error','foreign-capture')) {
  if ([OfflineUiaScope]::Popup($scenario)) {throw "Invalid menu context admitted: $scenario"}
}
if (![OfflineUiaScope]::Embedded('valid')) {throw 'Valid web child refused'}
foreach ($scenario in @('sibling','detached','hidden')) {
  if ([OfflineUiaScope]::Embedded($scenario)) {throw "Wrong window tree accepted: $scenario"}
}
'Native ancestry, WebView and menu fixtures passed'
