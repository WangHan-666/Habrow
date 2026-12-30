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
    $start = @{ FilePath = 'target/release/habrow.exe'; PassThru = $true }
    if ($url) { $start.ArgumentList = $url }
    $script:p = Start-Process @start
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
foreach ($name in 'ublock', 'ublock-quick-fixes', 'ublock-unbreak') {
    Set-Content "$env:HABROW_DATA_DIR/filters/$name.txt" '! Title: uBlock test'
}
# Each run below starts from what it opens; reopening tabs has its own run.
Set-Content "$env:HABROW_DATA_DIR/settings.txt" 'restore=off'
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
Start-Sleep -Seconds 3

# A login popup, then reopening tabs, with a data folder of their own.
$from = "$env:HABROW_DATA_DIR/filters"
$env:HABROW_DATA_DIR = Join-Path $env:RUNNER_TEMP 'habrow-restore'
New-Item -ItemType Directory -Force $env:HABROW_DATA_DIR | Out-Null
Copy-Item $from "$env:HABROW_DATA_DIR/filters" -Recurse
# The sign-in page is on another origin, as with a real provider.
Set-Content "$site/login.html" @'
<title>login waiting</title>
<button style="position:fixed;inset:0;width:100%;height:100%" onclick="window.open('http://localhost:8765/provider.html', 'login', 'width=500,height=600')">Log in</button>
<script>
addEventListener('message', e => { if (e.origin === 'http://localhost:8765') document.title = 'signed in as ' + e.data })
setTimeout(() => window.open('/secret.html'), 500)
</script>
'@
Set-Content "$site/provider.html" '<title>provider</title><script>setTimeout(() => { opener.postMessage("tester", "http://127.0.0.1:8765"); close() }, 6000)</script>'
# Its title counts how often it was loaded.
Set-Content "$site/lazy.html" '<script>const n = +(localStorage.getItem("n") || 0) + 1; localStorage.setItem("n", n); document.title = "load " + n</script>'
function Close-Window {
    [U]::PostMessage($script:window, 0x10, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null
    $script:p.WaitForExit(10000) | Out-Null
    Start-Sleep -Seconds 3
}
function Tabs-Shown { (Buttons $script:window | Where-Object Visible).Text -join ' | ' }
function Kept { (Get-ChildItem "$env:HABROW_DATA_DIR/sessions/*.txt" | ForEach-Object { Get-Content $_ -Raw }) -join '' }

Start-Browser 'http://127.0.0.1:8765/login.html'
Keys '^t'
Go 'http://127.0.0.1:8765/lazy.html'
Press (Named 'login waiting')[0].Handle
Check ((Named 'Secret page').Count -eq 0) "a popup without a click is blocked ($(Tabs-Shown))"
Click 500 400
Check ((Named 'provider').Count -eq 1) "clicking opens the login popup as a tab ($(Tabs-Shown))"
Capture 'login-popup'
Start-Sleep -Seconds 8
Check ((Title $p) -eq 'signed in as tester - Habrow' -and (Named 'provider').Count -eq 0) "the popup reports back, closes and returns to the opener ($(Title $p))"

Close-Window
Start-Browser $null
Check ((Named 'load 1').Count -eq 1 -and (Title $p) -eq 'login waiting - Habrow') "tabs come back after closing ($(Tabs-Shown))"
Check ((Named 'load 1').Count -eq 1) 'a background tab is not loaded until picked'
Capture 'restored'
Press (Named 'load 1')[0].Handle
Start-Sleep -Seconds 3
Check ((Title $p) -eq 'load 2 - Habrow') "picking it loads it ($(Title $p))"

Stop-Process -Id $p.Id -Force
Start-Sleep -Seconds 4
Start-Browser $null
Check ((Named 'load *').Count -eq 1 -and (Named 'login waiting').Count -eq 1 -and (Title $p) -like 'load *') "tabs come back after the process is killed ($(Tabs-Shown))"

Keys '^w'
Check ((Named 'load *').Count -eq 0) 'the tab is closed'
Keys '^+t'
Start-Sleep -Seconds 2
Check ((Title $p) -like 'load *') "Ctrl+Shift+T reopens it ($(Title $p))"

Keys '^+n'
$private = Other-Window
if ($private) {
    In-Window $private.MainWindowHandle { Go 'http://127.0.0.1:8765/secret.html?only-private' }
    Start-Sleep -Seconds 2
    Check ((Kept) -like '*lazy.html*' -and (Kept) -notlike '*only-private*') 'private tabs are never saved'
    [U]::PostMessage($private.MainWindowHandle, 0x10, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null
    $private.WaitForExit(10000) | Out-Null
} else { Check $false 'private window opens for the restore test' }

# A window closed while another stays open was not wanted.
RightClick (Named 'load *')[0].Handle
Choose 'Move to new window'
$other = Other-Window
if ($other) {
    Close-Window
    [U]::PostMessage($other.MainWindowHandle, 0x10, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null
    $other.WaitForExit(10000) | Out-Null
    Start-Sleep -Seconds 3
    Start-Browser 'http://127.0.0.1:8765/secret.html'
    Check ((Named 'load *').Count -eq 1 -and (Named 'login waiting').Count -eq 0) "only the last window comes back ($(Tabs-Shown))"
    Check ((Title $p) -eq 'Secret page - Habrow') "an address given at start opens beside the restored tabs ($(Title $p))"
} else { Check $false 'second window opens for the restore test' }

Go 'habrow://settings'
Press (Named 'General')[0].Handle
$switch = @(Named 'Reopen tabs from last time*')
Check ($switch.Count -eq 1) 'settings has the switch'
Capture 'general-settings'
if ($switch) { Press $switch[0].Handle }
Check ((Kept) -eq '') 'turning it off empties the saved tabs'
Close-Window
Start-Browser $null
Check ((Title $p) -eq 'New tab - Habrow' -and (Named 'load *').Count -eq 0) "turned off, nothing is reopened ($(Tabs-Shown))"
Stop-Process -Id $p.Id
Stop-Process -Id $server.Id

# YouTube: the real uBlock lists and scriptlets, against a stand-in page served
# as www.youtube.com through the hosts file, with a certificate made for the
# test. This changes the machine, so it only runs on a throwaway build machine.
if ($env:GITHUB_ACTIONS -eq 'true') {
$fake = Join-Path $env:RUNNER_TEMP 'youtube'
New-Item -ItemType Directory -Force $fake | Out-Null
Set-Content "$fake/watch.html" @'
<title>loading</title>
<script>var ytInitialPlayerResponse = {playerAds: [1], adPlacements: [1], adSlots: [1]}</script>
<script>
const word = (o, keys) => keys.some(k => o && o[k] !== undefined) ? 'ads' : 'clean'
// What uBlock's rules for Edge promise: all three in the page's own data, and
// the two that place ads in later responses.
const all = ['playerAds', 'adPlacements', 'adSlots']
setTimeout(async () => {
  const fetched = await (await fetch('/youtubei/v1/player?key=1')).json()
  const x = new XMLHttpRequest()
  x.open('POST', '/youtubei/v1/player?key=2')
  x.onload = () => {
    document.title = 'init:' + word(ytInitialPlayerResponse, all) +
      ' fetch:' + word(fetched, ['adPlacements', 'adSlots']) +
      ' xhr:' + word(JSON.parse(x.responseText), ['adPlacements', 'adSlots']) + ' video:' + fetched.videoDetails.title
  }
  x.send('{}')
}, 1500)
</script>
'@
Set-Content "$fake/server.py" @'
import http.server, ssl, sys, pathlib
folder = pathlib.Path(sys.argv[1])
PLAYER = b'{"playerAds":[{"a":1}],"adPlacements":[{"adPlacementRenderer":{}}],"adSlots":[{"b":1}],"videoDetails":{"title":"kept"}}'
class Handler(http.server.BaseHTTPRequestHandler):
    def answer(self):
        player = self.path.startswith('/youtubei/')
        body = PLAYER if player else (folder / 'watch.html').read_bytes()
        self.send_response(200)
        self.send_header('Content-Type', 'application/json' if player else 'text/html')
        self.send_header('Content-Length', str(len(body)))
        self.end_headers()
        self.wfile.write(body)
    def do_GET(self): self.answer()
    def do_POST(self):
        self.rfile.read(int(self.headers.get('Content-Length', 0)))
        self.answer()
server = http.server.ThreadingHTTPServer(('127.0.0.1', 443), Handler)
context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
context.load_cert_chain(folder / 'cert.pem', folder / 'key.pem')
server.socket = context.wrap_socket(server.socket, server_side=True)
server.serve_forever()
'@
$openssl = (Get-Command openssl -ErrorAction SilentlyContinue).Source
if (-not $openssl) { $openssl = 'C:/Program Files/Git/usr/bin/openssl.exe' }
Set-Content "$fake/leaf.ext" "subjectAltName=DNS:www.youtube.com`nextendedKeyUsage=serverAuth`nbasicConstraints=CA:FALSE"
$ErrorActionPreference = 'Continue'
& $openssl req -x509 -newkey rsa:2048 -nodes -keyout "$fake/ca.key" -out "$fake/ca.pem" -days 2 -subj '/CN=Habrow test' 2>&1 | Out-Null
& $openssl req -newkey rsa:2048 -nodes -keyout "$fake/key.pem" -out "$fake/leaf.csr" -subj '/CN=www.youtube.com' 2>&1 | Out-Null
& $openssl x509 -req -in "$fake/leaf.csr" -CA "$fake/ca.pem" -CAkey "$fake/ca.key" -CAcreateserial -out "$fake/cert.pem" -days 2 -extfile "$fake/leaf.ext" 2>&1 | Out-Null
$ErrorActionPreference = 'Stop'
$hosts = "$env:SystemRoot/System32/drivers/etc/hosts"
$before = Get-Content $hosts -Raw
$trusted = Import-Certificate -FilePath "$fake/ca.pem" -CertStoreLocation Cert:/LocalMachine/Root
try {
    Add-Content $hosts "`n127.0.0.1 www.youtube.com"
    ipconfig /flushdns | Out-Null
    $server = Start-Process python -ArgumentList "$fake/server.py", $fake -PassThru
    $env:HABROW_DATA_DIR = Join-Path $env:RUNNER_TEMP 'habrow-youtube'
    Start-Browser 'about:blank'
    $engine = "$env:HABROW_DATA_DIR/filters/engine.bin"
    foreach ($i in 1..60) { if (Test-Path $engine) { break }; Start-Sleep -Seconds 1 }
    Check (Test-Path $engine) 'all filter lists download, uBlock included'
    Start-Sleep -Seconds 3
    Go 'https://www.youtube.com/watch?v=test'
    Start-Sleep -Seconds 2
    Check ((Title $p) -eq 'init:clean fetch:clean xhr:clean video:kept - Habrow') "YouTube ad data is removed ($(Title $p))"
    Keys '^+a'
    Start-Sleep -Seconds 4
    Check ((Title $p) -eq 'init:ads fetch:ads xhr:ads video:kept - Habrow') "allowing the site leaves it alone ($(Title $p))"
    Keys '^+a'
    Start-Sleep -Seconds 4
    Check ((Title $p) -eq 'init:clean fetch:clean xhr:clean video:kept - Habrow') "and blocking again works ($(Title $p))"
    Stop-Process -Id $p.Id
    Stop-Process -Id $server.Id
} finally {
    Set-Content $hosts $before -NoNewline
    Remove-Item "Cert:/LocalMachine/Root/$($trusted.Thumbprint)"
    ipconfig /flushdns | Out-Null
}
Start-Sleep -Seconds 5
}

# The real site, to see that the scriptlets do not break it. Not a check: from a
# build machine YouTube may ask for a sign-in, and shows no ads to compare.
$lists = "$env:HABROW_DATA_DIR/filters"
$env:HABROW_DATA_DIR = Join-Path $env:RUNNER_TEMP 'habrow-youtube-real'
New-Item -ItemType Directory -Force "$env:HABROW_DATA_DIR" | Out-Null
Copy-Item $lists "$env:HABROW_DATA_DIR/filters" -Recurse
Start-Browser 'https://www.youtube.com/watch?v=jNQXAC9IVRw'
Start-Sleep -Seconds 15
Write-Output "FEATURE note real YouTube window title: $(Title $p)"
Capture 'youtube-real'
Stop-Process -Id $p.Id
Start-Sleep -Seconds 3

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
