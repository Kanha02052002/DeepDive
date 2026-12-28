# A harmless window for the tests. It changes nothing outside itself and closes after 90 seconds.
param([string]$Title = 'DeepDive test window')
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
$f = New-Object System.Windows.Forms.Form -Property @{ Text = $Title; Width = 420; Height = 330; StartPosition = 'Manual'; Location = '40,40' }
function Add-Control($type, $text, $name, $y) {
  $c = New-Object "System.Windows.Forms.$type" -Property @{ Text = $text; Name = $name; Top = $y; Left = 20; Width = 220 }
  $f.Controls.Add($c); return $c
}
$heading = Add-Control TextBox '' 'title' 15; $heading.AccessibleName = 'Title'
$search = Add-Control TextBox '' 'search' 45; $search.AccessibleName = 'Search'
$pw = Add-Control TextBox '' 'pw' 75; $pw.AccessibleName = 'Secret'; $pw.UseSystemPasswordChar = $true
$dark = Add-Control CheckBox 'Dark theme' 'dark' 105
$save = Add-Control Button 'Save draft' 'save' 135
$del = Add-Control Button 'Delete draft' 'del' 165
$more = Add-Control Button 'Details' 'more' 190
$status = Add-Control Button 'Status: idle' 'status' 215
$more.Add_Click({
  $d = New-Object System.Windows.Forms.Form -Property @{ Text = "$Title details"; Width = 300; Height = 120; StartPosition = 'Manual'; Location = '480,40' }
  $b = New-Object System.Windows.Forms.Button -Property @{ Text = 'Refresh'; Name = 'refresh'; Top = 20; Left = 20; Width = 120 }
  $b.Add_Click({ $status.Text = 'Status: refreshed' })
  $d.Controls.Add($b); $d.Show()
})
$save.Add_Click({ $status.Text = 'Status: saved' })
$del.Add_Click({ $status.Text = 'Status: deleted' })
$timer = New-Object System.Windows.Forms.Timer -Property @{ Interval = 90000 }
$timer.Add_Tick({ $f.Close() }); $timer.Start()
[void]$f.ShowDialog()
