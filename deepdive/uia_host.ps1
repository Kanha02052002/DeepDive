# Long-running helper: one JSON request per stdin line, one JSON reply per stdout line.
# Uses only what ships with Windows (.NET UI Automation), so nothing needs installing.
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = New-Object System.Text.UTF8Encoding($false)
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, UIAutomationClientsideProviders, System.Windows.Forms
Add-Type -ReferencedAssemblies UIAutomationClient, UIAutomationTypes, WindowsBase @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;
public class WinInfo { public long hwnd; public long owner; public int pid; public string title; public string cls; }
public static class Win {
  delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc p, IntPtr l);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out int pid);
  [DllImport("user32.dll")] static extern IntPtr GetWindow(IntPtr h, uint cmd);
  [DllImport("dwmapi.dll")] static extern int DwmGetWindowAttribute(IntPtr h, int a, out int v, int size);
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  // BM_CLICK, only for a control that is itself a classic button window. Posted, so a dialog it opens cannot block us.
  public static bool ClickClassicButton(long h) {
    if (h == 0) return false;
    var c = new StringBuilder(200); GetClassName(new IntPtr(h), c, 200);
    string n = c.ToString().ToUpperInvariant();
    if (n != "BUTTON" && !n.StartsWith("WINDOWSFORMS10.BUTTON.")) return false;
    return PostMessage(new IntPtr(h), 0xF5, IntPtr.Zero, IntPtr.Zero);
  }
  [DllImport("user32.dll")] static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] static extern void mouse_event(uint f, int dx, int dy, int data, UIntPtr e);
  public static void Init() { SetProcessDPIAware(); }
  // Must stay a real stack frame (no inlining or tail call): .NET looks up its caller's assembly.
  [System.Runtime.CompilerServices.MethodImpl(System.Runtime.CompilerServices.MethodImplOptions.NoInlining |
    System.Runtime.CompilerServices.MethodImplOptions.NoOptimization)]
  public static bool LoadClassicControls(string assembly) {
    System.Windows.Automation.ClientSettings.RegisterClientSideProviderAssembly(new System.Reflection.AssemblyName(assembly));
    return true;
  }
  public static void Click(int x, int y) { SetCursorPos(x, y); mouse_event(2,0,0,0,UIntPtr.Zero); mouse_event(4,0,0,0,UIntPtr.Zero); }
  public static void ClickWith(int x, int y, bool right, int count) {
    SetCursorPos(x, y);
    for (int i = 0; i < count; i++) { mouse_event(right ? 8u : 2u,0,0,0,UIntPtr.Zero); mouse_event(right ? 16u : 4u,0,0,0,UIntPtr.Zero); }
  }
  public static void Wheel(int x, int y, int notches) { SetCursorPos(x, y); mouse_event(0x800,0,0,notches*120,UIntPtr.Zero); }
  // Front-to-back order.
  public static List<WinInfo> List() {
    var r = new List<WinInfo>();
    EnumWindows(delegate(IntPtr h, IntPtr l) {
      int cloaked = 0; DwmGetWindowAttribute(h, 14, out cloaked, 4);
      if (!IsWindowVisible(h) || cloaked != 0) return true;
      var t = new StringBuilder(300); GetWindowText(h, t, 300);
      var c = new StringBuilder(200); GetClassName(h, c, 200);
      int pid; GetWindowThreadProcessId(h, out pid);
      r.Add(new WinInfo { hwnd=h.ToInt64(), owner=GetWindow(h,4).ToInt64(), pid=pid, title=t.ToString(), cls=c.ToString() });
      return true;
    }, IntPtr.Zero);
    return r;
  }
}
'@
[Win]::Init()
# Without this, classic Win32 and WinForms controls all come back as "Pane".
# .NET looks at its calling assembly here, so the call fails when made from a script.
[void][Win]::LoadClassicControls([System.Windows.Automation.AutomationElement].Assembly.FullName.Replace(
    'UIAutomationClient,', 'UIAutomationClientsideProviders,'))

$AE = [System.Windows.Automation.AutomationElement]
$CT = [System.Windows.Automation.ControlType]
$roles = @{}
foreach ($p in @(('Button','button'),('SplitButton','button'),('CheckBox','checkbox'),('RadioButton','radio'),
    ('ComboBox','combobox'),('Edit','field'),('Document','document'),('Hyperlink','link'),('ListItem','item'),
    ('DataItem','item'),('MenuItem','menuitem'),('TabItem','tab'),('TreeItem','item'))) {
  $roles[$CT::($p[0]).Id] = $p[1]
}
$cache = New-Object System.Windows.Automation.CacheRequest
foreach ($p in $AE::NameProperty, $AE::ControlTypeProperty, $AE::BoundingRectangleProperty, $AE::IsPasswordProperty,
    $AE::AutomationIdProperty, $AE::HelpTextProperty, $AE::HasKeyboardFocusProperty) { $cache.Add($p) }
