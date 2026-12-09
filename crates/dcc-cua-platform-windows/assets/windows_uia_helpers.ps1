Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
using System.Text;

public static class DccMcpNativeUi {
  private const uint GuiInMenuMode = 0x00000004;
  private const uint GetWindowOwner = 4;
  private const uint GetWindowRoot = 2;
  private const int GwlStyle = -16;
  private const int EsPassword = 0x0020;
  private const int EsReadOnly = 0x0800;
  private const uint WmSetText = 0x000C;
  private const uint WmGetText = 0x000D;
  private const uint WmGetTextLength = 0x000E;
  private const int MaxNativeEditReadbackChars = 65536;

  [StructLayout(LayoutKind.Sequential)]
  private struct NativeRect {
    public int Left;
    public int Top;
    public int Right;
    public int Bottom;
  }

  [StructLayout(LayoutKind.Sequential)]
  private struct GuiThreadInfo {
    public uint Size;
    public uint Flags;
    public IntPtr ActiveWindow;
    public IntPtr FocusWindow;
    public IntPtr CaptureWindow;
    public IntPtr MenuOwnerWindow;
    public IntPtr MoveSizeWindow;
    public IntPtr CaretWindow;
    public NativeRect CaretRect;
  }

  [DllImport("user32.dll", CharSet = CharSet.Auto)]
  public static extern IntPtr SendMessage(IntPtr hWnd, uint message, IntPtr wParam, IntPtr lParam);

  [DllImport("user32.dll", CharSet = CharSet.Unicode)]
  public static extern IntPtr SendMessageW(IntPtr hWnd, uint message, IntPtr wParam, string lParam);

  [DllImport("user32.dll", CharSet = CharSet.Unicode, EntryPoint = "SendMessageW")]
  public static extern IntPtr SendMessageGetText(IntPtr hWnd, uint message, IntPtr wParam, StringBuilder lParam);

  [DllImport("user32.dll", EntryPoint = "GetWindowLongW")]
  public static extern int GetWindowLong(IntPtr hWnd, int nIndex);

  [DllImport("user32.dll")]
  [return: MarshalAs(UnmanagedType.Bool)]
  public static extern bool IsWindowEnabled(IntPtr hWnd);

  [DllImport("user32.dll")]
  public static extern IntPtr GetWindow(IntPtr hWnd, uint command);

  [DllImport("user32.dll")]
  [return: MarshalAs(UnmanagedType.Bool)]
  public static extern bool IsChild(IntPtr hWndParent, IntPtr hWnd);

  [DllImport("user32.dll", CharSet = CharSet.Unicode)]
  public static extern int GetClassName(IntPtr hWnd, StringBuilder className, int maxCount);

