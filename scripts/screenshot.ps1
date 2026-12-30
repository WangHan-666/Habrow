# Drives the release build like a user, checks the layout and captures it.
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing, System.Windows.Forms
Add-Type 'using System; using System.Runtime.InteropServices;
public struct RECT { public int Left, Top, Right, Bottom; }
public struct POINT { public int X, Y; }
public static class Win {
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowEx(IntPtr p, IntPtr a, string c, string t);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr h, ref POINT p);
}'
New-Item -ItemType Directory -Force screenshots | Out-Null
$env:HABROW_DATA_DIR = Join-Path $env:RUNNER_TEMP 'habrow-shots'
New-Item -ItemType Directory -Force $env:HABROW_DATA_DIR | Out-Null

function Start-Browser($url) {
    $start = @{ FilePath = 'target/release/habrow.exe'; PassThru = $true }
    if ($url) { $start.ArgumentList = $url }
    $script:p = Start-Process @start
    Start-Sleep -Seconds 10
    $script:p.Refresh()
    $script:window = $script:p.MainWindowHandle
    [Win]::SetForegroundWindow($script:window) | Out-Null
}

function Button($name) {
    $h = [Win]::FindWindowEx($script:window, [IntPtr]::Zero, 'Button', $name)
    if ($h -eq [IntPtr]::Zero) { throw "no button named $name" }
    $h
}

function Click($name) {
    [Win]::PostMessage((Button $name), 0xF5, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null
    Start-Sleep -Seconds 2
}

# The Close button must sit at the right edge of the window, whatever its size.
function Assert-Layout($when) {
    $client = New-Object RECT
    [Win]::GetClientRect($script:window, [ref]$client) | Out-Null
    $corner = New-Object POINT; $corner.X = $client.Right
    [Win]::ClientToScreen($script:window, [ref]$corner) | Out-Null
    $close = New-Object RECT
    [Win]::GetWindowRect((Button 'Close'), [ref]$close) | Out-Null
    if ($close.Right -ne $corner.X) { throw "$when : layout is stale, Close ends at $($close.Right), window at $($corner.X)" }
    Write-Output "layout ok $when (width $($client.Right))"
}

function Capture($name) {
    $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
    $bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
    [System.Drawing.Graphics]::FromImage($bmp).CopyFromScreen(0, 0, 0, 0, $bmp.Size)
    $bmp.Save("screenshots/$name.png")
}

Start-Browser 'https://example.com'
Assert-Layout 'at start'
Click 'Maximize'
Assert-Layout 'after maximize'
Click 'Restore'
Assert-Layout 'after restore'
Click 'Maximize'
Assert-Layout 'after second maximize'
# Ctrl+D now asks first; Enter saves, so the new tab page has a tile to show.
[System.Windows.Forms.SendKeys]::SendWait('^d')
Start-Sleep -Seconds 1
Capture 'bookmark-dialog'
[System.Windows.Forms.SendKeys]::SendWait('{ENTER}')
Start-Sleep -Seconds 1
Click 'Settings and more'
[System.Windows.Forms.SendKeys]::SendWait('{UP}{UP}{RIGHT}')
Start-Sleep -Seconds 1
Capture 'menu'
[System.Windows.Forms.SendKeys]::SendWait('{ESC}{ESC}')
Click 'Downloads'
Capture 'downloads'
Stop-Process -Id $p.Id
Start-Sleep -Seconds 2

Set-Content (Join-Path $env:HABROW_DATA_DIR 'settings.txt') "theme=Dark"
Start-Browser $null
Click 'Maximize'
Assert-Layout 'new tab page maximized'
Capture 'newtab-dark'
Click 'Settings and more'
[System.Windows.Forms.SendKeys]::SendWait('{UP}{UP}{UP}{ENTER}')
Start-Sleep -Seconds 2
Capture 'settings-dark'
Click 'Appearance'
Click 'Light'
Capture 'settings-light'
# A pixel of the empty page shows whether the theme was really applied.
$shot = [System.Drawing.Bitmap]::FromFile((Resolve-Path 'screenshots/settings-light.png'))
$pixel = $shot.GetPixel(600, 600)
$shot.Dispose()
if ($pixel.R -lt 200) { throw "light theme not applied: background is $($pixel.R),$($pixel.G),$($pixel.B)" }
Write-Output "theme ok: background $($pixel.R),$($pixel.G),$($pixel.B)"
Stop-Process -Id $p.Id

# Small copies in the log, for reviewers who cannot download artifacts.
$codec = [System.Drawing.Imaging.ImageCodecInfo]::GetImageEncoders() | Where-Object MimeType -eq 'image/jpeg'
$quality = New-Object System.Drawing.Imaging.EncoderParameters 1
$quality.Param[0] = New-Object System.Drawing.Imaging.EncoderParameter ([System.Drawing.Imaging.Encoder]::Quality, [long]70)
foreach ($file in Get-ChildItem screenshots/*.png) {
    $image = [System.Drawing.Image]::FromFile($file.FullName)
    $stream = New-Object System.IO.MemoryStream
    $image.Save($stream, $codec, $quality)
    $image.Dispose()
    $data = [Convert]::ToBase64String($stream.ToArray())
    for ($i = 0; $i -lt $data.Length; $i += 2000) {
        Write-Output "IMG $($file.BaseName) $($data.Substring($i, [Math]::Min(2000, $data.Length - $i)))"
    }
}
