// A background UIA Invoke must not implicitly call SetFocus. Resolve the
// already authorized element under the same root in a private CUIAutomation8
// client and compare the live identity again before its sole mutation.
using System;
using DccUia;

public static class DccCuaBackgroundButton {
    const int RuntimeIdProperty = 30000;
    const int InvokePattern = 10000;
    const int ButtonControlType = 50000;

    public static void Invoke(IntPtr hwnd, int rootPid, int elementPid, int[] id,
                              string name, string automationId, string className) {
        if (hwnd == IntPtr.Zero || rootPid <= 0 || elementPid <= 0 ||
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
            target.CurrentName != name || (target.CurrentAutomationId ?? "") != automationId ||
            (target.CurrentClassName ?? "") != className || target.CurrentIsPassword != 0 ||
            target.CurrentIsOffscreen != 0 || target.CurrentIsEnabled == 0)
            throw new InvalidOperationException("Background button changed or unavailable");

        var invoke = target.GetCurrentPattern(InvokePattern) as IUIAutomationInvokePattern;
        if (invoke == null) throw new InvalidOperationException("Missing UIA Invoke pattern");
        invoke.Invoke();
        GC.KeepAlive(client);
    }
}