$usable = New-Object System.Windows.Automation.AndCondition(
  (New-Object System.Windows.Automation.PropertyCondition($AE::IsOffscreenProperty, $false)),
  (New-Object System.Windows.Automation.PropertyCondition($AE::IsEnabledProperty, $true)))
$store = @{}

function Get-Pattern($el, $pattern) {
  $out = $null
  if ($el.TryGetCurrentPattern($pattern, [ref]$out)) { return $out }
  return $null
}

function Get-TopWindows {
  foreach ($w in [Win]::List()) {
    if (-not $w.title -or $w.cls -in 'Progman', 'Shell_TrayWnd') { continue }
    $name = try { (Get-Process -Id $w.pid -ErrorAction Stop).ProcessName } catch { '' }
    @{ hwnd = $w.hwnd; owner = $w.owner; pid = $w.pid; title = $w.title; cls = $w.cls; app = $name }
  }
}

function Get-Snapshot($hwnd) {
  $all = [Win]::List()
  $main = $all | Where-Object { $_.hwnd -eq $hwnd } | Select-Object -First 1
  if (-not $main) { throw 'window_gone' }
  # Dialogs and open menus belong on top of the list: they cover the window.
  $handles = @($all | Where-Object { $_.owner -eq $hwnd -or ($_.pid -eq $main.pid -and $_.cls -eq '#32768') } |
      ForEach-Object { $_.hwnd }) + $hwnd
  $script:store = @{}
  $items = New-Object System.Collections.ArrayList
  foreach ($h in $handles) {
    $scope = $cache.Activate()
    try { $found = $AE::FromHandle([IntPtr]$h).FindAll([System.Windows.Automation.TreeScope]::Descendants, $usable) }
    finally { $scope.Dispose() }
    foreach ($el in $found) {
      if ($items.Count -ge 400) { break }
      $c = $el.Cached
      $role = $roles[$c.ControlType.Id]
      $r = $c.BoundingRectangle
      if (-not $role -or $r.IsEmpty -or $r.Width -lt 2 -or $r.Height -lt 2) { continue }
      $value = ''
      $filled = $false
      if (-not $c.IsPassword -and $role -eq 'document') {
        # One character is enough to know there is text; the text itself is not read.
        $t = Get-Pattern $el ([System.Windows.Automation.TextPattern]::Pattern)
        if ($t) { $filled = $t.DocumentRange.GetText(1).Trim("`r", "`n").Length -gt 0 }
      }
      if (-not $c.IsPassword -and $role -in 'field', 'combobox') {
        $v = Get-Pattern $el ([System.Windows.Automation.ValuePattern]::Pattern)
        if ($v) { $value = [string]$v.Current.Value; $filled = $role -eq 'field' -and $value.Length -gt 0; if ($value.Length -gt 80) { $value = $value.Substring(0, 80) } }
      }
      $state = ''
      if ($role -eq 'checkbox') {
        $t = Get-Pattern $el ([System.Windows.Automation.TogglePattern]::Pattern)
        if ($t) { $state = [string]$t.Current.ToggleState }
      }
      $id = $items.Count + 1
      $script:store[$id] = $el
      [void]$items.Add(@{ id = $id; role = $role; name = [string]$c.Name; autoid = [string]$c.AutomationId
          help = [string]$c.HelpText; value = $value; state = $state; password = [bool]$c.IsPassword; filled = $filled
          focused = [bool]$c.HasKeyboardFocus; dialog = ($h -ne $hwnd)
          rect = @([int]$r.X, [int]$r.Y, [int]$r.Width, [int]$r.Height) })
    }
  }
  return @{ title = $main.title; elements = $items.ToArray() }
}

function Get-LiveElement($req) {
  $el = $store[[int]$req.id]
  if (-not $el) { throw 'stale_target' }
  # PowerShell turns a dead control's properties into nulls instead of errors.
  try { $cur = $el.Current; $name = [string]$cur.Name; $type = $cur.ControlType } catch { throw 'stale_target' }
  if ($null -eq $type) { throw 'stale_target' }
  $role = $roles[$type.Id]
  # The screen may have moved on since the model chose; never act on something else.
  if ($name -ne [string]$req.name -or $role -ne [string]$req.role) { throw 'stale_target' }
  return $el
}

