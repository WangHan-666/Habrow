# Uses downloads, tab actions, zoom, history and DNS the way a person would.
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing, System.Windows.Forms
Add-Type 'using System; using System.Text; using System.Runtime.InteropServices;
public static class U {
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowEx(IntPtr p, IntPtr a, string c, string t);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr SendMessage(IntPtr h, uint m, IntPtr w, StringBuilder s);
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int c);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint id);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, int x, int y, int d, IntPtr e);
  [DllImport("user32.dll")] public static extern void keybd_event(byte k, byte s, uint f, IntPtr e);
}'
New-Item -ItemType Directory -Force screenshots | Out-Null
$failures = @()
function Check($ok, $what) {
    Write-Output "FEATURE $(if ($ok) { 'ok  ' } else { 'FAIL' }) $what"
    if (-not $ok) { $script:failures += $what }
}
function Buttons($parent) {
    $h = [IntPtr]::Zero
    while (($h = [U]::FindWindowEx($parent, $h, 'Button', [NullString]::Value)) -ne [IntPtr]::Zero) {
        $s = New-Object System.Text.StringBuilder 300
        [U]::GetWindowText($h, $s, 300) | Out-Null
        [pscustomobject]@{ Handle = $h; Text = $s.ToString(); Visible = [U]::IsWindowVisible($h) }
    }
}
function Named($pattern) { @(Buttons $script:window | Where-Object { $_.Text -like $pattern -and $_.Visible }) }
function Menu { [U]::FindWindowEx([IntPtr]::Zero, [IntPtr]::Zero, 'HabrowMenu', [NullString]::Value) }
function Press($handle) { [U]::PostMessage($handle, 0xF5, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null; Start-Sleep -Seconds 2 }
function Choose($label) {
    $item = @(Buttons (Menu) | Where-Object Text -eq $label)
    if (-not $item) { Check $false "menu entry '$label' exists"; return }
    Press $item[0].Handle
}
function RightClick($handle) {
    [U]::PostMessage($script:window, 0x7B, $handle, [IntPtr](-1)) | Out-Null
    Start-Sleep -Seconds 2
}
function Keys($keys) { [U]::SetForegroundWindow($script:window) | Out-Null; [System.Windows.Forms.SendKeys]::SendWait($keys); Start-Sleep -Seconds 3 }
function Capture($name) {
    $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
    $bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
    [System.Drawing.Graphics]::FromImage($bmp).CopyFromScreen(0, 0, 0, 0, $bmp.Size)
    $bmp.Save("screenshots/$name.png")
}
function Start-Browser($url) {
    $script:p = Start-Process 'target/release/habrow.exe' -ArgumentList $url -PassThru
    Start-Sleep -Seconds 10
    $script:p.Refresh()
    $script:window = $script:p.MainWindowHandle
    [U]::ShowWindow($script:window, 3) | Out-Null
    [U]::SetForegroundWindow($script:window) | Out-Null
    Start-Sleep -Seconds 2
}

$site = Join-Path $env:RUNNER_TEMP 'site'
New-Item -ItemType Directory -Force $site | Out-Null
Set-Content "$site/page.html" '<title>Test page</title><link rel="icon" href="icon.png"><h1>Zoom me</h1>'
$icon = New-Object System.Drawing.Bitmap 32, 32
[System.Drawing.Graphics]::FromImage($icon).Clear([System.Drawing.Color]::OrangeRed)
$icon.Save("$site/icon.png")
# The policy forbids styles from the page, which the hiding rules must get past.
Set-Content "$site/cosmetic.html" @'
<meta http-equiv="Content-Security-Policy" content="style-src 'none'">
<div class="habrow-test-ad">generic ad</div><div class="habrow-site-box">site ad</div><div class="keep">text</div>
<script>setTimeout(() => {
  const v = s => getComputedStyle(document.querySelector(s)).display === 'none' ? 'hidden' : 'shown'
  document.title = [v('.habrow-test-ad'), v('.habrow-site-box'), v('.keep')].join(' ')
}, 3000)</script>
'@
$visit = "<script>const s = localStorage.getItem('v') ? 'seen' : 'fresh'; localStorage.setItem('v', '1'); document.title = s + ' visit'</script>"
Set-Content "$site/visit.html" $visit
Set-Content "$site/secret.html" '<title>Secret page</title>'
foreach ($name in 'habrow-data.bin', 'habrow-setup.exe') {
    [IO.File]::WriteAllBytes("$site/$name", (New-Object byte[] 3000000))
}
$server = Start-Process python -ArgumentList '-m', 'http.server', '8765', '--bind', '127.0.0.1', '--directory', $site -PassThru
$env:HABROW_DATA_DIR = Join-Path $env:RUNNER_TEMP 'habrow-features'
$downloads = Join-Path $env:USERPROFILE 'Downloads'
# Small lists of our own, fresh enough that nothing is downloaded over them.
New-Item -ItemType Directory -Force "$env:HABROW_DATA_DIR/filters" | Out-Null
Set-Content "$env:HABROW_DATA_DIR/filters/easylist.txt" "[Adblock Plus 2.0]`n##.habrow-test-ad`n127.0.0.1##.habrow-site-box"
Set-Content "$env:HABROW_DATA_DIR/filters/easyprivacy.txt" '[Adblock Plus 2.0]'
Start-Browser 'http://127.0.0.1:8765/page.html'

function TextOf($edit) {
    $s = New-Object System.Text.StringBuilder 2000
    [U]::SendMessage($edit, 0x0D, [IntPtr]2000, $s) | Out-Null
    $s.ToString()
}
function Click($x, $y) {
    [U]::SetCursorPos($x, $y) | Out-Null
    [U]::mouse_event(2, 0, 0, 0, [IntPtr]::Zero); [U]::mouse_event(4, 0, 0, 0, [IntPtr]::Zero)
    Start-Sleep -Seconds 2
}
$address = [U]::FindWindowEx($window, [IntPtr]::Zero, 'Edit', [NullString]::Value)
$search = [U]::FindWindowEx($window, $address, 'Edit', [NullString]::Value)
$url = TextOf $address
function Center($handle) {
    $r = New-Object U+RECT
    [U]::GetWindowRect($handle, [ref]$r) | Out-Null
    @([int](($r.Left + $r.Right) / 2), [int](($r.Top + $r.Bottom) / 2))
}
function MiddleClick($handle) {
    $at = Center $handle
    [U]::SetCursorPos($at[0], $at[1]) | Out-Null
    [U]::mouse_event(0x20, 0, 0, 0, [IntPtr]::Zero); [U]::mouse_event(0x40, 0, 0, 0, [IntPtr]::Zero)
    Start-Sleep -Seconds 2
}
function TooltipShown {
    $h = [IntPtr]::Zero
    while (($h = [U]::FindWindowEx([IntPtr]::Zero, $h, 'tooltips_class32', [NullString]::Value)) -ne [IntPtr]::Zero) {
        $id = [uint32]0
        [U]::GetWindowThreadProcessId($h, [ref]$id) | Out-Null
        if ($id -eq $script:p.Id -and [U]::IsWindowVisible($h)) { return $true }
    }
    $false
}
function EditMenu($label) {
    [U]::PostMessage($script:address, 0x7B, $script:address, [IntPtr](-1)) | Out-Null
    Start-Sleep -Seconds 2
    if ($label) { Choose $label }
}
EditMenu
Check (@(Buttons (Menu) | Where-Object Text -eq 'Paste').Count -eq 1) 'text box has our own menu'
Capture 'edit-menu'
Keys '{ESC}'
EditMenu 'Select all'
EditMenu 'Cut'
Check ((TextOf $address) -eq '') "menu Cut empties the box ($(TextOf $address))"
EditMenu 'Paste'
Check ((TextOf $address) -eq $url) "menu Paste brings it back ($(TextOf $address))"

Keys '^l'
Keys 'half typed'
Click 500 400
Check ((TextOf $address) -eq $url) "click on the page cancels typing ($(TextOf $address))"

$at = Center $address
Click $at[0] $at[1]
Keys 'x'
Check ((TextOf $address) -eq 'x') "first click selects the whole address ($(TextOf $address))"
Keys '{ESC}'

$at = Center (Named 'Reload')[0].Handle
[U]::SetCursorPos($at[0] - 2, $at[1]) | Out-Null
[U]::SetCursorPos($at[0], $at[1]) | Out-Null
Start-Sleep -Seconds 2
Check (TooltipShown) 'hovering a button shows a tooltip'
Capture 'tooltip'

Keys '^t'
$r = New-Object U+RECT
[U]::GetWindowRect($search, [ref]$r) | Out-Null
Click ($r.Left + 20) ($r.Top + 8)
Keys 'half typed'
Check ((TextOf $search) -eq 'half typed') 'new tab search box takes typing'
Click 60 600
Check ((TextOf $search) -eq '') "click outside cancels the search ($(TextOf $search))"
Keys 'ignored'
Check ((TextOf $search) -eq '') 'the search box lost the focus'
Capture 'newtab-light'
Keys '^w'

Capture 'tabs'
RightClick (Named 'Test page')[0].Handle
Capture 'tab-menu'
Choose 'Duplicate'
Start-Sleep -Seconds 4
Check ((Named 'Test page').Count -eq 2) 'duplicate tab'
MiddleClick (Named 'Test page')[1].Handle
Check ((Named 'Test page').Count -eq 1) 'middle click closes a tab'
RightClick (Named 'Test page')[0].Handle
Choose 'Duplicate'
Start-Sleep -Seconds 4
$r = New-Object U+RECT
[U]::GetWindowRect((Named 'Test page')[0].Handle, [ref]$r) | Out-Null
[U]::SetCursorPos($r.Left + 60, $r.Top + 12) | Out-Null
[U]::SetCursorPos($r.Left + 62, $r.Top + 14) | Out-Null
Start-Sleep -Seconds 1
Capture 'tab-hover'
RightClick (Named 'Test page')[0].Handle
Choose 'Pin tab'
Check ((Named 'Close tab').Count -eq 1) 'pinned tab has no close button'
MiddleClick (Named 'Test page')[0].Handle
Check ((Named 'Test page').Count -eq 2) 'middle click leaves a pinned tab'
RightClick (Named 'Test page')[0].Handle
Choose 'Mute tab'
RightClick (Named 'Test page')[0].Handle
Check (@(Buttons (Menu) | Where-Object Text -eq 'Unmute tab').Count -eq 1) 'mute tab'
Keys '{ESC}'
Check ((Menu) -eq [IntPtr]::Zero) 'Escape closes the menu'

# Ctrl+scroll over the page.
[U]::SetCursorPos(500, 400) | Out-Null
[U]::mouse_event(2, 0, 0, 0, [IntPtr]::Zero); [U]::mouse_event(4, 0, 0, 0, [IntPtr]::Zero)
Start-Sleep -Seconds 1
[U]::keybd_event(0x11, 0, 0, [IntPtr]::Zero)
[U]::mouse_event(0x800, 0, 0, 120, [IntPtr]::Zero)
Start-Sleep -Milliseconds 500
[U]::mouse_event(0x800, 0, 0, 120, [IntPtr]::Zero)
[U]::keybd_event(0x11, 0, 2, [IntPtr]::Zero)
Start-Sleep -Seconds 2
$chip = Named 'Zoom *Reset'
Check ($chip.Count -eq 1) "Ctrl+scroll zooms ($($chip.Text))"
Capture 'zoom'
if ($chip) { Press $chip[0].Handle; Check ((Named 'Zoom *Reset').Count -eq 0) 'zoom resets' }

Keys '^l'
Keys 'http://127.0.0.1:8765/habrow-data.bin{ENTER}'
Start-Sleep -Seconds 3
Check (Test-Path "$downloads/habrow-data.bin") 'file is downloaded'
Press (Named 'Downloads')[0].Handle
Capture 'download-popup'
Check ((Menu) -ne [IntPtr]::Zero) 'download popup opens'
[U]::ShowWindow($window, 6) | Out-Null
Start-Sleep -Seconds 2
[U]::ShowWindow($window, 3) | Out-Null
Start-Sleep -Seconds 2
Check ((Menu) -eq [IntPtr]::Zero) 'popup is gone after minimize and maximize'
Press (Named 'Downloads')[0].Handle
Choose 'Show all downloads'
Check ((Named 'habrow-data.bin*').Count -eq 1) 'downloads page lists the file'
Capture 'downloads-page'

# A program keeps WebView2's warning panel, which must not survive a minimize.
Keys '^t'
Keys 'http://127.0.0.1:8765/habrow-setup.exe{ENTER}'
Start-Sleep -Seconds 4
Capture 'exe-popup'
[U]::ShowWindow($window, 6) | Out-Null
Start-Sleep -Seconds 2
[U]::ShowWindow($window, 3) | Out-Null
Start-Sleep -Seconds 2
Capture 'exe-after-restore'

Keys '^h'
Check ((Named 'Test page*20??-*').Count -ge 1) 'history lists the visited page'
Capture 'history'
$at = Center $search
Click $at[0] $at[1]
Keys 'zzzz'
Check ((Named 'No matches').Count -eq 1) 'history search with no result says so'
Capture 'history-empty'
Press (Named 'Secure DNS')[0].Handle
Capture 'dns'
Press (Named 'Settings and more')[0].Handle
Capture 'main-menu'
Keys '{ESC}'

function Title($process) { $process.Refresh(); $process.MainWindowTitle }
function Go($url) { Keys '^l'; Keys "$url{ENTER}"; Start-Sleep -Seconds 3 }
Keys '^t'
Go 'http://127.0.0.1:8765/cosmetic.html'
Start-Sleep -Seconds 3
Check ((Title $p) -eq 'hidden hidden shown - Habrow') "ad elements are hidden ($(Title $p))"
Go 'http://127.0.0.1:8765/visit.html'
Go 'http://127.0.0.1:8765/visit.html?again'
Check ((Title $p) -eq 'seen visit - Habrow') "normal window keeps site data ($(Title $p))"

function Open-Private {
    Keys '^+n'
    Start-Sleep -Seconds 10
    $new = Get-Process habrow | Where-Object Id -ne $script:p.Id | Select-Object -First 1
    if ($new) {
        $script:main = $script:window
        $script:window = $new.MainWindowHandle
        [U]::ShowWindow($script:window, 3) | Out-Null
        Start-Sleep -Seconds 2
    }
    $new
}
function Close-Private($process) {
    [U]::PostMessage($script:window, 0x10, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null
    $process.WaitForExit(10000) | Out-Null
    $script:window = $script:main
}
$private = Open-Private
Check ($null -ne $private) 'Ctrl+Shift+N opens a private window'
if ($private) {
    Check ((Title $private) -like '*(Private)') "the window says it is private ($(Title $private))"
    Capture 'private-newtab'
    Go 'http://127.0.0.1:8765/visit.html'
    Check ((Title $private) -eq 'fresh visit - Habrow (Private)') "private window does not see normal site data ($(Title $private))"
    Go 'http://127.0.0.1:8765/secret.html'
    Check ((Title $private) -eq 'Secret page - Habrow (Private)') "private page loads ($(Title $private))"
    Capture 'private-page'
    Close-Private $private
    Start-Sleep -Seconds 3
    $kept = Get-Content "$env:HABROW_DATA_DIR/history.txt" -Raw
    Check ($kept -like '*visit.html*' -and $kept -notlike '*secret.html*') 'private pages are not in the history file'
    $private = Open-Private
    if ($private) {
        Go 'http://127.0.0.1:8765/visit.html'
        Check ((Title $private) -eq 'fresh visit - Habrow (Private)') "site data is gone after the private window closed ($(Title $private))"
        Close-Private $private
    }
}
Stop-Process -Id $p.Id
Stop-Process -Id $server.Id

# DNS: an unreachable secure server must break name lookups, a real one must not.
foreach ($case in @(@('unreachable', 'https://127.0.0.1:1/dns-query'), @('cloudflare', 'https://cloudflare-dns.com/dns-query'))) {
    $env:HABROW_DATA_DIR = Join-Path $env:RUNNER_TEMP "habrow-dns-$($case[0])"
    $env:HABROW_DNS_TEMPLATE = $case[1]
    Start-Browser 'https://example.com'
    Start-Sleep -Seconds 5
    $p.Refresh()
    $loaded = $p.MainWindowTitle -like 'Example Domain*'
    Check ($loaded -eq ($case[0] -eq 'cloudflare')) "DNS $($case[0]): window title '$($p.MainWindowTitle)'"
    Stop-Process -Id $p.Id
    Start-Sleep -Seconds 3
}
Remove-Item Env:HABROW_DNS_TEMPLATE
if ($failures) { Write-Output "FEATURE failures: $($failures -join '; ')" }
