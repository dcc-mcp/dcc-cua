// Opt-in, single-HWND OLE file drag fixture. No input generation or clipboard access.
// Light colors from dcc-mcp/artwork 29a830a3b32e3745afbcadd706adbb9e85d6ba18
// studio/ui/tokens.css SHA-256 e7608365c29d3410247bbb59c4cf671ce18bda3542c6b9a8ecee434884bc0649
using System;
using System.Diagnostics;
using System.Drawing;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Text;
using System.Windows.Forms;

internal static class FileDragFixture
{
    [STAThread]
    private static int Main(string[] args)
    {
        if (args.Length != 1 || (args[0] != "--show" && args[0] != "--self-test"))
            return 2;

        string run = Guid.NewGuid().ToString("N");
        string path = Path.Combine(AppDomain.CurrentDomain.BaseDirectory, "drag-" + run + ".txt");
        byte[] expected = Encoding.ASCII.GetBytes("Disposable drag sample " + run);
        using (var sample = new FileStream(path, FileMode.CreateNew, FileAccess.ReadWrite,
                                         FileShare.Read, 4096, FileOptions.DeleteOnClose))
        {
            sample.Write(expected, 0, expected.Length);
            sample.Flush();
            if (args[0] == "--self-test")
            {
                // Pure payload checks. Do not create a window or enter the OLE drag loop.
                if (!Matches(new[] { path }, path, expected)
                    || Matches(null, path, expected)
                    || Matches(new string[0], path, expected)
                    || Matches(new[] { path, path }, path, expected)
                    || Matches(new[] { path + ".other" }, path, expected)
                    || Matches(new[] { path }, path, new byte[expected.Length])
                    || Matches(new[] { path }, path, expected.Take(expected.Length - 1).ToArray()))
                    return 1;
                Console.WriteLine("Payload checks passed. No desktop drag attempted.");
                return 0;
            }
            using (var window = new DragWindow(path, expected, run))
            {
                Application.Run(window);
                return window.Verified ? 0 : 1;
            }
        }
    }

    internal static bool Matches(string[] files, string path, byte[] expected)
    {
        // Never open a path supplied by an outside drag. The fixture keeps the
        // original file open without write/delete sharing for its entire life.
        if (files == null || files.Length != 1 || files[0] != path)
            return false;
        using (var input = new FileStream(path, FileMode.Open, FileAccess.Read,
                                          FileShare.ReadWrite | FileShare.Delete))
        using (var reader = new BinaryReader(input))
            return reader.ReadBytes(expected.Length + 1).SequenceEqual(expected);
    }
}