function Assert-Front($hwnd) {
  if ([Win]::GetForegroundWindow().ToInt64() -eq $hwnd) { return }
  [void][Win]::SetForegroundWindow([IntPtr]$hwnd)
  Start-Sleep -Milliseconds 150
  if ([Win]::GetForegroundWindow().ToInt64() -ne $hwnd) { throw 'not_in_front' }
}

function Invoke-Press($req) {
  $el = Get-LiveElement $req
  # .NET presses classic buttons by registering a global hot key, which fails when another program has it.
  if ([Win]::ClickClassicButton($el.Current.NativeWindowHandle)) { return 'message' }
  $p = Get-Pattern $el ([System.Windows.Automation.InvokePattern]::Pattern)
  if ($p) { $p.Invoke(); return 'invoke' }
  $p = Get-Pattern $el ([System.Windows.Automation.TogglePattern]::Pattern)
  if ($p) { $p.Toggle(); return 'toggle' }
  $p = Get-Pattern $el ([System.Windows.Automation.SelectionItemPattern]::Pattern)
  if ($p) { $p.Select(); return 'select' }
  $p = Get-Pattern $el ([System.Windows.Automation.ExpandCollapsePattern]::Pattern)
  if ($p) { if ([string]$p.Current.ExpandCollapseState -eq 'Expanded') { $p.Collapse() } else { $p.Expand() }; return 'expand' }
  if ($el.Current.ControlType -eq $CT::Edit -or $el.Current.ControlType -eq $CT::Document) { $el.SetFocus(); return 'focus' }
  Assert-Front $req.hwnd
  $r = $el.Current.BoundingRectangle
  [Win]::Click([int]($r.X + $r.Width / 2), [int]($r.Y + $r.Height / 2))
  return 'click'
}

function Invoke-Type($req) {
  $el = Get-LiveElement $req
  if ($el.Current.IsPassword) { throw 'password_field' }
  $p = Get-Pattern $el ([System.Windows.Automation.ValuePattern]::Pattern)
  if ($p -and -not $p.Current.IsReadOnly) { $p.SetValue([string]$p.Current.Value + [string]$req.text); return 'value' }
  Assert-Front $req.hwnd
  $el.SetFocus()
  [System.Windows.Forms.SendKeys]::SendWait(([string]$req.text -replace '([+^%~(){}\[\]])', '{$1}'))
  return 'keys'
}

while ($null -ne ($line = [Console]::In.ReadLine())) {
  if (-not $line.Trim()) { continue }
  $reply = @{ ok = $true }
  try {
    $req = $line | ConvertFrom-Json
    $reply.n = $req.n
    switch ($req.op) {
      'ping' { }
      'front' { $reply.hwnd = [Win]::GetForegroundWindow().ToInt64() }
      'windows' { $reply.windows = @(Get-TopWindows) }
      'snapshot' { $s = Get-Snapshot $req.hwnd; $reply.title = $s.title; $reply.elements = $s.elements }
      'press' { $reply.via = Invoke-Press $req }
      'type' { $reply.via = Invoke-Type $req }
      'click' {
        $el = Get-LiveElement $req
        Assert-Front $req.hwnd
        $r = $el.Current.BoundingRectangle
        [Win]::ClickWith([int]($r.X + $r.Width / 2), [int]($r.Y + $r.Height / 2), [bool]$req.right, [int]$req.count)
      }
      'activate' { Assert-Front $req.hwnd }
      'keys' { Assert-Front $req.hwnd; [System.Windows.Forms.SendKeys]::SendWait([string]$req.keys) }
      'scroll' {
        Assert-Front $req.hwnd
        $r = $AE::FromHandle([IntPtr]$req.hwnd).Current.BoundingRectangle
        [Win]::Wheel([int]($r.X + $r.Width / 2), [int]($r.Y + $r.Height / 2), [int]$req.notches)
      }
      'apps' { $reply.apps = @(Get-StartApps | ForEach-Object { @{ name = $_.Name; id = $_.AppID } }) }
      'launch' { Start-Process explorer.exe ('shell:AppsFolder\' + $req.id) }
      default { throw "unknown op: $($req.op)" }
    }
  } catch { $reply.ok = $false; $reply.error = [string]$_.Exception.Message }
  [Console]::Out.WriteLine(($reply | ConvertTo-Json -Depth 5 -Compress))
  [Console]::Out.Flush()
}
