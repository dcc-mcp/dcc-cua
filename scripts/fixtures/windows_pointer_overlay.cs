// Local test fixture for Windows point delivery. It never sends input.
// Compile as a WinExe. Compile a second copy named DccPointerPatch.exe with
// /define:PATCH for a cross-application overlay, or launch the target with
// "sibling" to check the separate same-executable redacted-capture contract.
// Launch via DCC-CUA. Only the button marked Target increments the counter.
// A separate process owns the patch. All modes cover the same
// coordinates and neither takes focus. The patch exits with its parent.
using System;
using System.Diagnostics;
using System.Drawing;
using System.Runtime.InteropServices;
using System.Windows.Forms;

internal static class OverlayFixture
{
    [DllImport("user32.dll")]
    private static extern bool SetProcessDPIAware();

    private sealed class Patch : Form
    {
        internal bool PassThrough;
        protected override bool ShowWithoutActivation { get { return true; } }
        protected override CreateParams CreateParams
        {
            get {
                var cp = base.CreateParams;
                const int noActivate = 0x08000000, layered = 0x80000, transparent = 0x20;
                cp.ExStyle |= layered | noActivate | (PassThrough ? transparent : 0);
                return cp;
            }
        }
    }

    [STAThread]
    private static void Main(string[] args)
    {
        SetProcessDPIAware();
        Application.EnableVisualStyles();
#if PATCH
        if (args.Length != 5) return;
#endif
        if (args.Length == 5) {
            var parent = Process.GetProcessById(int.Parse(args[0]));
            var stop = System.Threading.EventWaitHandle.OpenExisting(args[4]);
            var patch = new Patch {
                PassThrough = args[1] == "pass" || args[1] == "tinted",
                FormBorderStyle = FormBorderStyle.None, StartPosition = FormStartPosition.Manual,
                Location = new Point(int.Parse(args[2]), int.Parse(args[3])),
                Size = new Size(226, 90), ShowInTaskbar = false, TopMost = true,
                BackColor = Color.FromArgb(33, 90, 196), Opacity = args[1] == "pass" ? 0.0 : 0.22,
                Text = "DCC-CUA test patch"
            };
            var watch = new Timer { Interval = 100 };
            var until = DateTime.UtcNow.AddMinutes(4);
            watch.Tick += delegate {
                if (stop.WaitOne(0) || parent.HasExited || DateTime.UtcNow > until) patch.Close();
            };
            watch.Start();
            Application.Run(patch);
            stop.Dispose();
            return;
        }
        var target = new Form {
            Text = "DCC-CUA pointer route test", StartPosition = FormStartPosition.Manual,
            Location = new Point(215, 155), ClientSize = new Size(620, 260),
            Font = new Font("Segoe UI", 12), FormBorderStyle = FormBorderStyle.FixedDialog,
            AutoScaleMode = AutoScaleMode.None, MaximizeBox = false
        };
        int clicks = 0;
        var counter = new Label { Text = "Target clicks   0", AutoSize = true, Location = new Point(32, 24) };
        var mode = new Label { Text = "No overlay", AutoSize = true, Location = new Point(32, 195) };
        var button = new Button { Text = "Target", Bounds = new Rectangle(32, 81, 226, 90) };
        button.Click += delegate { counter.Text = "Target clicks   " + (++clicks); };
        target.Controls.AddRange(new Control[] { counter, button, mode });
        Process layer = null;
        var name = "DccCuaFixture-" + Guid.NewGuid().ToString("N");
        var stopPatch = new System.Threading.EventWaitHandle(false, System.Threading.EventResetMode.ManualReset, name);
        Action clear = delegate {
            if (layer != null && !layer.HasExited) {
                stopPatch.Set();
                if (!layer.WaitForExit(3000)) throw new TimeoutException("Patch did not close");
                stopPatch.Reset();
            }
            if (layer != null) layer.Dispose();
            layer = null;
        };
        foreach (string value in new [] { "pass", "block", "finish" }) {
            var b = new Button {
                Text = value == "pass" ? "Pass through" : value == "block" ? "Interactive" : "Finish",
                Bounds = new Rectangle(316, 24 + (target.Controls.Count-3)*78, 272, 60)
            };
            b.Click += delegate {
                clear();
                if (value=="finish") {target.Close(); return;}
                var point = target.PointToScreen(button.Location);
                var patchProgram = Array.IndexOf(args, "sibling") >= 0
                    ? Application.ExecutablePath
                    : System.IO.Path.Combine(Application.StartupPath, "DccPointerPatch.exe");
                var kind = value == "pass" && Array.IndexOf(args, "tinted") >= 0 ? "tinted" : value;
                layer = Process.Start(patchProgram,
                    string.Format("{0} {1} {2} {3} {4}", Process.GetCurrentProcess().Id, kind, point.X, point.Y, name));
                mode.Text = kind == "pass" ? "Transparent" : kind == "tinted" ? "Tinted" : "Interactive";
            };
            target.Controls.Add(b);
        }
        target.FormClosed += delegate { clear(); stopPatch.Dispose(); };
        var lifetime = new Timer { Interval = 900000 };
        lifetime.Tick += delegate { target.Close(); };
        lifetime.Start();
        Application.Run(target);
    }
}