  [DllImport("user32.dll")]
  public static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint processId);

  [DllImport("user32.dll")]
  [return: MarshalAs(UnmanagedType.Bool)]
  public static extern bool IsWindowVisible(IntPtr hWnd);

  [DllImport("user32.dll")]
  [return: MarshalAs(UnmanagedType.Bool)]
  public static extern bool IsIconic(IntPtr hWnd);

  [DllImport("user32.dll")]
  public static extern IntPtr GetAncestor(IntPtr hWnd, uint flags);

  public static bool IsVerifiedChildWindow(IntPtr root, IntPtr child, uint childProcessId) {
    if (root == IntPtr.Zero || child == IntPtr.Zero || root == child) {
      return false;
    }
    uint processId;
    if (GetWindowThreadProcessId(child, out processId) == 0 || processId != childProcessId) {
      return false;
    }
    return GetAncestor(child, GetWindowRoot) == root && IsChild(root, child) && IsWindowVisible(child);
  }

  [DllImport("user32.dll")]
  [return: MarshalAs(UnmanagedType.Bool)]
  private static extern bool GetGUIThreadInfo(uint threadId, ref GuiThreadInfo info);

  public static bool IsActiveOwnedStandardMenuPopup(
    IntPtr authorizedRoot,
    IntPtr popup,
    uint expectedProcessId
  ) {
    if (authorizedRoot == IntPtr.Zero || popup == IntPtr.Zero) {
      return false;
    }
    uint rootProcessId;
    uint popupProcessId;
    uint rootThreadId = GetWindowThreadProcessId(authorizedRoot, out rootProcessId);
    uint popupThreadId = GetWindowThreadProcessId(popup, out popupProcessId);
    if (rootThreadId == 0 || popupThreadId != rootThreadId ||
        rootProcessId != expectedProcessId || popupProcessId != expectedProcessId) {
      return false;
    }
    var className = new StringBuilder(256);
    if (GetClassName(popup, className, className.Capacity) <= 0 ||
        !String.Equals(className.ToString(), "#32768", StringComparison.Ordinal)) {
      return false;
    }
    if (!IsWindowVisible(popup) || GetWindow(popup, GetWindowOwner) != authorizedRoot) {
      return false;
    }
    var info = new GuiThreadInfo {
      Size = (uint)Marshal.SizeOf(typeof(GuiThreadInfo))
    };
    return GetGUIThreadInfo(rootThreadId, ref info) &&
      (info.Flags & GuiInMenuMode) != 0 &&
      info.ActiveWindow == authorizedRoot &&
      info.MenuOwnerWindow == authorizedRoot;
  }

  public static bool CanSetNativeEditText(IntPtr hWnd, uint expectedProcessId) {
    if (hWnd == IntPtr.Zero) {
      return false;
    }
    uint processId;
    if (GetWindowThreadProcessId(hWnd, out processId) == 0 || processId != expectedProcessId) {
      return false;
    }
    if (!IsWindowVisible(hWnd) || !IsWindowEnabled(hWnd)) {
      return false;
    }
    var className = new StringBuilder(256);
    if (GetClassName(hWnd, className, className.Capacity) <= 0 ||
        !String.Equals(className.ToString(), "Edit", StringComparison.OrdinalIgnoreCase)) {
      return false;
    }
    int style = GetWindowLong(hWnd, GwlStyle);
    return (style & (EsReadOnly | EsPassword)) == 0;
  }

  public static bool TrySetNativeEditText(IntPtr hWnd, uint expectedProcessId, string text) {
    if (!CanSetNativeEditText(hWnd, expectedProcessId)) {
      return false;
    }
    return SendMessageW(hWnd, WmSetText, IntPtr.Zero, text ?? string.Empty) != IntPtr.Zero;
  }

  public static string ReadNativeEditText(IntPtr hWnd, uint expectedProcessId) {
    return TryGetNativeEditText(hWnd, expectedProcessId);
  }

  public static string TryGetNativeEditText(IntPtr hWnd, uint expectedProcessId) {
    if (hWnd == IntPtr.Zero) {
      return null;
    }
    uint processId;
    if (GetWindowThreadProcessId(hWnd, out processId) == 0 || processId != expectedProcessId) {
      return null;
    }
    if (!IsWindowVisible(hWnd)) {
      return null;
    }
    var className = new StringBuilder(256);
    if (GetClassName(hWnd, className, className.Capacity) <= 0 ||
        !String.Equals(className.ToString(), "Edit", StringComparison.OrdinalIgnoreCase)) {
      return null;
    }
    int style = GetWindowLong(hWnd, GwlStyle);
    if ((style & EsPassword) != 0) {
      return null;
    }
    int length = unchecked((int)SendMessage(hWnd, WmGetTextLength, IntPtr.Zero, IntPtr.Zero).ToInt64());
    if (length < 0) {
      return null;
    }
    if (length == 0) {
      return string.Empty;
    }
    int bounded = Math.Min(length, MaxNativeEditReadbackChars);
    var buffer = new StringBuilder(bounded + 1);
    int copied = unchecked((int)SendMessageGetText(hWnd, WmGetText, new IntPtr(buffer.Capacity), buffer).ToInt64());
    if (copied < 0) {
      return null;
    }
    return buffer.ToString(0, Math.Min(copied, buffer.Length));
  }
}
"@

