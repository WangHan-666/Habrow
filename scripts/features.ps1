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
  [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr a, int x, int y, int w, int h2, uint f);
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
    $options = @{ FilePath = 'target/release/habrow.exe'; PassThru = $true }
    if ($url) { $options.ArgumentList = $url }
    $script:p = Start-Process @options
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
Set-Content "$site/live.html" @'
<div id="box"></div><script>
setTimeout(() => document.getElementById('box').innerHTML = '<div class="habrow-test-ad">late ad</div>', 1500)
setTimeout(() => document.title = 'late ' + (getComputedStyle(document.querySelector('.habrow-test-ad')).display === 'none' ? 'hidden' : 'shown'), 5000)
</script>
'@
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
function TooltipText {
    $h = [IntPtr]::Zero
    while (($h = [U]::FindWindowEx([IntPtr]::Zero, $h, 'tooltips_class32', [NullString]::Value)) -ne [IntPtr]::Zero) {
        $id = [uint32]0
        [U]::GetWindowThreadProcessId($h, [ref]$id) | Out-Null
        if ($id -eq $script:p.Id -and [U]::IsWindowVisible($h)) { return TextOf $h }
    }
    ''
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

$at = Center (Named 'Test page')[0].Handle
[U]::SetCursorPos($at[0] - 2, $at[1]) | Out-Null
[U]::SetCursorPos($at[0], $at[1]) | Out-Null
Start-Sleep -Seconds 4
$tip = TooltipText
Check ($tip -match 'Memory: [1-9]\d* MB') "hovering a tab shows how much memory it uses ($($tip -replace '\s+', ' '))"
Capture 'tab-memory'
$script:p.Refresh()
$why = ''
if ($script:p.HasExited) {
    $why = 'exit code 0x{0:X8}; ' -f $script:p.ExitCode
    $why += (Get-WinEvent -FilterHashtable @{ LogName = 'Application'; Id = 1000 } -MaxEvents 1 -ErrorAction SilentlyContinue).Message
}
Check (-not $script:p.HasExited) "and the browser keeps running ($($why -replace '\s+', ' '))"

Keys '^t'
Check (-not [U]::IsWindowVisible($search)) 'the new tab page has no search box'
Check ((Named 'Add shortcut').Count -eq 1) 'the new tab page offers to add a shortcut'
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
Start-Sleep -Seconds 3

# Suggestions, moving tabs between windows and clearing site data, in a new run.
Start-Browser 'http://127.0.0.1:8765/page.html'
$address = [U]::FindWindowEx($window, [IntPtr]::Zero, 'Edit', [NullString]::Value)
function Popup { [U]::FindWindowEx([IntPtr]::Zero, [IntPtr]::Zero, 'HabrowSuggest', [NullString]::Value) }
function Rows { $popup = Popup; if ($popup -ne [IntPtr]::Zero) { @(Buttons $popup) } else { @() } }
function Type-Address($text) { Keys '^l'; Keys $text }

Type-Address 'visit'
$rows = @(Rows)
Check ($rows.Count -ge 1 -and $rows[0].Text -like '*visit.html*') "typing offers visited pages ($($rows.Text -join ' | '))"
Capture 'suggestions'
Keys '{DOWN}'
Check ((TextOf $address) -like 'http://127.0.0.1:8765/visit.html*') "Down fills in the suggestion ($(TextOf $address))"
Keys '{ESC}'
Check ((Popup) -eq [IntPtr]::Zero -and (TextOf $address) -eq 'visit') "Escape closes the list and keeps what was typed ($(TextOf $address))"
Keys '{ESC}'
Type-Address 'secret'
Check (@(Rows).Count -eq 0) 'pages from a private window are not suggested'
Keys '{ESC}'
Type-Address 'cosmetic'
Keys '{DOWN}{ENTER}'
Start-Sleep -Seconds 4
Check ((Title $p) -like 'hidden hidden shown*' -and (Popup) -eq [IntPtr]::Zero) "Enter opens the suggestion ($(Title $p))"
Type-Address 'page.html'
$rows = @(Rows)
if ($rows) { $at = Center $rows[0].Handle; Click $at[0] $at[1]; Start-Sleep -Seconds 3 }
Check ((Title $p) -eq 'Test page - Habrow' -and (Popup) -eq [IntPtr]::Zero) "a click opens the suggestion ($(Title $p))"
Type-Address 'visit'
Click 60 600
Check ((Popup) -eq [IntPtr]::Zero) 'clicking the page closes the list'

function Left($name) {
    $r = New-Object U+RECT
    [U]::GetWindowRect((Named $name)[0].Handle, [ref]$r) | Out-Null
    $r.Left
}
function Move-Mouse($x, $y) { [U]::SetCursorPos($x, $y) | Out-Null; [U]::mouse_event(1, 0, 0, 0, [IntPtr]::Zero) }
function Start-Drag($from, $to) {
    Move-Mouse $from[0] $from[1]
    [U]::mouse_event(2, 0, 0, 0, [IntPtr]::Zero)
    Start-Sleep -Milliseconds 300
    foreach ($i in 1..10) {
        Move-Mouse ([int]($from[0] + ($to[0] - $from[0]) * $i / 10)) ([int]($from[1] + ($to[1] - $from[1]) * $i / 10))
        Start-Sleep -Milliseconds 80
    }
}
function Drag($from, $to) { Start-Drag $from $to; [U]::mouse_event(4, 0, 0, 0, [IntPtr]::Zero); Start-Sleep -Seconds 3 }
function Others { @(Get-Process habrow -ErrorAction SilentlyContinue | Where-Object Id -ne $script:p.Id) }
function In-Window($handle, [scriptblock]$what) {
    $keep = $script:window
    $script:window = $handle
    try { & $what } finally { $script:window = $keep }
}
# Waits for another browser process and its window.
function Other-Window {
    Start-Sleep -Seconds 8
    $other = Others | Select-Object -First 1
    if ($other) { $other.Refresh() }
    $other
}

Keys '^t'
Go 'http://127.0.0.1:8765/secret.html'
Check ((Left 'Test page') -lt (Left 'Secret page')) 'two tabs in order'
$second = Center (Named 'Secret page')[0].Handle
$first = Center (Named 'Test page')[0].Handle
Drag $first @(($second[0] + 40), $second[1])
Check ((Left 'Secret page') -lt (Left 'Test page')) 'dragging reorders tabs'
Check ((Title $p) -eq 'Test page - Habrow') "the dragged tab is shown ($(Title $p))"
$from = Center (Named 'Test page')[0].Handle
$to = Center (Named 'Secret page')[0].Handle
Start-Drag $from @(($to[0] - 40), $to[1])
[U]::keybd_event(0x1B, 0, 0, [IntPtr]::Zero); [U]::keybd_event(0x1B, 0, 2, [IntPtr]::Zero)
Start-Sleep -Seconds 1
[U]::mouse_event(4, 0, 0, 0, [IntPtr]::Zero)
Start-Sleep -Seconds 2
Check ((Left 'Secret page') -lt (Left 'Test page')) 'Escape cancels a drag'
Keys '^+{PGUP}'
Check ((Left 'Test page') -lt (Left 'Secret page')) 'Ctrl+Shift+PageUp moves the tab'

Drag (Center (Named 'Secret page')[0].Handle) @(500, 500)
$other = Other-Window
Check ($null -ne $other) 'dragging a tab out opens a window'
Check ((Named 'Secret page').Count -eq 0) 'the tab left the first window'
if ($other) {
    $second = $other.MainWindowHandle
    Check ((Title $other) -eq 'Secret page - Habrow') "the new window shows the page ($(Title $other))"
    Capture 'dragged-out'
    # One above the other, so that both strips can be reached.
    [U]::ShowWindow($window, 9) | Out-Null
    [U]::SetWindowPos($window, [IntPtr]::Zero, 0, 0, 1000, 340, 4) | Out-Null
    [U]::SetWindowPos($second, [IntPtr]::Zero, 0, 350, 1000, 340, 4) | Out-Null
    Start-Sleep -Seconds 2

    # Both windows keep what they visit.
    $main = $window
    $script:window = $second
    Go 'http://127.0.0.1:8765/page.html?from-second'
    $script:window = $main
    Go 'http://127.0.0.1:8765/page.html?from-main'
    $kept = Get-Content "$env:HABROW_DATA_DIR/history.txt" -Raw
    Check ($kept -like '*from-second*' -and $kept -like '*from-main*') 'windows do not overwrite each other in the history'

    $target = Center (Named 'Test page')[0].Handle
    $from = In-Window $second { Center (Named 'Test page')[0].Handle }
    Drag $from @(($target[0] + 150), $target[1])
    Check ($other.WaitForExit(10000)) 'the emptied window closes'
    Start-Sleep -Seconds 3
    Check ((Named 'Test page').Count -eq 2) "the other window took the tab ($((Buttons $window | Where-Object Visible).Text -join ' | '))"
    Capture 'merged'
}

RightClick (Named 'Test page')[1].Handle
Choose 'Move to new window'
$other = Other-Window
Check ($null -ne $other -and (Named 'Test page').Count -eq 1) 'menu moves a tab to a new window'
if ($other) {
    [U]::PostMessage($other.MainWindowHandle, 0x10, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null
    $other.WaitForExit(10000) | Out-Null
}

# A normal tab must not move into a private window.
[U]::ShowWindow($window, 9) | Out-Null
[U]::SetWindowPos($window, [IntPtr]::Zero, 0, 0, 1000, 340, 4) | Out-Null
Keys '^+n'
$private = Other-Window
if ($private) {
    $hidden = $private.MainWindowHandle
    [U]::SetWindowPos($hidden, [IntPtr]::Zero, 0, 350, 1000, 340, 4) | Out-Null
    Start-Sleep -Seconds 2
    $target = In-Window $hidden { Center (Named 'New tab')[0].Handle }
    [U]::SetForegroundWindow($window) | Out-Null
    Drag (Center (Named 'Test page')[0].Handle) $target
    Check ((Named 'Test page').Count -eq 1 -and (In-Window $hidden { (Named 'Test page').Count }) -eq 0) 'a private window refuses a normal tab'
    [U]::PostMessage($hidden, 0x10, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null
    $private.WaitForExit(10000) | Out-Null
} else { Check $false 'private window opens for the drag test' }
[U]::ShowWindow($window, 3) | Out-Null
Start-Sleep -Seconds 2

function Dialog($title) { [U]::FindWindowEx([IntPtr]::Zero, [IntPtr]::Zero, '#32770', $title) }
function Answer($dialog, $id) { [U]::PostMessage($dialog, 0x111, [IntPtr]$id, [IntPtr]::Zero) | Out-Null; Start-Sleep -Seconds 5 }
function Ask-Clear {
    Press (Named 'Settings and more')[0].Handle
    Choose 'Clear cookies and cache'
    Dialog 'Clear cookies and cache'
}
Go 'http://127.0.0.1:8765/visit.html?first'
Go 'http://127.0.0.1:8765/visit.html?before'
Check ((Title $p) -eq 'seen visit - Habrow') "site data is there ($(Title $p))"
$dialog = Ask-Clear
Check ($dialog -ne [IntPtr]::Zero) 'clearing asks first'
Capture 'clear-confirm'
Answer $dialog 7
Go 'http://127.0.0.1:8765/visit.html?after-no'
Check ((Title $p) -eq 'seen visit - Habrow') "No keeps the site data ($(Title $p))"
$dialog = Ask-Clear
Answer $dialog 6
$done = Dialog 'Habrow'
Check ($done -ne [IntPtr]::Zero) 'clearing reports the result'
Capture 'cleared'
[U]::PostMessage($done, 0x10, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null
Start-Sleep -Seconds 2
Go 'http://127.0.0.1:8765/visit.html?after-yes'
Check ((Title $p) -eq 'fresh visit - Habrow') "Yes removes the site data ($(Title $p))"
Check ((Get-Content "$env:HABROW_DATA_DIR/history.txt" -Raw) -like '*before*') 'clearing keeps the history'
Stop-Process -Id $p.Id

# A page may open a popup only after a click, also while ads are being hidden.
Set-Content "$site/popups.html" @'
<title>popups</title>
<button style="position:fixed;inset:0;width:100%;height:100%" onclick="window.open('/asked.html')">Open</button>
<script>setTimeout(() => window.open('/unasked.html'), 500)</script>
'@
Set-Content "$site/asked.html" '<title>Asked for</title>'
Set-Content "$site/unasked.html" '<title>Not asked for</title>'
Start-Browser 'http://127.0.0.1:8765/popups.html'
Check ((Named 'Not asked for').Count -eq 0) 'a popup without a click is blocked'
Click 500 400
Check ((Named 'Asked for').Count -eq 1) 'a popup after a click opens'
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

# Each part below has a data folder of its own, and one that breaks does not stop the rest.
Set-Content "$site/video.html" '<title>Video</title><button style="position:fixed;inset:0;width:100%;height:100%;background:#123" onclick="document.documentElement.requestFullscreen()">Play</button>'
$server = Start-Process python -ArgumentList '-m', 'http.server', '8765', '--bind', '127.0.0.1', '--directory', $site -PassThru
$base = 'http://127.0.0.1:8765'
function New-Data($name) {
    $env:HABROW_DATA_DIR = Join-Path $env:RUNNER_TEMP "habrow-$name"
    New-Item -ItemType Directory -Force "$env:HABROW_DATA_DIR/filters" | Out-Null
    Set-Content "$env:HABROW_DATA_DIR/filters/easylist.txt" "[Adblock Plus 2.0]`n##.habrow-test-ad`n127.0.0.1##.habrow-site-box"
    Set-Content "$env:HABROW_DATA_DIR/filters/easyprivacy.txt" '[Adblock Plus 2.0]'
}
function Read-Data($file) { [string](Get-Content "$env:HABROW_DATA_DIR/$file" -Raw -ErrorAction SilentlyContinue) }
function Section($name, [scriptblock]$what) {
    try { New-Data $name; & $what }
    catch { Check $false "$name stopped: $_ (line $($_.InvocationInfo.ScriptLineNumber))"; Capture "broken-$name" }
    finally {
        Get-Process habrow -ErrorAction SilentlyContinue | Stop-Process -Force
        Start-Sleep -Seconds 3
    }
}
function Close-Browser {
    [U]::PostMessage($script:window, 0x10, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null
    $script:p.WaitForExit(10000) | Out-Null
    Start-Sleep -Seconds 2
}
function Press-Named($pattern) {
    $found = @(Named $pattern)
    if (-not $found) { Check $false "'$pattern' is there to press"; return }
    Press $found[0].Handle
}
function Menu-On($pattern, $entry) {
    $found = @(Named $pattern)
    if (-not $found) { Check $false "'$pattern' is there to right-click"; return }
    RightClick $found[0].Handle
    Choose $entry
}
function Own-Dialog { [U]::FindWindowEx([IntPtr]::Zero, [IntPtr]::Zero, 'HabrowDialog', [NullString]::Value) }
# Types into the dialog that is open. It ignores input for a moment after it appears.
function Fill($keys) { Start-Sleep -Seconds 1; [System.Windows.Forms.SendKeys]::SendWait($keys); Start-Sleep -Seconds 3 }
function Open-Settings { Press-Named 'Settings and more'; Choose 'Settings' }
# Rows past the bottom of a long page are only made once scrolled to.
function Scroll-Page($notches) {
    [U]::SetForegroundWindow($script:window) | Out-Null
    [U]::SetCursorPos(600, 400) | Out-Null
    foreach ($i in 1..[Math]::Abs($notches)) {
        [U]::mouse_event(0x800, 0, 0, -120 * [Math]::Sign($notches), [IntPtr]::Zero)
        Start-Sleep -Milliseconds 300
    }
    Start-Sleep -Seconds 1
}

Section 'session' {
    Set-Content "$env:HABROW_DATA_DIR/settings.txt" 'startup=continue'
    Start-Browser "$base/page.html"
    Keys '^t'
    Go "$base/secret.html"
    Menu-On 'Test page' 'Pin tab'
    Close-Browser
    Start-Browser
    Check ((Named 'Test page').Count -eq 1 -and (Named 'Secret page').Count -eq 1) 'closed tabs are put back'
    Check ((Named 'Test page').Count -eq 1 -and (Named 'Close tab').Count -eq 1) 'a pinned tab comes back pinned'
    Check ((Title $script:p) -eq 'Secret page - Habrow') "the tab that was in front is in front ($(Title $script:p))"
    Start-Sleep -Seconds 3
    Stop-Process -Id $script:p.Id
    Start-Sleep -Seconds 3
    Start-Browser
    Check ((Named 'Test page').Count -eq 1 -and (Named 'Secret page').Count -eq 1) 'tabs are put back after the process was killed'
}

Section 'startup-pages' {
    Set-Content "$env:HABROW_DATA_DIR/settings.txt" "startup=pages`nstartup_pages=$base/secret.html"
    Start-Browser
    Check ((Title $script:p) -eq 'Secret page - Habrow') "a startup page opens ($(Title $script:p))"
    Open-Settings
    Press-Named 'Startup'
    Press-Named 'Add a page'
    Fill "$base/page.html{ENTER}"
    Check ((Read-Data 'settings.txt') -like '*page.html*') 'a startup page can be added'
    Press-Named '*Secret page*Remove'
    Check ((Read-Data 'settings.txt') -notlike '*secret.html*') 'a startup page can be removed'
}

Section 'keys' {
    Start-Browser "$base/page.html"
    Keys '^t'
    Go "$base/secret.html"
    Keys '^w'
    Check ((Named 'Secret page').Count -eq 0) 'Ctrl+W closes the tab'
    Keys '^+t'
    Check ((Named 'Secret page').Count -eq 1) 'Ctrl+Shift+T reopens it'
    Keys '^+{PGUP}'
    Keys '^+{PGDN}'
    $a = New-Object U+RECT; $b = New-Object U+RECT
    [U]::GetWindowRect((Named 'Test page')[0].Handle, [ref]$a) | Out-Null
    [U]::GetWindowRect((Named 'Secret page')[0].Handle, [ref]$b) | Out-Null
    Check ($a.Left -lt $b.Left) 'Ctrl+Shift+PageDown moves the tab right again'
    Keys '^m'
    RightClick (Named 'Secret page')[0].Handle
    Check (@(Buttons (Menu) | Where-Object Text -eq 'Unmute tab').Count -eq 1) 'Ctrl+M mutes'
    Keys '{ESC}'
    Keys '^{ADD}'
    Check ((Named 'Zoom *Reset').Count -eq 1) 'Ctrl+plus zooms'
    Keys '^0'
    Check ((Named 'Zoom *Reset').Count -eq 0) 'Ctrl+0 resets the zoom'
    # F11 covers the screen, taskbar included, with nothing but the page.
    function Covers-Screen {
        $r = New-Object U+RECT
        [U]::GetWindowRect($script:window, [ref]$r) | Out-Null
        $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
        $r.Left -eq $b.Left -and $r.Top -eq $b.Top -and $r.Right -eq $b.Right -and $r.Bottom -eq $b.Bottom
    }
    Add-Type -Namespace W -Name Ex -MemberDefinition '[System.Runtime.InteropServices.DllImport("user32.dll", EntryPoint="GetWindowLongPtrW")] public static extern System.IntPtr Style(System.IntPtr w, int i);'
    function On-Top { ([W.Ex]::Style($script:window, -20).ToInt64() -band 8) -ne 0 }
    Keys '{F11}'
    Check (Covers-Screen) 'F11 fills the screen'
    Check (-not (On-Top)) 'and does not stay above other programs'
    Check ((Named 'Reload').Count -eq 0 -and (Named 'Close').Count -eq 0 -and (Named 'New tab').Count -eq 0) 'and shows no tabs or toolbar'
    Capture 'fullscreen'
    $dot = New-Object System.Drawing.Bitmap 1, 1
    $graphics = [System.Drawing.Graphics]::FromImage($dot)
    $graphics.CopyFromScreen(600, 2, 0, 0, $dot.Size)
    $pixel = $dot.GetPixel(0, 0)
    Check ($pixel.R -eq 255 -and $pixel.G -eq 255 -and $pixel.B -eq 255) "and the page starts at the very top of the screen (colour $($pixel.R),$($pixel.G),$($pixel.B))"
    $graphics.Dispose(); $dot.Dispose()
    Keys '{F11}'
    Check (-not (Covers-Screen) -and (Named 'Reload').Count -eq 1) 'F11 again leaves full screen'
    Keys '{F11}'
    Keys '^l'
    Check (-not (Covers-Screen) -and (Named 'Reload').Count -eq 1) 'Ctrl+L leaves full screen to type an address'
    # Full screen asked for by a page, as a video player does.
    Go "$base/video.html"
    Click 500 400
    Start-Sleep -Seconds 2
    Check (Covers-Screen) 'a page in full screen fills the screen'
    Check (-not (On-Top)) 'and lets another program come in front'
    Check ((Named 'Reload').Count -eq 0 -and (Named 'Close').Count -eq 0 -and (Named 'New tab').Count -eq 0) 'and nothing else shows'
    Capture 'page-fullscreen'
    Keys '{ESC}'
    Check (-not (Covers-Screen) -and (Named 'Reload').Count -eq 1) 'Escape brings the window back'
    Click 500 400
    Start-Sleep -Seconds 2
    Keys '^t'
    Start-Sleep -Seconds 2
    $r = New-Object U+RECT
    [U]::GetWindowRect($script:window, [ref]$r) | Out-Null
    Check (-not (Covers-Screen) -and (Named 'Reload').Count -eq 1) "a new tab leaves the full screen (window $($r.Left),$($r.Top),$($r.Right),$($r.Bottom); tabs $((Named 'New tab').Count), reload $((Named 'Reload').Count))"
    # Closing the new tab returns to the video, which is still in full screen; close that too.
    Keys '^w'
    Keys '^w'
    Check ((Named 'Close').Count -eq 1 -and -not (Covers-Screen)) 'closing the video tab brings the window buttons back'
    # The window buttons, clicked with the mouse.
    Add-Type -Namespace W -Name Win -MemberDefinition '[System.Runtime.InteropServices.DllImport("user32.dll")] public static extern bool IsZoomed(System.IntPtr w); [System.Runtime.InteropServices.DllImport("user32.dll")] public static extern bool IsIconic(System.IntPtr w); [System.Runtime.InteropServices.DllImport("user32.dll")] public static extern bool ShowWindow(System.IntPtr w, int how);'
    function Caption-State { "zoomed $([W.Win]::IsZoomed($script:window)); buttons $(@(Buttons $script:window | Where-Object { $_.Text -in 'Minimize', 'Maximize', 'Restore', 'Close' } | ForEach-Object { "$($_.Text)=$($_.Visible)" }) -join ' ')" }
    function Click-Named($name) {
        $found = @(Named $name)
        if (-not $found) { Check $false "the $name button is there ($(Caption-State))"; return }
        $at = Center $found[0].Handle; Click $at[0] $at[1]
    }
    $was = [W.Win]::IsZoomed($script:window)
    Click-Named $(if ($was) { 'Restore' } else { 'Maximize' })
    Check ([W.Win]::IsZoomed($script:window) -ne $was) "the maximize button changes the window size ($(Caption-State))"
    Click-Named $(if ($was) { 'Maximize' } else { 'Restore' })
    Check ([W.Win]::IsZoomed($script:window) -eq $was) "and changes it back ($(Caption-State))"
    Click-Named 'Minimize'
    Check ([W.Win]::IsIconic($script:window)) 'the minimize button minimizes'
    [W.Win]::ShowWindow($script:window, 9) | Out-Null
    Start-Sleep -Seconds 2
    Keys '^+{DELETE}'
    $dialog = Dialog 'Clear cookies and cache'
    Check ($dialog -ne [IntPtr]::Zero) 'Ctrl+Shift+Delete asks to clear'
    if ($dialog -ne [IntPtr]::Zero) { Answer $dialog 7 }
    $at = Center (Named 'Close')[0].Handle; Click $at[0] $at[1]
    Check ($script:p.WaitForExit(10000)) 'the close button closes the window'
}

Section 'site' {
    function Brightness {
        $dot = New-Object System.Drawing.Bitmap 1, 1
        $graphics = [System.Drawing.Graphics]::FromImage($dot)
        $graphics.CopyFromScreen(600, 500, 0, 0, $dot.Size)
        $value = $dot.GetPixel(0, 0).GetBrightness()
        $graphics.Dispose(); $dot.Dispose()
        $value
    }
    function Choose-Main($label) { Press (Named 'Settings and more')[0].Handle; Choose $label; Start-Sleep -Seconds 2 }
    Set-Content "$site/light.html" '<title>Light site</title><link rel="icon" href="icon.png"><body style="background:white">'
    Start-Browser "$base/light.html"
    Check ((Brightness) -gt 0.9) 'the light page starts light'
    Choose-Main 'Force dark mode on this site'
    Check ((Brightness) -lt 0.4) "forced dark mode darkens it (brightness $(Brightness))"
    Check ((Read-Data 'dark-sites.txt') -like '*127.0.0.1*') 'and the choice is kept'
    Capture 'forced-dark'
    Keys '{F5}'
    Check ((Brightness) -lt 0.4) "it stays dark after a reload (brightness $(Brightness))"
    Choose-Main 'Turn off forced dark mode'
    Check ((Brightness) -gt 0.9) "and turns light again (brightness $(Brightness))"

    $desktop = [Environment]::GetFolderPath('Desktop')
    $link = Join-Path $desktop 'Light site.lnk'
    Remove-Item $link -ErrorAction SilentlyContinue
    $before = @(Get-Process habrow).Id
    Choose-Main 'Open this site as an app'
    Start-Sleep -Seconds 8
    Check (Test-Path $link) 'a shortcut is put on the desktop'
    if (Test-Path $link) {
        $made = (New-Object -ComObject WScript.Shell).CreateShortcut($link)
        Check ($made.Arguments -eq "--app=$base/light.html" -and $made.IconLocation -like '*.ico,0') "it opens the site as an app, with its icon ($($made.Arguments) $($made.IconLocation))"
        Remove-Item $link
    }
    $opened = @(Get-Process habrow | Where-Object { $before -notcontains $_.Id })
    Check ($opened.Count -eq 1) 'and the app window opens'
    $opened | Stop-Process
    Close-Browser

    Start-Browser "--app=$base/light.html"
    Check ((Named 'Reload').Count -eq 0 -and (Named 'New tab').Count -eq 0) 'an app window has no tabs or toolbar'
    function Window-Text { $text = New-Object System.Text.StringBuilder 300; [U]::GetWindowText($script:window, $text, 300) | Out-Null; $text.ToString() }
    Check ((Window-Text) -eq 'Light site') "its title is the page's ($(Window-Text))"
    # Which window Windows takes for the main one: printed, to see that no stray window shows.
    Add-Type -Namespace W -Name Info -MemberDefinition '[System.Runtime.InteropServices.DllImport("user32.dll", CharSet=System.Runtime.InteropServices.CharSet.Unicode)] public static extern int GetClassName(System.IntPtr w, System.Text.StringBuilder s, int n); [System.Runtime.InteropServices.DllImport("user32.dll")] public static extern int GetWindowLong(System.IntPtr w, int i);'
    $script:p.Refresh()
    $other = $script:p.MainWindowHandle
    $class = New-Object System.Text.StringBuilder 100
    [W.Info]::GetClassName($other, $class, 100) | Out-Null
    $r = New-Object U+RECT; [U]::GetWindowRect($other, [ref]$r) | Out-Null
    Write-Output "APPSTATE main=$other own=$($script:window) class=$class rect=$($r.Left),$($r.Top),$($r.Right),$($r.Bottom) style=$('{0:X8}' -f [W.Info]::GetWindowLong($other, -16))"
    Keys '^t'
    Check ((Named 'New tab').Count -eq 0 -and (Window-Text) -eq 'Light site') 'Ctrl+T does nothing there'
    Capture 'app-window'
    Close-Browser
}

Section 'history' {
    $now = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds()
    Set-Content "$env:HABROW_DATA_DIR/history.txt" @(
        "$($now - 259200)`thttp://old.example/`tOld visit",
        "$($now - 7200)`thttp://earlier.example/`tEarlier visit")
    Start-Browser "$base/page.html"
    Keys '^h'
    Check ((Named 'Today').Count -eq 1) 'history is grouped by day'
    Capture 'history-days'
    Press-Named 'Clear last hour'
    $kept = Read-Data 'history.txt'
    Check ($kept -notlike '*page.html*' -and $kept -like '*earlier.example*' -and $kept -like '*old.example*') 'Clear last hour removes only the last hour'
    Press-Named 'Clear last 24 hours'
    $kept = Read-Data 'history.txt'
    Check ($kept -notlike '*earlier.example*' -and $kept -like '*old.example*') 'Clear last 24 hours keeps older visits'
    Menu-On 'Old visit*' 'Delete from history'
    Check ((Read-Data 'history.txt') -notlike '*old.example*') 'one visit can be deleted'
}

Section 'bookmarks' {
    Set-Content "$env:HABROW_DATA_DIR/shortcuts.txt" "$base/visit.html`tOld shortcut"
    Start-Browser
    Check ((Read-Data 'bookmarks.txt') -like '*Old shortcut*') 'old shortcuts move to the bookmarks bar'
    Check ((Named 'Old shortcut').Count -eq 1) 'the new tab page shows the bar'
    Press-Named 'Add shortcut'
    $d = New-Object U+RECT; $w = New-Object U+RECT
    [U]::GetWindowRect((Own-Dialog), [ref]$d) | Out-Null
    [U]::GetWindowRect($script:window, [ref]$w) | Out-Null
    Check ([Math]::Abs(($d.Left + $d.Right) - ($w.Left + $w.Right)) -le 40) 'the dialog sits in the middle of the window'
    Capture 'add-shortcut'
    Fill 'Tile{TAB}tile.example{ENTER}'
    Check ((Named 'Tile').Count -eq 1 -and (Read-Data 'bookmarks.txt') -like '*https://tile.example*') 'a shortcut can be added'
    Menu-On 'Tile' "Edit$([char]0x2026)"
    Fill 'Changed{ENTER}'
    Check ((Named 'Changed').Count -eq 1) 'a shortcut can be edited'
    Menu-On 'Changed' 'Remove'
    Check ((Named 'Changed').Count -eq 0 -and (Read-Data 'bookmarks.txt') -notlike '*tile.example*') 'a shortcut can be removed'
    Capture 'newtab-shortcuts'
    Go "$base/page.html"
    Keys '^d'
    Fill '{ENTER}'
    Check (Test-Path "$env:HABROW_DATA_DIR/icons/127.0.0.1.png") 'the icon of a shortcut''s site is kept'
    Keys '^t'
    Capture 'shortcut-icons'
    Go "$base/secret.html"
    Keys '^d'
    Check ((Own-Dialog) -ne [IntPtr]::Zero) 'Ctrl+D asks for a name'
    Fill '{ENTER}'
    Check ((Read-Data 'bookmarks.txt') -like '*secret.html*') 'Ctrl+D saves the bookmark'
    Go 'habrow://bookmarks'
    Press-Named 'Bookmarks bar*'
    Press-Named 'New folder'
    Fill 'Work{ENTER}'
    Check ((Read-Data 'bookmarks.txt') -like '*Work*') 'a folder can be made'
    Press-Named 'Add bookmark'
    Fill 'Added{TAB}https://added.example/{ENTER}'
    Check ((Read-Data 'bookmarks.txt') -like '*added.example*') 'a bookmark can be added to it'
    Capture 'bookmarks-folder'
    Menu-On 'Added*' "Edit$([char]0x2026)"
    Fill 'Renamed{ENTER}'
    Check ((Read-Data 'bookmarks.txt') -like '*Renamed*') 'a bookmark can be edited'
    $html = Join-Path $env:RUNNER_TEMP 'exported.html'
    Remove-Item $html -ErrorAction SilentlyContinue
    Press-Named 'Export to HTML file'
    Fill "$html{ENTER}"
    Check ([string](Get-Content $html -Raw -ErrorAction SilentlyContinue) -like '*added.example*') 'bookmarks are exported'
    Menu-On 'Renamed*' 'Delete'
    Check ((Read-Data 'bookmarks.txt') -notlike '*added.example*') 'a bookmark can be deleted'
    Press-Named 'Import from HTML file'
    Fill "$html{ENTER}"
    Check ((Own-Dialog) -ne [IntPtr]::Zero) 'an import reports what it added'
    Fill '{ENTER}'
    Check ((Read-Data 'bookmarks.txt') -like '*added.example*') 'bookmarks are imported'
}

Section 'adblock' {
    Set-Content "$env:HABROW_DATA_DIR/filters/custom.txt" '##.keep'
    Start-Browser "$base/cosmetic.html"
    Start-Sleep -Seconds 3
    Check ((Title $script:p) -eq 'hidden hidden hidden - Habrow') "a custom rule hides ($(Title $script:p))"
    Open-Settings
    Check ((Named 'This site*protected').Count -eq 1) 'the Ad blocker page names the site it was opened from'
    Scroll-Page 6
    Capture 'adblock-page'
    Press-Named 'Pause on this site'
    Start-Sleep -Seconds 5
    Check ((Named 'shown shown shown').Count -eq 1) 'pausing a site shows its elements'
    Press-Named 'Resume blocking on this site'
    Start-Sleep -Seconds 5
    Check ((Named 'hidden hidden hidden').Count -eq 1) 'resuming hides them again'
    Press-Named 'Turn off for this site'
    Start-Sleep -Seconds 5
    Check ((Read-Data 'allow.txt') -like '*127.0.0.1*' -and (Named 'shown shown shown').Count -eq 1) 'blocking can be turned off for a site'
    Press-Named 'Turn on for this site'
    Start-Sleep -Seconds 5
    Check ((Read-Data 'allow.txt') -notlike '*127.0.0.1*' -and (Named 'hidden hidden hidden').Count -eq 1) 'and on again'
    Scroll-Page -6
    Press-Named 'EasyList*'
    Check ((Read-Data 'filters/lists.txt') -like '*easylist=off*') 'a list can be switched off'
    Press-Named 'EasyList*'
    Check ((Read-Data 'filters/lists.txt') -like '*easylist=on*') 'and on again'
    Scroll-Page 6
    Press-Named 'Remove custom rules'
    $dialog = Dialog 'Remove custom rules'
    Check ($dialog -ne [IntPtr]::Zero) 'removing custom rules asks first'
    if ($dialog -ne [IntPtr]::Zero) { Answer $dialog 6 }
    Check ((Read-Data 'filters/custom.txt') -notmatch '(?m)^##\.keep') 'custom rules are removed'
    Go "$base/cosmetic.html"
    Start-Sleep -Seconds 3
    Check ((Title $script:p) -eq 'hidden hidden shown - Habrow') "the removed rule no longer hides ($(Title $script:p))"
    Go "$base/live.html"
    Start-Sleep -Seconds 4
    Check ((Title $script:p) -eq 'late hidden - Habrow') "an element added later is hidden ($(Title $script:p))"
    Close-Browser
    $log = Read-Data 'log.txt'
    Check ($log -like "*`tstarted*") 'the log records the start'
    Check ($log -and $log -notmatch '127\.0\.0\.1|cosmetic|live\.html|late hidden') 'the log holds no address or title'
}
Stop-Process -Id $server.Id
if ($failures) { throw "FEATURE failures: $($failures -join '; ')" }
