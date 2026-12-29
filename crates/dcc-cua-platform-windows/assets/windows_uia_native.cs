using System;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;

public static class DccMcpNativeUi {
  private const uint GuiInMenuMode = 0x00000004;
  private const uint GuiPopupMenuMode = 0x00000010;
  private const uint GetWindowOwner = 4;
  private const uint GetWindowRoot = 2;
  private const int GwlStyle = -16;
  private const int EsPassword = 0x0020;
  private const int EsReadOnly = 0x0800;
  private const uint WmSetText = 0x000C;
  private const uint WmGetText = 0x000D;
  private const uint WmGetTextLength = 0x000E;
  private const int MaxNativeEditReadbackChars = 65536;
  private const int WsChild = 0x40000000;
  private const uint DwmwaCloaked = 14;
  private const int MaxRelatedPopups = 16;

  private delegate bool EnumWindowsProc(IntPtr hWnd, IntPtr lParam);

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

  [DllImport("user32.dll")]
  [return: MarshalAs(UnmanagedType.Bool)]
  private static extern bool EnumWindows(EnumWindowsProc lpEnumFunc, IntPtr lParam);

  [DllImport("user32.dll")]
  [return: MarshalAs(UnmanagedType.Bool)]
  private static extern bool EnumChildWindows(IntPtr hWndParent, EnumWindowsProc lpEnumFunc, IntPtr lParam);

  [DllImport("user32.dll")]
  private static extern bool EnumThreadWindows(uint thread, EnumWindowsProc callback, IntPtr data);

  // Query only the candidate and its bounded live ancestry. No inventory,
  // command lines or paths cross the worker boundary.
  [StructLayout(LayoutKind.Sequential)]
  private struct BasicProcessInfo {
    public IntPtr ExitStatus, Peb, Affinity, Priority, ProcessId, ParentId;
  }

  [DllImport("ntdll.dll")]
  private static extern int NtQueryInformationProcess(IntPtr process, int type,
    out BasicProcessInfo info, int size, out int written);
  [DllImport("kernel32.dll")]
  private static extern IntPtr OpenProcess(uint access, bool inherit, uint pid);
  [DllImport("kernel32.dll")]
  private static extern bool CloseHandle(IntPtr handle);
  [DllImport("kernel32.dll")]
  private static extern bool GetProcessTimes(IntPtr process, out long born, out long exit, out long kernel, out long user);
  [DllImport("kernel32.dll")]
  private static extern bool GetExitCodeProcess(IntPtr process, out uint code);
  [DllImport("kernel32.dll")]
  private static extern uint GetCurrentProcessId();
  [DllImport("kernel32.dll", CharSet = CharSet.Unicode)]
  private static extern bool QueryFullProcessImageName(IntPtr process, uint flags, StringBuilder path, ref int size);
  [DllImport("kernel32.dll")]
  private static extern bool ProcessIdToSessionId(uint pid, out uint session);
  [DllImport("advapi32.dll")]
  private static extern bool OpenProcessToken(IntPtr process, uint access, out IntPtr token);

  public sealed class ProcessFact {
    public uint Pid, Parent, Session;
    public long Born;
    public bool WebView;
  }

  private static ProcessFact ReadProcess(uint pid) {
    if (pid == 0) return null;
    IntPtr handle = OpenProcess(0x1000, false, pid); // PROCESS_QUERY_LIMITED_INFORMATION
    if (handle == IntPtr.Zero) return null;
    try {
      uint session, callerSession, status;
      long born, exit, kernel, user;
      BasicProcessInfo basic;
      int written, size = Marshal.SizeOf(typeof(BasicProcessInfo));
      if (!GetProcessTimes(handle, out born, out exit, out kernel, out user) || born <= 0 ||
          !GetExitCodeProcess(handle, out status) || status != 259 ||
          !ProcessIdToSessionId(pid, out session) || session == 0 ||
          !ProcessIdToSessionId(GetCurrentProcessId(), out callerSession) || session != callerSession ||
          NtQueryInformationProcess(handle, 0, out basic, size, out written) != 0 ||
          written < size || basic.ProcessId.ToInt64() != pid) return null;
      IntPtr token;
      if (!OpenProcessToken(handle, 8, out token)) return null; // TOKEN_QUERY, SID only
      try {
        using (var caller = System.Security.Principal.WindowsIdentity.GetCurrent())
        using (var candidate = new System.Security.Principal.WindowsIdentity(token)) {
          if (caller.User == null || !caller.User.Equals(candidate.User)) return null;
        }
      } finally { CloseHandle(token); }
      int length = 32768;
      var path = new StringBuilder(length);
      if (!QueryFullProcessImageName(handle, 0, path, ref length)) return null;
      return new ProcessFact { Pid = pid, Parent = unchecked((uint)basic.ParentId.ToInt64()),
        Born = born, Session = session, WebView = String.Equals(
          System.IO.Path.GetFileName(path.ToString()), "msedgewebview2.exe", StringComparison.OrdinalIgnoreCase) };
    } finally { CloseHandle(handle); }
  }