function Find-Process-Root($processIds) {
  if ($processIds.Count -ne 1) { return $null }
  try {
    $proc = Get-Process -Id ([int]$processIds[0]) -ErrorAction Stop
    if ($proc.MainWindowHandle -eq [IntPtr]::Zero) { return $null }
    return [System.Windows.Automation.AutomationElement]::FromHandle($proc.MainWindowHandle)
  } catch {
    return $null
  }
}

function Find-Owned-Standard-Menu-Popup(
  [System.Windows.Automation.AutomationElement]$authorizedRoot
) {
  if (-not [bool]$payload.scope.allow_owned_standard_menu_popup) { return $null }
  try {
    $rootInfo = $authorizedRoot.Current
    $rootHandle = [IntPtr]::new([long]$rootInfo.NativeWindowHandle)
    if ($rootHandle -eq [IntPtr]::Zero) { return $null }
    $rootProcessId = [uint32]$rootInfo.ProcessId
    $condition = New-Object System.Windows.Automation.PropertyCondition(
      [System.Windows.Automation.AutomationElement]::ClassNameProperty,
      "#32768"
    )
    $matches = $authorizedRoot.FindAll([System.Windows.Automation.TreeScope]::Children, $condition)
    if ($matches.Count -ne 1) { return $null }
    $popup = $matches.Item(0)
    $popupInfo = $popup.Current
    if (([string]$popupInfo.ClassName) -cne "#32768") { return $null }
    if ([uint32]$popupInfo.ProcessId -ne $rootProcessId) { return $null }
    $popupHandle = [IntPtr]::new([long]$popupInfo.NativeWindowHandle)
    if (-not [DccMcpNativeUi]::IsActiveOwnedStandardMenuPopup(
      $rootHandle,
      $popupHandle,
      $rootProcessId
    )) { return $null }
    return [System.Windows.Automation.AutomationElement]::FromHandle($popupHandle)
  } catch {}
  return $null
}

function Invoke-NativeButtonClick($element) {
  try {
    $handle = [IntPtr]::new([long]$element.Current.NativeWindowHandle)
    if ($handle -eq [IntPtr]::Zero) { return $false }
    [void][DccMcpNativeUi]::SendMessage($handle, 0x00F5, [IntPtr]::Zero, [IntPtr]::Zero)
    return $true
  } catch {
    return $false
  }
}

function Native-Edit-SetText-Allowed-From-Facts($facts) {
  if ($null -eq $facts) { return $false }
  return [bool]$facts.handle_nonzero -and
    [bool]$facts.same_process -and
    (([string]$facts.class_name).Equals("Edit", [System.StringComparison]::OrdinalIgnoreCase)) -and
    [bool]$facts.visible -and
    [bool]$facts.enabled -and
    (-not [bool]$facts.is_password) -and
    (-not [bool]$facts.is_read_only)
}

function Invoke-NativeEditSetText($element, [string]$text) {
  try {
    $info = $element.Current
    if ([bool]$info.IsPassword -or -not [bool]$info.IsEnabled) { return $false }
    $handle = [IntPtr]::new([long]$info.NativeWindowHandle)
    if ($handle -eq [IntPtr]::Zero) { return $false }
    return [DccMcpNativeUi]::TrySetNativeEditText($handle, [uint32]$info.ProcessId, $text)
  } catch {
    return $false
  }
}

function Try-Get-NativeEditText($element) {
  try {
    $info = $element.Current
    if ([bool]$info.IsPassword) { return $null }
    if (-not ([string]$info.ClassName).Equals("Edit", [System.StringComparison]::OrdinalIgnoreCase)) { return $null }
    $handle = [IntPtr]::new([long]$info.NativeWindowHandle)
    if ($handle -eq [IntPtr]::Zero) { return $null }
    return [DccMcpNativeUi]::TryGetNativeEditText($handle, [uint32]$info.ProcessId)
  } catch {
    return $null
  }
}
