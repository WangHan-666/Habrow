# Idle CPU use of the browser and of its WebView2 processes, as percent of one core.
$ErrorActionPreference = 'Stop'
$env:HABROW_DATA_DIR = Join-Path $env:RUNNER_TEMP 'habrow-cpu'

function Tree($root) {
    $all = Get-CimInstance Win32_Process
    $ids = @($root)
    for ($i = 0; $i -lt $ids.Count; $i++) {
        $ids += @($all | Where-Object ParentProcessId -eq $ids[$i] | ForEach-Object ProcessId)
    }
    $ids
}

function Seconds($ids) {
    $total = 0.0
    foreach ($id in $ids) {
        $p = Get-Process -Id $id -ErrorAction SilentlyContinue
        if ($p) { $total += $p.TotalProcessorTime.TotalSeconds }
    }
    $total
}

function Measure-Idle($name, $url) {
    $start = @{ FilePath = 'target/release/habrow.exe'; PassThru = $true }
    if ($url) { $start.ArgumentList = $url }
    $p = Start-Process @start
    Start-Sleep -Seconds 40
    $children = @(Tree $p.Id | Where-Object { $_ -ne $p.Id })
    $own = Seconds @($p.Id); $web = Seconds $children
    Start-Sleep -Seconds 20
    $ownRate = ((Seconds @($p.Id)) - $own) / 20 * 100
    $webRate = ((Seconds $children) - $web) / 20 * 100
    $p.Refresh()
    Write-Output ("CPU {0}: habrow {1:N1}% (total {2:N1}s, {3:N0} MB), webview {4:N1}% ({5} processes)" -f `
        $name, $ownRate, (Seconds @($p.Id)), ($p.WorkingSet64 / 1MB), $webRate, $children.Count)
    foreach ($id in Tree $p.Id) { Stop-Process -Id $id -Force -ErrorAction SilentlyContinue }
    Start-Sleep -Seconds 3
}

Measure-Idle 'first start, new tab' $null
Measure-Idle 'second start, new tab' $null
Measure-Idle 'second start, example.com' 'https://example.com'

# A background tab that burns CPU, before and after it is paused.
Add-Type 'using System; using System.Runtime.InteropServices; public static class Win {
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowEx(IntPtr p, IntPtr a, string c, string t); }'
$busy = Join-Path $env:RUNNER_TEMP 'busy.html'
Set-Content $busy '<title>busy</title><script>setInterval(() => { const t = Date.now(); while (Date.now() - t < 500); }, 1000)</script>'
$env:HABROW_SUSPEND_SECS = '30'
$p = Start-Process 'target/release/habrow.exe' -ArgumentList ([Uri]$busy).AbsoluteUri -PassThru
Start-Sleep -Seconds 10
$p.Refresh()
$plus = [Win]::FindWindowEx($p.MainWindowHandle, [IntPtr]::Zero, 'Button', 'New tab')
[Win]::PostMessage($plus, 0xF5, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null
foreach ($phase in 'hidden', 'paused') {
    Start-Sleep -Seconds $(if ($phase -eq 'hidden') { 3 } else { 30 })
    $children = @(Tree $p.Id | Where-Object { $_ -ne $p.Id })
    $before = Seconds $children
    Start-Sleep -Seconds 15
    $rate = ((Seconds $children) - $before) / 15 * 100
    Write-Output ("CPU busy tab, {0}: webview {1:N1}%" -f $phase, $rate)
}
foreach ($id in Tree $p.Id) { Stop-Process -Id $id -Force -ErrorAction SilentlyContinue }
if ($rate -gt 5) { throw "a paused tab still uses $rate% CPU" }