  // A process name or a reparented child HWND on its own is insufficient.
  // Check birth order on every edge so recycled parent IDs cannot establish ownership.
  public static long VerifyLineage(uint host, long hostBorn, uint candidate, Func<uint, ProcessFact> read) {
    var root = read(host);
    if (root == null || root.Pid != host || host == 0 || hostBorn <= 0 ||
        root.Born != hostBorn || root.Session == 0 || candidate == 0) return 0;
    if (candidate == host) return hostBorn;
    long result = 0, youngest = Int64.MaxValue;
    var seen = new System.Collections.Generic.List<uint>();
    for (int depth = 0; depth < 8; depth++) {
      if (seen.Contains(candidate)) return 0;
      seen.Add(candidate);
      var current = read(candidate);
      if (current == null || !current.WebView || current.Pid != candidate ||
          current.Session != root.Session || current.Born < root.Born ||
          current.Born > youngest || current.Parent == 0) return 0;
      if (depth == 0) result = current.Born;
      if (current.Parent == host) return result;
      youngest = current.Born;
      candidate = current.Parent;
    }
    return 0;
  }

  public static long VerifiedProcessBirth(uint host, long hostBorn, uint candidate) {
    try { return VerifyLineage(host, hostBorn, candidate, ReadProcess); }
    catch { return 0; }
  }

  [DllImport("user32.dll")]
  [return: MarshalAs(UnmanagedType.Bool)]
  private static extern bool GetWindowRect(IntPtr hWnd, out NativeRect lpRect);

  [DllImport("dwmapi.dll")]
  private static extern int DwmGetWindowAttribute(
    IntPtr hWnd,
    uint dwAttribute,
    out uint pvAttribute,
    int cbAttribute
  );

  private static bool IsWindowCloaked(IntPtr hWnd) {
    uint cloaked;
    return DwmGetWindowAttribute(hWnd, DwmwaCloaked, out cloaked, sizeof(uint)) != 0 || cloaked != 0;
  }

  private static bool IsExcludedShellClass(string className) {
    if (String.IsNullOrWhiteSpace(className)) {
      return false;
    }
    switch (className.Trim().ToLowerInvariant()) {
      case "shell_traywnd":
      case "shell_secondarytraywnd":
      case "progman":
      case "workerw":
      case "dv2controlhost":
      case "notifyiconoverflowwindow":
      case "toplevelwindowforoverflowxamlisland":
      case "tasklistthumbnailwnd":
      case "taskmanagerwindow":
      case "multitaskingviewframe":
        return true;
      default:
        return false;
    }
  }

  private static string ReadClassName(IntPtr hWnd) {
    var sb = new StringBuilder(256);
    int len = GetClassName(hWnd, sb, sb.Capacity);
    return len > 0 ? sb.ToString(0, len) : string.Empty;
  }

