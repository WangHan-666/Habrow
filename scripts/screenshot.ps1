# Captures the release build in both themes so the UI can be reviewed from CI.
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing, System.Windows.Forms
Add-Type 'using System; using System.Runtime.InteropServices; public static class Win {
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int c);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h); }'
New-Item -ItemType Directory -Force screenshots | Out-Null
$theme = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize'
New-Item -Path $theme -Force | Out-Null
$env:HABROW_DATA_DIR = Join-Path $env:RUNNER_TEMP 'habrow-shots'

function Capture($name, $url) {
    $start = @{ FilePath = 'target/release/habrow.exe'; PassThru = $true }
    if ($url) { $start.ArgumentList = $url }
    $p = Start-Process @start
    Start-Sleep -Seconds 12
    $p.Refresh()
    [Win]::ShowWindow($p.MainWindowHandle, 3) | Out-Null
    [Win]::SetForegroundWindow($p.MainWindowHandle) | Out-Null
    Start-Sleep -Seconds 3
    $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
    $bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
    [System.Drawing.Graphics]::FromImage($bmp).CopyFromScreen(0, 0, 0, 0, $bmp.Size)
    $bmp.Save("screenshots/$name.png")
    Stop-Process -Id $p.Id
    Start-Sleep -Seconds 2
}

foreach ($light in 1, 0) {
    Set-ItemProperty $theme AppsUseLightTheme $light -Type DWord
    $mode = if ($light) { 'light' } else { 'dark' }
    Capture "newtab-$mode" $null
    Capture "page-$mode" 'https://example.com'
}