internal sealed class DragWindow : Form
{
    [DllImport("user32.dll")] private static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] private static extern IntPtr WindowFromPoint(Point point);

    private readonly string path;
    private readonly byte[] expected;
    private readonly string run;
    private Rectangle threshold;
    private bool attempted, dragging, entered, over, received, cancelled;
    internal bool Verified { get; private set; }

    internal DragWindow(string path, byte[] expected, string run)
    {
        this.path = path;
        this.expected = expected;
        this.run = run;
        Text = "File drag fixture " + run.Substring(0, 8);
        ClientSize = new Size(560, 224);
        FormBorderStyle = FormBorderStyle.FixedSingle;
        MaximizeBox = false;
        DoubleBuffered = true;
        AllowDrop = true;
        BackColor = ColorTranslator.FromHtml("#F1F5F9");
        ForeColor = ColorTranslator.FromHtml("#102544");
        Shown += delegate {
            Console.WriteLine("run={0} pid={1} hwnd={2}", run,
                              Process.GetCurrentProcess().Id, Handle.ToInt64());
        };
    }

    // Painted regions keep the source, path and receiver on one native surface.
    private Rectangle RegionFor(bool source)
    {
        int w = ClientSize.Width, h = ClientSize.Height;
        return new Rectangle(source ? w / 14 : w * 4 / 7, h / 7, w * 5 / 14, h / 2);
    }

    protected override void OnPaint(PaintEventArgs e)
    {
        base.OnPaint(e);
        var center = TextFormatFlags.HorizontalCenter | TextFormatFlags.VerticalCenter;
        foreach (bool source in new[] { true, false })
        {
            var box = RegionFor(source);
            e.Graphics.FillRectangle(Brushes.White, box);
            using (var pen = new Pen(ColorTranslator.FromHtml(source ? "#1559BC" : "#04725B"), 2))
                e.Graphics.DrawRectangle(pen, box);
            TextRenderer.DrawText(e.Graphics, source ? "Drag sample" : "Drop here", Font, box, ForeColor, center);
        }
        string status = Verified ? "Verified one file" : dragging ? "Dragging sample" :
                        attempted ? "Unverified" : "Ready";
        TextRenderer.DrawText(e.Graphics, status, Font,
            new Rectangle(0, ClientSize.Height * 2 / 3, ClientSize.Width, ClientSize.Height / 3),
            ForeColor, center);
    }

    private bool OwnsPoint(Point screen)
    {
        return !IsDisposed && IsHandleCreated && GetForegroundWindow() == Handle
            && WindowFromPoint(screen) == Handle && ClientRectangle.Contains(PointToClient(screen));
    }

    protected override void OnMouseDown(MouseEventArgs e)
    {
        base.OnMouseDown(e);
        threshold = Rectangle.Empty;
        if (attempted || e.Button != MouseButtons.Left || !RegionFor(true).Contains(e.Location)
            || !OwnsPoint(PointToScreen(e.Location))) return;
        Size size = SystemInformation.DragSize;
        threshold = new Rectangle(e.X - size.Width / 2, e.Y - size.Height / 2, size.Width, size.Height);
    }

    protected override void OnMouseUp(MouseEventArgs e)
    {
        threshold = Rectangle.Empty;
        base.OnMouseUp(e);
    }

    protected override void OnDeactivate(EventArgs e)
    {
        threshold = Rectangle.Empty;
        if (dragging) cancelled = true;
        base.OnDeactivate(e);
    }

    protected override void OnMouseMove(MouseEventArgs e)
    {
        base.OnMouseMove(e);
        if (attempted || threshold.IsEmpty || threshold.Contains(e.Location)) return;
        threshold = Rectangle.Empty;
        if (e.Button != MouseButtons.Left || !RegionFor(true).Contains(e.Location)
            || !OwnsPoint(Cursor.Position)) return;
        var payload = new DataObject();
        payload.SetData(DataFormats.FileDrop, false, new[] { path });
        attempted = dragging = true;
        Invalidate();
        try
        {
            var effect = DoDragDrop(payload, DragDropEffects.Copy);
            Verified = !cancelled && received && effect == DragDropEffects.Copy;
            Console.WriteLine("run={0} enter={1} over={2} received={3} effect={4} verified={5}",
                              run, entered, over, received, effect, Verified);
        }
        finally
        {
            dragging = false;
            Invalidate();
        }
    }

    protected override void OnQueryContinueDrag(QueryContinueDragEventArgs e)
    {
        base.OnQueryContinueDrag(e);
        // Accept only the left button or its release. Cancel on any other chord.
        if (e.EscapePressed || (e.KeyState & ~1) != 0 || !OwnsPoint(Cursor.Position)
            || e.Action == DragAction.Cancel)
            cancelled = true;
        if (cancelled) e.Action = DragAction.Cancel;
    }

    protected override void OnDragEnter(DragEventArgs e)
    {
        e.Effect = DragDropEffects.None;
        if (dragging && !cancelled && OwnsPoint(new Point(e.X, e.Y))
            && e.Data.GetDataPresent(DataFormats.FileDrop, false))
            entered = true;
    }

    private bool InsideReceiver(DragEventArgs e)
    {
        var screen = new Point(e.X, e.Y);
        return dragging && entered && !cancelled && !received && OwnsPoint(screen)
            && RegionFor(false).Contains(PointToClient(screen))
            && (e.AllowedEffect & DragDropEffects.Copy) != 0;
    }

    protected override void OnDragOver(DragEventArgs e)
    {
        over = InsideReceiver(e);
        e.Effect = over ? DragDropEffects.Copy : DragDropEffects.None;
    }

    protected override void OnDragLeave(EventArgs e)
    {
        if (dragging) cancelled = true;
    }

    protected override void OnDragDrop(DragEventArgs e)
    {
        e.Effect = DragDropEffects.None;
        if (!over || !InsideReceiver(e)) return;
        var files = e.Data.GetData(DataFormats.FileDrop, false) as string[];
        if (!FileDragFixture.Matches(files, path, expected)) return;
        received = true;
        e.Effect = DragDropEffects.Copy;
    }
}
