# Opens the window several times and reports how long it took until the first frame.
# Fails if a start does not end by itself with exit code 0 and a first frame.
param(
    [Parameter(Mandatory)] [string] $Exe,
    [int] $Runs = 10,
    [int] $TimeoutSeconds = 90
)
$ErrorActionPreference = 'Stop'
$Exe = (Resolve-Path $Exe).Path
$out = New-TemporaryFile
$err = New-TemporaryFile
$failed = 0

$rows = foreach ($run in 1..$Runs) {
    $process = Start-Process $Exe '--startup-bench' -PassThru -RedirectStandardOutput $out -RedirectStandardError $err
    # Without a cached handle, ExitCode stays empty.
    $null = $process.Handle
    if (-not $process.WaitForExit($TimeoutSeconds * 1000)) {
        $process.Kill()
        Write-Host "Start ${run}: still running after $TimeoutSeconds s"
        $failed++
        continue
    }
    $text = "$(Get-Content $out -Raw)".Trim()
    $result = if ($text) { $text | ConvertFrom-Json }
    if ($process.ExitCode -ne 0 -or -not $result -or -not $result.ms.FirstFrame) {
        Write-Host "Start ${run}: exit code $($process.ExitCode), output: $text $(Get-Content $err -Raw)"
        $failed++
        continue
    }
    [pscustomobject]@{
        Run = $run
        Arch = $result.arch
        Rendering = $result.rendering
        'Main (ms)' = [math]::Round($result.ms.Main)
        'Attached (ms)' = [math]::Round($result.ms.Attached)
        'First frame (ms)' = [math]::Round($result.ms.FirstFrame)
    }
}

$rows | Format-Table -AutoSize | Out-String | Write-Host
if ($rows) {
    $times = @($rows.'First frame (ms)' | Sort-Object)
    $line = "First frame on $($rows[0].Arch): median $($times[[math]::Floor(($times.Count - 1) / 2)]) ms, worst $($times[-1]) ms, $($rows.Count) starts, drawing: $(($rows.Rendering | Sort-Object -Unique) -join ', ')"
    Write-Host $line
    if ($env:GITHUB_STEP_SUMMARY) { Add-Content $env:GITHUB_STEP_SUMMARY $line }
}
Remove-Item $out, $err
if ($failed) {
    Write-Host "$failed of $Runs starts failed"
    exit 1
}
