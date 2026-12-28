# Draws a frame around a control for a moment. Clicks pass through it and it never takes focus.
# In: one JSON line {rect: [x, y, w, h], label, seconds}
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
Add-Type -ReferencedAssemblies System.Windows.Forms, System.Drawing @'
using System.Drawing; using System.Windows.Forms; using System.Runtime.InteropServices;
public class Pointer : Form {
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  public Rectangle Target; public string Label;
  protected override bool ShowWithoutActivation { get { return true; } }
  // Layered, transparent to clicks, no taskbar button, never activated, always on top.
  protected override CreateParams CreateParams { get { var p = base.CreateParams; p.ExStyle |= 0x80000 | 0x20 | 0x80 | 0x8000000 | 0x8; return p; } }
  protected override void OnPaint(PaintEventArgs e) {
    using (var pen = new Pen(Color.OrangeRed, 4)) e.Graphics.DrawRectangle(pen, 4, 4, Target.Width + 8, Target.Height + 8);
    using (var f = new Font("Segoe UI", 11, FontStyle.Bold)) {
      var s = e.Graphics.MeasureString(Label, f);
      e.Graphics.FillRectangle(Brushes.OrangeRed, 2, Target.Height + 18, s.Width + 8, s.Height + 4);
      e.Graphics.DrawString(Label, f, Brushes.White, 6, Target.Height + 20);
    }
  }
}
'@
[void][Pointer]::SetProcessDPIAware()
$q = [Console]::In.ReadLine() | ConvertFrom-Json
$f = New-Object Pointer
$f.Target = New-Object Drawing.Rectangle ([int]$q.rect[0]), ([int]$q.rect[1]), ([int]$q.rect[2]), ([int]$q.rect[3])
$f.Label = [string]$q.label
$f.FormBorderStyle = 'None'; $f.StartPosition = 'Manual'; $f.BackColor = 'Magenta'; $f.TransparencyKey = 'Magenta'
$f.Location = New-Object Drawing.Point ($f.Target.X - 8), ($f.Target.Y - 8)
$f.Size = New-Object Drawing.Size ([Math]::Max($f.Target.Width + 20, 420)), ($f.Target.Height + 52)
$t = New-Object Windows.Forms.Timer
$t.Interval = [int](1000 * $q.seconds)
$t.Add_Tick({ $f.Close() })
$t.Start()
[Windows.Forms.Application]::Run($f)
