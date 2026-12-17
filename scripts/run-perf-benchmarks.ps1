[CmdletBinding()]
param(
    [string]$OutputJson = 'perf-results.json',
    [string]$OutputSummary = 'perf-summary.md',
    [string]$BinaryPath = 'target\release\win-tweak-tool.exe',
    [int]$WarmupIterations = 2,
    [int]$WarmStartupIterations = 10
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false

function Round4([double]$Value) {
    return [Math]::Round($Value, 4)
}

function Compute-Stats([double[]]$Samples) {
    if (-not $Samples -or $Samples.Count -eq 0) {
        throw 'Compute-Stats requires at least one sample'
    }
    $sorted = [double[]]($Samples | Sort-Object)
    $n = $sorted.Count
    $min = $sorted[0]
    $max = $sorted[$n - 1]
    $sum = 0.0
    foreach ($v in $sorted) { $sum += $v }
    $mean = $sum / $n
    if (($n % 2) -eq 1) {
        $median = $sorted[[int]($n / 2)]
    } else {
        $median = ($sorted[($n / 2) - 1] + $sorted[$n / 2]) / 2.0
    }
    $p95Idx = [Math]::Max(0, [Math]::Min($n - 1, [int][Math]::Ceiling(0.95 * $n) - 1))
    $p95 = $sorted[$p95Idx]

    return [ordered]@{
        sample_count = $n
        median       = Round4 $median
        p95          = Round4 $p95
        min          = Round4 $min
        max          = Round4 $max
        mean         = Round4 $mean
    }
}

function Invoke-CliCheckTimed([string]$Exe) {
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    $out = & $Exe --check --json 2>&1 | Out-String
    $code = $LASTEXITCODE
    $sw.Stop()

    if ($code -ne 0) {
        throw "win-tweak-tool.exe --check --json failed with exit code $code`n$out"
    }
    $parsed = $out | ConvertFrom-Json
    if ($parsed.Success -ne $true) {
        throw "win-tweak-tool.exe --check --json returned Success != true`n$out"
    }
    return $sw.Elapsed.TotalMilliseconds
}

function Get-RunnerEnvironment {
    $osCaption = [System.Environment]::OSVersion.VersionString
    $osBuild = ''
    $cpuModel = 'Unknown'
    $physicalCores = 0
    $logicalCores = [System.Environment]::ProcessorCount
    $totalRamMb = 0

    try {
        $os = Get-CimInstance -ClassName Win32_OperatingSystem -ErrorAction Stop
        $osCaption = "$($os.Caption) ($($os.Version), Build $($os.BuildNumber))"
        $osBuild = "$($os.BuildNumber)"
    } catch { }

    try {
        $cpus = @(Get-CimInstance -ClassName Win32_Processor -ErrorAction Stop)
        if ($cpus.Count -gt 0) {
            $cpuModel = ($cpus[0].Name).Trim()
            $physicalCores = ($cpus | Measure-Object -Property NumberOfCores -Sum).Sum
            $logicalCores = ($cpus | Measure-Object -Property NumberOfLogicalProcessors -Sum).Sum
        }
    } catch { }

    try {
        $cs = Get-CimInstance -ClassName Win32_ComputerSystem -ErrorAction Stop
        $totalRamMb = [int64][Math]::Round($cs.TotalPhysicalMemory / 1MB)
    } catch { }

    $rustVersion = (& rustc --version 2>&1 | Out-String).Trim()
    $gitSha = if ($env:GITHUB_SHA) { $env:GITHUB_SHA } else { (& git rev-parse HEAD 2>&1 | Out-String).Trim() }
    $gitRef = if ($env:GITHUB_REF_NAME) { $env:GITHUB_REF_NAME } else { (& git rev-parse --abbrev-ref HEAD 2>&1 | Out-String).Trim() }

    return [ordered]@{
        os             = $osCaption
        os_build       = $osBuild
        cpu_model      = $cpuModel
        physical_cores = [int]$physicalCores
        logical_cores  = [int]$logicalCores
        total_ram_mb   = [int64]$totalRamMb
        rust_version   = $rustVersion
        target_triple  = 'x86_64-pc-windows-msvc'
        build_profile  = 'release'
        git_sha        = $gitSha
        git_ref        = $gitRef
        runner_os      = if ($env:RUNNER_OS) { $env:RUNNER_OS } else { 'Windows' }
        runner_arch    = if ($env:RUNNER_ARCH) { $env:RUNNER_ARCH } else { 'X64' }
    }
}

$resolvedBinary = (Resolve-Path -Path $BinaryPath).Path
Write-Host "Using release binary: $resolvedBinary"

$allMetrics = [System.Collections.Generic.List[object]]::new()

# 1. Actual application cold startup (MUST be the very first invocation of the release binary)
Write-Host 'Measuring actual_app cold startup (win-tweak-tool.exe --check --json)...'
$coldMs = Invoke-CliCheckTimed -Exe $resolvedBinary
$allMetrics.Add([ordered]@{
    id               = 'app_cold_startup_cli_check_ms'
    category         = 'startup'
    name             = 'App cold startup (win-tweak-tool.exe --check --json)'
    unit             = 'ms'
    measurement_kind = 'actual_app'
    cold_warm        = 'cold'
    status           = 'measured'
    notes            = 'First process invocation of compiled release win-tweak-tool.exe --check --json.'
    stats            = Compute-Stats -Samples @($coldMs)
})
Write-Host ("  cold startup: {0:F2} ms" -f $coldMs)

# 2. Actual application warm startup (strictly separated from cold run)
Write-Host "Measuring actual_app warm startup ($WarmupIterations warmup + $WarmStartupIterations measured)..."
for ($w = 0; $w -lt $WarmupIterations; $w++) {
    $null = Invoke-CliCheckTimed -Exe $resolvedBinary
}
$warmSamples = [System.Collections.Generic.List[double]]::new()
for ($i = 0; $i -lt $WarmStartupIterations; $i++) {
    $warmSamples.Add((Invoke-CliCheckTimed -Exe $resolvedBinary))
}
$warmStats = Compute-Stats -Samples $warmSamples.ToArray()
$allMetrics.Add([ordered]@{
    id               = 'app_warm_startup_cli_check_ms'
    category         = 'startup'
    name             = 'App warm startup (win-tweak-tool.exe --check --json)'
    unit             = 'ms'
    measurement_kind = 'actual_app'
    cold_warm        = 'warm'
    status           = 'measured'
    notes            = "Release win-tweak-tool.exe --check --json ($WarmupIterations warmup + $WarmStartupIterations measured)."
    stats            = $warmStats
})
Write-Host ("  warm startup: median={0:F2} ms, p95={1:F2} ms (n={2})" -f $warmStats.median, $warmStats.p95, $warmStats.sample_count)

# 3. Core engine release benchmark suite
$tempDir = Join-Path ([System.IO.Path]::GetTempPath()) ("win-tweak-perf-" + [Guid]::NewGuid().ToString('N'))
$null = New-Item -ItemType Directory -Path $tempDir -Force
$coreOut = Join-Path $tempDir 'core-perf.json'
$guiOut = Join-Path $tempDir 'gui-perf.json'

try {
    Write-Host 'Running core release benchmark suite (win-tweak-core::ci_perf_suite)...'
    $env:WIN_TWEAK_CORE_PERF_OUT = $coreOut
    & cargo test --release --locked -p win-tweak-core --test ci_perf_suite -- --ignored --nocapture
    if ($LASTEXITCODE -ne 0) {
        throw "ci_perf_suite failed with exit code $LASTEXITCODE"
    }
    if (-not (Test-Path $coreOut)) {
        throw "Expected core perf JSON not found: $coreOut"
    }
    $coreMetrics = @(Get-Content -Raw -Path $coreOut | ConvertFrom-Json)
    foreach ($m in $coreMetrics) {
        $allMetrics.Add($m)
    }

    Write-Host 'Running GUI headless release benchmark suite (win-tweak-gui::gui_perf_suite)...'
    $env:WIN_TWEAK_GUI_PERF_OUT = $guiOut
    & cargo test --release --locked -p win-tweak-gui --test gui_perf_suite -- --ignored --nocapture
    if ($LASTEXITCODE -ne 0) {
        throw "gui_perf_suite failed with exit code $LASTEXITCODE"
    }
    if (-not (Test-Path $guiOut)) {
        throw "Expected GUI perf JSON not found: $guiOut"
    }
    $guiMetrics = @(Get-Content -Raw -Path $guiOut | ConvertFrom-Json)
    foreach ($m in $guiMetrics) {
        $allMetrics.Add($m)
    }
} finally {
    Remove-Item Env:WIN_TWEAK_CORE_PERF_OUT -ErrorAction SilentlyContinue
    Remove-Item Env:WIN_TWEAK_GUI_PERF_OUT -ErrorAction SilentlyContinue
    Remove-Item -Path $tempDir -Recurse -Force -ErrorAction SilentlyContinue
}

$envInfo = Get-RunnerEnvironment
$result = [ordered]@{
    schema_version   = 1
    generated_at_utc = (Get-Date).ToUniversalTime().ToString('yyyy-MM-ddTHH:mm:ssZ')
    environment      = $envInfo
    metrics          = $allMetrics.ToArray()
}

$jsonText = $result | ConvertTo-Json -Depth 8
$utf8NoBom = New-Object System.Text.UTF8Encoding($false)
[System.IO.File]::WriteAllText((Join-Path $PWD $OutputJson), $jsonText, $utf8NoBom)
Write-Host "Wrote structured benchmark results to $OutputJson"

# Build Markdown summary
$sb = [System.Text.StringBuilder]::new()
[void]$sb.AppendLine('## Windows CI Performance Benchmarks (Release)')
[void]$sb.AppendLine('')
[void]$sb.AppendLine('### Runner & Build Environment')
[void]$sb.AppendLine('| Property | Value |')
[void]$sb.AppendLine('| --- | --- |')
[void]$sb.AppendLine("| OS | $($envInfo.os) |")
[void]$sb.AppendLine("| CPU | $($envInfo.cpu_model) ($($envInfo.logical_cores) logical / $($envInfo.physical_cores) physical cores) |")
[void]$sb.AppendLine("| Total RAM | $($envInfo.total_ram_mb) MB |")
[void]$sb.AppendLine("| Rust | $($envInfo.rust_version) |")
[void]$sb.AppendLine("| Target / Profile | ``$($envInfo.target_triple)`` / ``$($envInfo.build_profile)`` |")
[void]$sb.AppendLine("| Git SHA | ``$($envInfo.git_sha)`` ($($envInfo.git_ref)) |")
[void]$sb.AppendLine("| Timestamp (UTC) | $($result.generated_at_utc) |")
[void]$sb.AppendLine('')

[void]$sb.AppendLine('### Measured Metrics')
[void]$sb.AppendLine('| Metric | Kind | Cold/Warm | Median | P95 | Min - Max | Samples | Unit |')
[void]$sb.AppendLine('| --- | --- | --- | ---: | ---: | ---: | ---: | --- |')
foreach ($m in $allMetrics) {
    if ($m.status -eq 'measured' -and $null -ne $m.stats) {
        $s = $m.stats
        $medStr = '{0:F4}' -f [double]$s.median
        $p95Str = '{0:F4}' -f [double]$s.p95
        $rangeStr = '{0:F4} - {1:F4}' -f [double]$s.min, [double]$s.max
        [void]$sb.AppendLine("| $($m.name) (``$($m.id)``) | ``$($m.measurement_kind)`` | ``$($m.cold_warm)`` | $medStr | $p95Str | $rangeStr | $($s.sample_count) | $($m.unit) |")
    }
}
[void]$sb.AppendLine('')

$unavailable = @($allMetrics | Where-Object { $_.status -ne 'measured' })
if ($unavailable.Count -gt 0) {
    [void]$sb.AppendLine('### Unavailable Metrics (Headless Runner Limitations)')
    [void]$sb.AppendLine('| Metric | Kind | Cold/Warm | Reason |')
    [void]$sb.AppendLine('| --- | --- | --- | --- |')
    foreach ($u in $unavailable) {
        $reason = if ($u.PSObject.Properties['reason'] -and $u.reason) { $u.reason } else { 'Unavailable on this runner' }
        [void]$sb.AppendLine("| $($u.name) (``$($u.id)``) | ``$($u.measurement_kind)`` | ``$($u.cold_warm)`` | $reason |")
    }
    [void]$sb.AppendLine('')
}

$summaryText = $sb.ToString()
[System.IO.File]::WriteAllText((Join-Path $PWD $OutputSummary), $summaryText, $utf8NoBom)
Write-Host "Wrote Markdown summary to $OutputSummary"

if ($env:GITHUB_STEP_SUMMARY) {
    Add-Content -Path $env:GITHUB_STEP_SUMMARY -Value $summaryText -Encoding utf8
    Write-Host "Appended summary to GITHUB_STEP_SUMMARY"
}