  public static uint ResolveRealWindowProcessId(IntPtr hWnd) {
    if (hWnd == IntPtr.Zero) {
      return 0;
    }
    uint pid;
    if (GetWindowThreadProcessId(hWnd, out pid) == 0 || pid == 0) {
      return 0;
    }
    if (String.Equals(ReadClassName(hWnd), "ApplicationFrameWindow", StringComparison.Ordinal)) {
      uint corePid = 0;
      EnumChildWindows(hWnd, (child, _) => {
        if (String.Equals(ReadClassName(child), "Windows.UI.Core.CoreWindow", StringComparison.Ordinal)) {
          uint childPid;
          if (GetWindowThreadProcessId(child, out childPid) != 0 && childPid != 0 && childPid != pid) {
            corePid = childPid;
            return false;
          }
        }
        return true;
      }, IntPtr.Zero);
      if (corePid != 0) {
        return corePid;
      }
    }
    return pid;
  }

  public sealed class RelatedPopupEnumeration {
    public readonly IntPtr[] Handles;
    public readonly bool Truncated;

    public RelatedPopupEnumeration(IntPtr[] handles, bool truncated) {
      Handles = handles;
      Truncated = truncated;
    }
  }

  public static RelatedPopupEnumeration EnumRelatedPopupHandles(IntPtr targetHwnd, uint expectedProcessId) {
    var results = new System.Collections.Generic.List<IntPtr>();
    if (targetHwnd == IntPtr.Zero || expectedProcessId == 0) {
      return new RelatedPopupEnumeration(results.ToArray(), true);
    }
    bool truncated = false;
    bool completed = EnumWindows((hwnd, _) => {
      if (hwnd == IntPtr.Zero || hwnd == targetHwnd || !IsWindowVisible(hwnd) || IsIconic(hwnd) || IsWindowCloaked(hwnd)) {
        return true;
      }
      int style = GetWindowLong(hwnd, GwlStyle);
      if ((style & WsChild) != 0) {
        return true;
      }
      uint resolvedPid = ResolveRealWindowProcessId(hwnd);
      if (resolvedPid != expectedProcessId) {
        return true;
      }
      string className = ReadClassName(hwnd);
      if (IsExcludedShellClass(className)) {
        return true;
      }
      IntPtr owner = GetWindow(hwnd, GetWindowOwner);
      bool isOwned = owner == targetHwnd;
      bool isStandardMenu = String.Equals(className, "#32768", StringComparison.Ordinal);
      if (isStandardMenu ? !IsActiveOwnedStandardMenuPopup(targetHwnd, hwnd, expectedProcessId) : !isOwned) {
        return true;
      }
      NativeRect rect;
      if (!GetWindowRect(hwnd, out rect)) {
        truncated = true;
        return true;
      }
      if (rect.Right <= rect.Left || rect.Bottom <= rect.Top) {
        return true;
      }
      if (results.Count >= MaxRelatedPopups) {
        truncated = true;
      } else {
        results.Add(hwnd);
      }
      return true;
    }, IntPtr.Zero);
    if (!completed) {
      truncated = true;
    }
    return new RelatedPopupEnumeration(results.ToArray(), truncated);
  }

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
    if (!IsWindowVisible(popup) || IsIconic(popup) || IsWindowCloaked(popup)) {
      return false;
    }
    var info = new GuiThreadInfo {
      Size = (uint)Marshal.SizeOf(typeof(GuiThreadInfo))
    };
    if (!GetGUIThreadInfo(rootThreadId, ref info) ||
        (info.Flags & GuiInMenuMode) == 0 || (info.Flags & 0x0a) != 0 ||
        info.MoveSizeWindow != IntPtr.Zero ||
        (info.ActiveWindow != IntPtr.Zero && info.ActiveWindow != authorizedRoot)) return false;
    IntPtr owner = GetWindow(popup, GetWindowOwner);
    if (info.MenuOwnerWindow != authorizedRoot) {
      // Qt can give TrackPopupMenu a menu-bar/panel child while GW_OWNER
      // on the top-level #32768 is zero. Require the exact GUI thread and root.
      uint childPid;
      if (info.MenuOwnerWindow == IntPtr.Zero ||
          GetWindowThreadProcessId(info.MenuOwnerWindow, out childPid) != rootThreadId ||
          childPid != expectedProcessId ||
          !IsVerifiedChildWindow(authorizedRoot, info.MenuOwnerWindow, expectedProcessId)) return false;
    }
    if (owner == authorizedRoot && info.ActiveWindow == authorizedRoot &&
        info.MenuOwnerWindow == authorizedRoot) return true;
    if ((info.Flags & GuiPopupMenuMode) == 0 ||
        (owner != IntPtr.Zero && owner != info.MenuOwnerWindow) ||
        (info.CaptureWindow != IntPtr.Zero && info.CaptureWindow != popup &&
         info.CaptureWindow != authorizedRoot && info.CaptureWindow != info.MenuOwnerWindow)) return false;
    int menus = 0;
    bool complete = EnumThreadWindows(rootThreadId, (candidate, data) => {
      if (IsWindowVisible(candidate) && ReadClassName(candidate) == "#32768") menus++;
      return menus <= 1;
    }, IntPtr.Zero);
    return complete && menus == 1;
  }

  public static string WindowKind(IntPtr root, uint rootPid, IntPtr hwnd, uint pid) {
    uint owner;
    if (root == IntPtr.Zero || hwnd == IntPtr.Zero || rootPid == 0 || pid == 0 ||
        GetWindowThreadProcessId(root, out owner) == 0 || owner != rootPid ||
        GetAncestor(root, GetWindowRoot) != root ||
        GetWindowThreadProcessId(hwnd, out owner) == 0 || owner != pid) return null;
    if (hwnd == root) return pid == rootPid ? "host" : null;
    if (pid != rootPid) return IsVerifiedChildWindow(root, hwnd, pid) ? "webview" : null;
    if (GetAncestor(hwnd, GetWindowRoot) == root && IsChild(root, hwnd)) return "child";
    if (ReadClassName(hwnd) == "#32768")
      return IsActiveOwnedStandardMenuPopup(root, hwnd, rootPid) ? "menu" : null;
    if (GetAncestor(hwnd, GetWindowRoot) == hwnd && IsWindowVisible(hwnd) && !IsIconic(hwnd) &&
        !IsWindowCloaked(hwnd) && GetWindow(hwnd, GetWindowOwner) == root) return "popup";
    // Controls of an owned dialog are valid only through that very dialog.
    IntPtr dialog = GetAncestor(hwnd, GetWindowRoot);
    if (dialog == IntPtr.Zero || dialog == hwnd || !IsChild(dialog, hwnd) ||
        GetWindowThreadProcessId(dialog, out owner) == 0 || owner != rootPid ||
        GetWindow(dialog, GetWindowOwner) != root || !IsWindowVisible(dialog) ||
        IsWindowCloaked(dialog) || ReadClassName(dialog) == "#32768") return null;
    return "child";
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

public static class DccCuaUiaTimeoutCleanup {
  private sealed class CleanupState {
    public IAsyncResult AsyncResult;
    public IDisposable PowerShellInstance;
    public IDisposable RunspaceInstance;
  }

  public static void Schedule(IAsyncResult asyncResult, IDisposable ps, IDisposable rs) {
    CleanupState state = new CleanupState {
      AsyncResult = asyncResult,
      PowerShellInstance = ps,
      RunspaceInstance = rs
    };
    ThreadPool.QueueUserWorkItem(RunCleanup, state);
  }

  private static void RunCleanup(object obj) {
    CleanupState state = obj as CleanupState;
    if (state == null) {
      return;
    }
    WaitHandle waitHandle = null;
    if (state.AsyncResult != null) {
      try {
        waitHandle = state.AsyncResult.AsyncWaitHandle;
        if (waitHandle != null) {
          waitHandle.WaitOne(60000);
        }
      } catch {}
    }
    try {
      if (state.PowerShellInstance != null) {
        state.PowerShellInstance.Dispose();
      }
    } catch {}
    try {
      if (state.RunspaceInstance != null) {
        state.RunspaceInstance.Dispose();
      }
    } catch {}
    IDisposable waitDisposable = waitHandle as IDisposable;
    if (waitDisposable != null) {
      try {
        waitDisposable.Dispose();
      } catch {}
    }
    IDisposable asyncDisposable = state.AsyncResult as IDisposable;
    if (asyncDisposable != null) {
      try {
        asyncDisposable.Dispose();
      } catch {}
    }
  }
}
