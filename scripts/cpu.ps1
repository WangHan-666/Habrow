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
