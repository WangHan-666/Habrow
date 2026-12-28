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
