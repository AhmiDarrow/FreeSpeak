# CI smoke test for the built (and optionally installed) Windows app.
# Starts first-run logic with no window and fails if the process does not exit 0.
param(
  [Parameter(Mandatory = $true)]
  [string]$Exe,
  [string]$HomeDir = "",
  [int]$TimeoutMs = 60000
)
$ErrorActionPreference = "Stop"
$env:FREESPEAK_CI_QUIET = "1"
if (-not (Test-Path $Exe)) {
  throw "FreeSpeak.exe not found: $Exe"
}
if (-not $HomeDir) {
  $HomeDir = Join-Path $env:RUNNER_TEMP "freespeak-smoke-$(Get-Random)"
}
New-Item -ItemType Directory -Force -Path $HomeDir | Out-Null
$env:FREESPEAK_GUI = "none"
$env:FREESPEAK_AUDIO = "null"
Write-Host "Smoke testing $Exe --smoke --data $HomeDir"
$proc = Start-Process -FilePath $Exe `
  -ArgumentList @("--smoke", "--data", $HomeDir) `
  -WorkingDirectory (Split-Path $Exe) `
  -PassThru `
  -WindowStyle Hidden
if (-not $proc) { throw "Failed to start $Exe" }
if (-not $proc.WaitForExit($TimeoutMs)) {
  try { $proc.Kill() } catch {}
  throw "FreeSpeak.exe --smoke timed out after ${TimeoutMs}ms"
}
if ($proc.ExitCode -ne 0) {
  throw "FreeSpeak.exe --smoke exited with code $($proc.ExitCode)"
}
Write-Host "Smoke test passed (exit 0)."

$pairDir = Join-Path $HomeDir "pair"
New-Item -ItemType Directory -Force -Path $pairDir | Out-Null
$env:FREESPEAK_AUDIO = "synthetic"
Write-Host "Pair-smoke testing $Exe --pair-smoke --data $pairDir"
$pairTimeout = [Math]::Max($TimeoutMs, 180000)
$proc = Start-Process -FilePath $Exe `
  -ArgumentList @("--pair-smoke", "--data", $pairDir) `
  -WorkingDirectory (Split-Path $Exe) `
  -PassThru `
  -WindowStyle Hidden
if (-not $proc) { throw "Failed to start $Exe --pair-smoke" }
if (-not $proc.WaitForExit($pairTimeout)) {
  try { $proc.Kill() } catch {}
  throw "FreeSpeak.exe --pair-smoke timed out after ${pairTimeout}ms"
}
if ($proc.ExitCode -ne 0) {
  $log = Join-Path $pairDir "pair-smoke.txt"
  if (Test-Path $log) { Get-Content $log | Write-Host }
  throw "FreeSpeak.exe --pair-smoke exited with code $($proc.ExitCode)"
}
$report = Join-Path $pairDir "pair-smoke.txt"
if (-not (Test-Path $report)) { throw "pair-smoke.txt was not written" }
$text = Get-Content $report -Raw
Write-Host $text
if ($text -notmatch 'voice_sent=(\d+)\s+voice_recv=(\d+)') {
  throw "pair-smoke report is missing voice_sent/voice_recv"
}
$sent = [int]$Matches[1]
$recv = [int]$Matches[2]
if ($sent -lt 20 -or $recv -lt 18) {
  throw "voice gate failed: sent=$sent recv=$recv (need sent>=20 recv>=18)"
}
Write-Host "Pair-smoke passed (exit 0), voice $recv/$sent."

$twoDir = Join-Path $HomeDir "twopc"
New-Item -ItemType Directory -Force -Path $twoDir | Out-Null
Write-Host "Two-PC smoke testing $Exe --two-pc-smoke --data $twoDir"
$twoTimeout = [Math]::Max($TimeoutMs, 180000)
$proc = Start-Process -FilePath $Exe `
  -ArgumentList @("--two-pc-smoke", "--data", $twoDir) `
  -WorkingDirectory (Split-Path $Exe) `
  -PassThru `
  -WindowStyle Hidden
if (-not $proc) { throw "Failed to start $Exe --two-pc-smoke" }
if (-not $proc.WaitForExit($twoTimeout)) {
  try { $proc.Kill() } catch {}
  throw "FreeSpeak.exe --two-pc-smoke timed out after ${twoTimeout}ms"
}
if ($proc.ExitCode -ne 0) {
  $log = Join-Path $twoDir "two-pc-smoke.txt"
  if (Test-Path $log) { Get-Content $log | Write-Host }
  throw "FreeSpeak.exe --two-pc-smoke exited with code $($proc.ExitCode)"
}
$twoReport = Join-Path $twoDir "two-pc-smoke.txt"
if (-not (Test-Path $twoReport)) { throw "two-pc-smoke.txt was not written" }
$twoText = Get-Content $twoReport -Raw
Write-Host $twoText
if ($twoText -notmatch 'friend_dm=2') {
  throw "two-pc-smoke report is missing friend_dm=2"
}
Write-Host "Two-PC smoke passed (exit 0)."
