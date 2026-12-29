// A background UIA Invoke must not implicitly call SetFocus. Resolve the
// already authorized element under the same root in a private CUIAutomation8
// client and compare the live identity again before its sole mutation.
using System;
using DccUia;

public static class DccCuaBackgroundButton {
    const int RuntimeIdProperty = 30000;
    const int InvokePattern = 10000;
    const int ButtonControlType = 50000;

    // A second COM client may resolve a recycled runtime ID. Re-establish
    // the native owner before reading strings and again before invoking.
    private static bool SameBranch(IUIAutomation2 client, IUIAutomationElement root,
                                  IUIAutomationElement target, int rootPid, int elementPid,
                                  IntPtr host, long hostBorn, uint hostThread,
                                  IntPtr anchor, uint anchorThread, long anchorBorn) {
        uint owner;
        if (DccMcpNativeUi.GetWindowThreadProcessId(host, out owner) != hostThread || owner != rootPid ||
            DccMcpNativeUi.GetWindowThreadProcessId(anchor, out owner) != anchorThread || owner != elementPid ||
            DccMcpNativeUi.VerifiedProcessBirth((uint)rootPid, hostBorn, (uint)elementPid) != anchorBorn ||
            DccMcpNativeUi.WindowKind(host, (uint)rootPid, anchor, (uint)elementPid) == null ||
            DccMcpNativeUi.WindowKind(host, (uint)rootPid, root.CurrentNativeWindowHandle, (uint)rootPid) == null)
            return false;
        var walker = client.RawViewWalker;
        var current = target;
        bool found = false;
        for (int i = 0; i < 256 && current != null; ++i) {
            int pid = current.CurrentProcessId;
            if (pid != rootPid && pid != elementPid) return false;
            IntPtr native = current.CurrentNativeWindowHandle;
            if (!found && pid != elementPid) return false;
            if (native != IntPtr.Zero) {
                if (!found && native != anchor) return false;
                if (DccMcpNativeUi.WindowKind(host, (uint)rootPid, native, (uint)pid) == null) return false;
                found = true;
            }
            if (client.CompareElements(current, root) != 0) return found && pid == rootPid;
            current = walker.GetParentElement(current);
        }
        return false;
    }

    public static void Invoke(IntPtr hwnd, int rootPid, int elementPid, int[] id,
                              string name, string automationId, string className,
                              IntPtr host, long hostBorn, uint hostThread,
                              IntPtr anchor, uint anchorThread, long anchorBorn) {
        if (hwnd == IntPtr.Zero || rootPid <= 0 || elementPid <= 0 || anchorBorn <= 0 ||
            hostBorn <= 0 || hostThread == 0 || anchorThread == 0 ||
            id == null || id.Length < 2 || String.IsNullOrWhiteSpace(name))
            throw new InvalidOperationException("Missing background button identity");

        var client = (IUIAutomation2)new CUIAutomation8();
        client.AutoSetFocus = 0;
        var root = client.ElementFromHandle(hwnd);
        if (client.AutoSetFocus != 0 || root == null || root.CurrentProcessId != rootPid ||
            root.CurrentNativeWindowHandle != hwnd)
            throw new InvalidOperationException("Background invocation root changed");

        var condition = client.CreatePropertyCondition(RuntimeIdProperty, id);
        var target = root.FindFirst(TreeScope.TreeScope_Descendants, condition);
        if (target == null || client.CompareRuntimeIds(id, target.GetRuntimeId()) == 0 ||
            target.CurrentProcessId != elementPid || target.CurrentControlType != ButtonControlType ||
            target.CurrentNativeWindowHandle != IntPtr.Zero ||
            !SameBranch(client, root, target, rootPid, elementPid, host, hostBorn, hostThread, anchor, anchorThread, anchorBorn) ||
            target.CurrentName != name || (target.CurrentAutomationId ?? "") != automationId ||
            (target.CurrentClassName ?? "") != className || target.CurrentIsPassword != 0 ||
            target.CurrentIsOffscreen != 0 || target.CurrentIsEnabled == 0)
            throw new InvalidOperationException("Background button changed or unavailable");

        var invoke = target.GetCurrentPattern(InvokePattern) as IUIAutomationInvokePattern;
        if (invoke == null) throw new InvalidOperationException("Missing UIA Invoke pattern");
        if (!SameBranch(client, root, target, rootPid, elementPid, host, hostBorn, hostThread, anchor, anchorThread, anchorBorn))
            throw new InvalidOperationException("Background UIA ownership changed");
        invoke.Invoke();
        GC.KeepAlive(client);
    }
}
