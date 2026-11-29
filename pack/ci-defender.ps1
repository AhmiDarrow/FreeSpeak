# Scan built FreeSpeak binaries with Microsoft Defender, and optionally launch
# a short-lived host under real-time protection for a runtime watch.
param(
    [Parameter(Mandatory = $true)]
    [string[]]$Path,
    [string]$LaunchExe = "",
    [int]$RuntimeSeconds = 0,
    [string]$HomeDir = ""
)

$ErrorActionPreference = "Stop"
$env:FREESPEAK_CI_QUIET = "1"

function Get-MpCmd {
    $candidates = @(
        "${env:ProgramFiles}\Windows Defender\MpCmdRun.exe",
        "${env:ProgramFiles}\Microsoft\Windows Defender\MpCmdRun.exe",
        "${env:ProgramFiles(x86)}\Windows Defender\MpCmdRun.exe"
    )
    foreach ($c in $candidates) {
        if (Test-Path $c) { return $c }
    }
    throw "MpCmdRun.exe was not found; cannot run the Defender scan."
}

function Get-ThreatSnapshot {
    $detections = @()
    try { $detections = @(Get-MpThreatDetection -ErrorAction SilentlyContinue) } catch { $detections = @() }
    $threats = @()
    try { $threats = @(Get-MpThreat -ErrorAction SilentlyContinue) } catch { $threats = @() }
    return [pscustomobject]@{ Detections = $detections; Threats = $threats }
}

function Get-DetectionKey($d) {
    return ("{0}|{1}|{2}" -f $d.ThreatID, $d.InitialDetectionTime, (@($d.Resources) -join ","))
}

# Self-hosted runners are real PCs with their own Defender history, so
# only detections that appear after this script starts count. The test
# suite never writes EICAR to disk, so any new detection fails the gate.
function Get-NewDetections($snapshot) {
    $out = @()
    foreach ($d in $snapshot.Detections) {
        if ($script:BaselineKeys.ContainsKey((Get-DetectionKey $d))) { continue }
        $out += $d
    }
    return $out
}

function Format-Threats($snapshot) {
    $lines = @()
    foreach ($d in (Get-NewDetections $snapshot)) {
        $res = @($d.Resources) -join ", "
        $lines += ("detection Id={0} Time={1} Resources={2}" -f $d.ThreatID, $d.InitialDetectionTime, $res)
    }
    if (-not $lines) { return "(no new detections)" }
    return ($lines -join "`n")
}

function Test-IsFreeSpeakRelated($snapshot, [string[]]$needles) {
    foreach ($d in (Get-NewDetections $snapshot)) {
        $blob = ((@($d.Resources) -join ", ") + " " + $d.ThreatName).ToLowerInvariant()
        foreach ($n in $needles) {
            if ($n -and $blob.Contains($n.ToLowerInvariant())) { return $true }
        }
    }
    return $false
}

$mp = Get-MpCmd
Write-Host "Using $mp"

try {
    Write-Host "Updating Defender signatures..."
    & $mp -SignatureUpdate | Out-Host
} catch {
    Write-Warning "Signature update failed: $_"
}
try {
    Update-MpSignature -ErrorAction SilentlyContinue
} catch {}

try {
    Set-MpPreference -DisableRealtimeMonitoring $false -ErrorAction SilentlyContinue
} catch {}

$before = Get-ThreatSnapshot
$script:BaselineKeys = @{}
foreach ($d in $before.Detections) { $script:BaselineKeys[(Get-DetectionKey $d)] = $true }
Write-Host ("Ignoring {0} Defender detections that predate this check." -f $script:BaselineKeys.Count)

foreach ($item in $Path) {
    if (-not (Test-Path $item)) { throw "Defender scan path missing: $item" }
    $full = (Resolve-Path $item).Path
    Write-Host "MpCmdRun -Scan -ScanType 3 -File $full"
    & $mp -Scan -ScanType 3 -File $full
    $code = $LASTEXITCODE
    Write-Host "Defender scan exit code $code for $full"
    if ($code -eq 2) {
        throw "Microsoft Defender reported a threat in $full"
    }
    if ($code -ne 0) {
        throw "Microsoft Defender scan failed for $full with exit code $code"
    }
}

$afterScan = Get-ThreatSnapshot
Write-Host "Threats after static scan:`n$(Format-Threats $afterScan)"
$needles = @("FreeSpeak", "FreeSpeak.exe", "FreeSpeakSetup.exe")
$needles += @($Path | ForEach-Object { try { (Resolve-Path $_).Path } catch { $_ } })
if (Test-IsFreeSpeakRelated $afterScan $needles) {
    throw "Microsoft Defender listed a FreeSpeak file after the static scan:`n$(Format-Threats $afterScan)"
}

if ($LaunchExe) {
    if (-not (Test-Path $LaunchExe)) { throw "Launch exe missing: $LaunchExe" }
    if ($RuntimeSeconds -le 0) { $RuntimeSeconds = 60 }
    $exe = (Resolve-Path $LaunchExe).Path
    if (-not $HomeDir) {
        $HomeDir = Join-Path $env:RUNNER_TEMP "freespeak-defender-runtime"
    }
    New-Item -ItemType Directory -Force -Path $HomeDir | Out-Null
    $env:FREESPEAK_AUDIO = "null"
    Write-Host "Runtime watch: launching $exe host for $RuntimeSeconds seconds under real-time protection"
    $proc = Start-Process -FilePath $exe -ArgumentList @("host", "--data", $HomeDir, "--bind", "127.0.0.1:17420") -PassThru
    try {
        $deadline = (Get-Date).AddSeconds($RuntimeSeconds)
        while ((Get-Date) -lt $deadline) {
            Start-Sleep -Seconds 5
            $live = Get-ThreatSnapshot
            if (Test-IsFreeSpeakRelated $live $needles) {
                throw "Microsoft Defender flagged FreeSpeak during the runtime watch:`n$(Format-Threats $live)"
            }
            if ($proc.HasExited -and $proc.ExitCode -ne 0) {
                Write-Warning "FreeSpeak exited early with code $($proc.ExitCode)"
                break
            }
        }
    } finally {
        Get-Process -Name "FreeSpeak" -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
        if ($proc -and -not $proc.HasExited) {
            Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue
        }
        Start-Sleep -Seconds 8
    }
    $afterRun = Get-ThreatSnapshot
    Write-Host "Threats after runtime watch:`n$(Format-Threats $afterRun)"
    if (Test-IsFreeSpeakRelated $afterRun $needles) {
        throw "Microsoft Defender flagged FreeSpeak after the runtime watch:`n$(Format-Threats $afterRun)"
    }
}

Write-Host "Defender checks passed."
