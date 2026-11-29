# End-to-end auto-update on Windows.
# Phase 1: install v(Old), serve this build from a local HTTP listener, run
# the old --apply-update, confirm the new build installed, pinned, and that
# user data is byte-identical.
# Phase 2: the in-app updater, run from the test baseline (progress bar, hidden Setup,
# self-close, Setup relaunch): no foreign windows, relaunch on the installed
# version, identical user-data snapshot, resume state picked up.
param(
    [Parameter(Mandatory = $true)]
    [string]$OldSetup,
    [Parameter(Mandatory = $true)]
    [string]$NewSetup,
    [Parameter(Mandatory = $true)]
    [string]$NewSums,
    [Parameter(Mandatory = $true)]
    [string]$NewVersion,
    [string]$OldVersion = "0.1.0"
)

$ErrorActionPreference = "Stop"
$env:FREESPEAK_CI_QUIET = "1"
. (Join-Path $PSScriptRoot "ci-install-marker.ps1")

function Write-Log([string]$Message) {
    Write-Host ("[{0}] {1}" -f (Get-Date).ToString("s"), $Message)
}

function Get-InstalledExe {
    foreach ($c in @(
        "C:\Program Files\FreeSpeak\FreeSpeak.exe",
        (Join-Path $env:LOCALAPPDATA "Programs\FreeSpeak\FreeSpeak.exe")
    )) {
        if (Test-Path $c) { return $c }
    }
    return $null
}

function Get-Uninstaller {
    foreach ($c in @(
        "C:\Program Files\FreeSpeak\unins000.exe",
        (Join-Path $env:LOCALAPPDATA "Programs\FreeSpeak\unins000.exe")
    )) {
        if (Test-Path $c) { return $c }
    }
    return $null
}

function Wait-SetupIdle {
    # An Inno uninstaller re-launches itself from %TEMP% (_iu*.tmp) and the
    # first process returns at once; wait for it, and for any FreeSpeak, to
    # finish so the next Setup does not find files in use.
    $deadline = (Get-Date).AddSeconds(90)
    while ((Get-Date) -lt $deadline) {
        $busy = @(Get-Process -ErrorAction SilentlyContinue | Where-Object {
            $_.ProcessName -like '_iu*' -or $_.ProcessName -like 'unins0*' -or $_.ProcessName -like 'FreeSpeakSetup*' -or $_.ProcessName -eq 'FreeSpeak'
        })
        if ($busy.Count -eq 0) { return }
        $busy | Where-Object { $_.ProcessName -eq 'FreeSpeak' } | ForEach-Object { try { Stop-Process -Id $_.Id -Force } catch {} }
        Start-Sleep -Seconds 1
    }
    Write-Log "warning: setup/uninstall processes still running after 90s"
}

# Hash every user-data file. Runtime-only files (instance lock/port,
# the one-shot resume/test flags, logs) are left out; everything else
# (settings, identity and MLS keys, spaces, friends, roles, bots) must be
# byte-identical across an update.
function Get-DataSnapshot([string]$Dir) {
    if (-not (Test-Path $Dir)) { return @() }
    $root = (Resolve-Path $Dir).Path.TrimEnd('\')
    Get-ChildItem -Path $root -Recurse -File -Force -ErrorAction SilentlyContinue | Where-Object {
        $_.Name -notmatch '^(instance\.port|update-resume\.txt|test-auto-update\.flag|last-launch-error\.txt|e2e-argv\.txt)$' -and
        $_.Extension -notmatch '^\.(lock|sock|log)$'
    } | Sort-Object FullName | ForEach-Object {
        $rel = $_.FullName.Substring($root.Length + 1)
        "{0}={1}" -f $rel, (Get-FileHash -Algorithm SHA256 -Path $_.FullName).Hash
    }
}

function Assert-SameSnapshot($Before, $After, [string]$What) {
    $diff = Compare-Object -ReferenceObject @($Before) -DifferenceObject @($After)
    if ($diff) {
        $diff | ForEach-Object { Write-Host ("  {0} {1}" -f $_.SideIndicator, $_.InputObject) }
        throw "user data changed across $What (<= before only, => after only)"
    }
    Write-Log ("User data identical across {0} ({1} files)" -f $What, @($Before).Count)
}

function Install-Setup([string]$Setup) {
    for ($attempt = 1; $attempt -le 2; $attempt++) {
        Wait-SetupIdle
        $log = Join-Path $env:TEMP ("freespeak-setup-" + [guid]::NewGuid().ToString() + ".log")
        Write-Log "Silent install $Setup (attempt $attempt)"
        Add-CiInstallPending
        try {
            $p = Start-Process -FilePath $Setup -ArgumentList @(
                "/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/CLOSEAPPLICATIONS",
                "/TASKS=desktopicon", "/LOG=$log"
            ) -Wait -PassThru
        } finally {
            Sync-CiInstalls
        }
        if ($p.ExitCode -eq 0) { break }
        if (Test-Path $log) { Get-Content $log -Tail 40 | ForEach-Object { Write-Log "setup log: $_" } }
        if ($attempt -eq 2) { throw "Silent install failed with exit $($p.ExitCode): $Setup" }
        Start-Sleep -Seconds 5
    }
    $exe = Get-InstalledExe
    if (-not $exe) { throw "FreeSpeak.exe not found after installing $Setup" }
    return $exe
}

function Uninstall-FreeSpeak {
    $unins = Get-Uninstaller
    if (-not $unins) { return }
    Write-Log "Uninstall $unins"
    $u = Start-Process -FilePath $unins -ArgumentList @("/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART") -Wait -PassThru
    Write-Log "Uninstaller exit $($u.ExitCode)"
    Start-Sleep -Seconds 2
    Wait-SetupIdle
    Sync-CiInstalls
}

# A GUI-subsystem FreeSpeak.exe does not reliably set $LASTEXITCODE when
# invoked with `&`. Always wait on Start-Process and read redirected files.
function Invoke-FreeSpeakExe {
    param(
        [Parameter(Mandatory = $true)][string]$Exe,
        [Parameter(Mandatory = $true)][string[]]$Arguments
    )
    $base = Join-Path $env:RUNNER_TEMP ("freespeak-cli-" + [guid]::NewGuid().ToString())
    $outFile = "$base.out"
    $errFile = "$base.err"
    # Start-Process joins -ArgumentList with spaces and does not quote
    # elements, so a path like C:\Program Files\... would otherwise split.
    $argLine = ($Arguments | ForEach-Object {
        if ($_ -match '[\s"]') { '"{0}"' -f ($_ -replace '"', '\"') } else { $_ }
    }) -join ' '
    $p = Start-Process -FilePath $Exe -ArgumentList $argLine -Wait -PassThru -RedirectStandardOutput $outFile -RedirectStandardError $errFile
    $out = ""
    if (Test-Path $outFile) { $out = (Get-Content $outFile -Raw -ErrorAction SilentlyContinue) }
    $err = ""
    if (Test-Path $errFile) { $err = (Get-Content $errFile -Raw -ErrorAction SilentlyContinue) }
    $text = (($out + $err) + "").Trim()
    Write-Log ("{0} exit {1} stdout={2} stderr={3}" -f ($Arguments -join " "), $p.ExitCode, $out, $err)
    return @{ ExitCode = $p.ExitCode; Text = $text; Out = $out; Err = $err }
}

function Get-Version([string]$Exe) {
    $r = Invoke-FreeSpeakExe -Exe $Exe -Arguments @("--version")
    if ($r.ExitCode -ne 0 -or -not $r.Text) {
        throw "--version failed (exit $($r.ExitCode)): stdout=$($r.Out) stderr=$($r.Err)"
    }
    return $r.Text
}

# CI helper only. Production accept_authenticode already accepts a pinned
# thumbprint even when Windows reports NotTrusted (self-signed, not in the
# store). We never treat store trust as required here.
function Assert-AuthenticodePinned {
    param(
        [Parameter(Mandatory = $true)][string]$Exe,
        [Parameter(Mandatory = $true)][string]$Target,
        [string]$Expected = "D6AC40972A5DEE602BBB179C71022EDB7B2536FC"
    )
    $want = ($Expected -replace "[^0-9A-Fa-f]", "").ToUpperInvariant()
    $r = Invoke-FreeSpeakExe -Exe $Exe -Arguments @("--verify-authenticode", (Resolve-Path $Target).Path)
    $got = ""
    if ($r.Text -match "thumbprint=([0-9A-Fa-f]{40})") {
        $got = $Matches[1].ToUpperInvariant()
    }
    $pinned = ($got -eq $want)
    $notTrusted = $r.Text -match "status=NotTrusted"
    if ($r.ExitCode -eq 0 -and $pinned) {
        Write-Log "Authenticode pinned ok (status in output; thumbprint=$got)"
        return
    }
    if ($pinned -and $notTrusted) {
        Write-Log "CI: thumbprint $got matches with status=NotTrusted; store trust is not required"
        return
    }
    throw ("--verify-authenticode failed on {0} (exit {1}): {2}" -f $Target, $r.ExitCode, $r.Text)
}

function Show-UpdateDiagnostics([string]$UserData) {
    Write-Host "---- update-trace.log ----"
    $t = Join-Path $UserData "update-trace.log"
    if (Test-Path $t) { Get-Content $t | Write-Host } else { Write-Host "(none)" }
    Write-Host "---- fake releases API ----"
    $hl = Join-Path $stage "http.log"
    if (Test-Path $hl) { Get-Content $hl | Write-Host }
    if ($job) { Write-Host ("job state: {0}" -f $job.State); try { $job | Receive-Job -Keep 2>&1 | Write-Host } catch { Write-Host "receive-job: $_" } }
    Write-Host "---- e2e-argv.txt ----"
    $argv = Join-Path $UserData "e2e-argv.txt"
    if (Test-Path $argv) { Get-Content $argv | Write-Host } else { Write-Host "(none)" }
    Write-Host "---- processes ----"
    Get-Process -ErrorAction SilentlyContinue | Where-Object { $_.ProcessName -like 'FreeSpeak*' -or $_.ProcessName -like '_iu*' } | ForEach-Object {
        $path = ""; try { $path = $_.Path } catch {}
        $line = ""
        try {
            $line = [string](Get-CimInstance Win32_Process -Filter "ProcessId=$($_.Id)" -ErrorAction SilentlyContinue).CommandLine
        } catch {}
        Write-Host ("{0} pid={1} window='{2}' path={3} cmd={4}" -f $_.ProcessName, $_.Id, $_.MainWindowTitle, $path, $line)
    }
    $le = Join-Path $env:LOCALAPPDATA "FreeSpeak\last-launch-error.txt"
    if (Test-Path $le) { Write-Host "---- last-launch-error ----"; Get-Content $le | Write-Host }
    Get-ChildItem $UserData -Force -ErrorAction SilentlyContinue | ForEach-Object { Write-Host ("data: {0} {1}" -f $_.Name, $_.Length) }
}

# Phase 2: the in-app updater (run from the test baseline), exactly as a user clicks it.
# FreeSpeak shows only its own progress bar, starts Setup hidden, closes
# itself, and Setup relaunches it. Asserts: no foreign windows, relaunch
# on the installed version, identical user data, and the relaunched
# command line still has the original --data path and --e2e-marker.
# FREESPEAK_DATA is cleared so an inherited environment variable cannot
# stand in for those arguments.
function Invoke-InAppUpdate([string]$Installed, [string]$UserData, [string]$Stage) {
    # The shipped build ignores test-auto-update.flag (test builds only), so the
    # updater that runs here is the test baseline's: this source, stamped older.
    Uninstall-FreeSpeak
    $Installed = Install-Setup $OldSetup
    Write-Log "Phase 2: in-app update from the v$OldVersion test build to v$NewVersion"
    Remove-Item Env:FREESPEAK_GUI -ErrorAction SilentlyContinue
    Remove-Item Env:FREESPEAK_NO_UPDATE -ErrorAction SilentlyContinue
    $env:FREESPEAK_AUDIO = "null"
    $savedData = $env:FREESPEAK_DATA
    Remove-Item Env:FREESPEAK_DATA -ErrorAction SilentlyContinue
    Wait-SetupIdle
    [IO.File]::WriteAllText((Join-Path $UserData "test-auto-update.flag"), "1")

    $winStop = Join-Path $Stage "win-stop.txt"
    $winOut = Join-Path $Stage "foreign-windows.txt"
    Remove-Item $winStop, $winOut -ErrorAction SilentlyContinue
    $since = Get-Date
    $watch = Start-Job -ScriptBlock {
        param($stop, $out, $since)
        $seen = @{}
        while (-not (Test-Path $stop)) {
            foreach ($p in (Get-Process -ErrorAction SilentlyContinue)) {
                try {
                    if ($p.MainWindowHandle -eq 0 -or $p.ProcessName -eq 'FreeSpeak') { continue }
                    if ($p.StartTime -lt $since) { continue }
                    $k = "{0} pid={1} title='{2}'" -f $p.ProcessName, $p.Id, $p.MainWindowTitle
                    if (-not $seen.ContainsKey($k)) { $seen[$k] = 1; Add-Content -Path $out -Value $k }
                } catch {}
            }
            Start-Sleep -Milliseconds 100
        }
    } -ArgumentList $winStop, $winOut, $since

    try {
        $old = Start-Process -FilePath $Installed -ArgumentList @("--data", $UserData, "--e2e-marker") -PassThru
        Write-Log "Started FreeSpeak pid $($old.Id) with --data and --e2e-marker; waiting for it to update and close itself"
        if (-not $old.WaitForExit(240000)) {
            Show-UpdateDiagnostics $UserData
            throw "FreeSpeak did not close itself for the in-app update within 240s"
        }
        $snapBefore = Get-DataSnapshot $UserData
        $resume = Join-Path $UserData "update-resume.txt"
        $argvFile = Join-Path $UserData "e2e-argv.txt"
        $deadline = (Get-Date).AddSeconds(240)
        $new = $null
        $cmdLine = ""
        # Do not match on Process.Path. Inno's runhidden relaunch leaves it
        # blank for this runner, so the previous loop waited out the 240s
        # even though the new FreeSpeak was already up.
        while (-not $new -and (Get-Date) -lt $deadline) {
            $byName = @(Get-Process -ErrorAction SilentlyContinue | Where-Object {
                $_.ProcessName -eq 'FreeSpeak' -and $_.Id -ne $old.Id
            })
            $fileLine = ""
            if (Test-Path $argvFile) {
                try { $fileLine = [string](Get-Content $argvFile -Raw -ErrorAction Stop) } catch { $fileLine = "" }
            }
            $normFile = $fileLine.Replace("/", "\").ToLowerInvariant()
            $normData = $UserData.Replace("/", "\").ToLowerInvariant()
            $fileOk = ($fileLine -like "*--wait-instance*") -and ($fileLine -like "*--e2e-marker*") -and ($fileLine -like "*--data*") -and $normFile.Contains($normData)
            if ($fileOk -and $byName.Count -gt 0) {
                $new = $byName | Select-Object -First 1
                $cimLine = ""
                try {
                    $cimLine = [string](Get-CimInstance Win32_Process -Filter "ProcessId=$($new.Id)" -ErrorAction SilentlyContinue).CommandLine
                } catch { $cimLine = "" }
                # A hidden Inno relaunch can leave CommandLine empty or
                # truncated. The argv file is written from the process's own
                # arguments, so use WMI only when it still shows the marker.
                if ($cimLine -and ($cimLine -like "*--e2e-marker*")) {
                    $cmdLine = $cimLine
                } else {
                    $cmdLine = (($fileLine -split "\r?\n") | Where-Object { $_ -and ($_ -notlike "pid=*") }) -join " "
                }
            }
            if (-not $new) { Start-Sleep -Milliseconds 500 }
        }
        if (-not $new) {
            Show-UpdateDiagnostics $UserData
            throw "Setup did not relaunch FreeSpeak within 240s of the in-app update"
        }
        $seenPath = ""
        try { $seenPath = $new.Path } catch { $seenPath = "" }
        Write-Log "Relaunched FreeSpeak pid $($new.Id) path=$seenPath"
        Write-Log "Relaunch command line: $cmdLine"
        if (-not $cmdLine -or ($cmdLine -notlike "*--e2e-marker*")) {
            throw "relaunched process did not keep --e2e-marker (command line: $cmdLine)"
        }
        if ($cmdLine -notlike "*--data*") {
            throw "relaunched process did not keep --data (command line: $cmdLine)"
        }
        if ($cmdLine -notlike "*--wait-instance*") {
            throw "relaunched process is missing --wait-instance (command line: $cmdLine)"
        }
        $normCmd = $cmdLine.Replace("/", "\").ToLowerInvariant()
        $normData = $UserData.Replace("/", "\").ToLowerInvariant()
        if (-not $normCmd.Contains($normData)) {
            throw "relaunched process data dir is not $UserData (command line: $cmdLine)"
        }
        $deadline = (Get-Date).AddSeconds(120)
        while ((Get-Date) -lt $deadline -and (Get-Process -ErrorAction SilentlyContinue | Where-Object { $_.ProcessName -like 'FreeSpeakSetup*' -or $_.ProcessName -like 'is-*' })) {
            Start-Sleep -Milliseconds 500
        }
        Start-Sleep -Seconds 10
        $new.Refresh()
        if ($new.HasExited) { throw "relaunched FreeSpeak exited (code $($new.ExitCode))" }
        if (Test-Path $resume) { throw "relaunched FreeSpeak did not pick up its resume state ($resume still present)" }
        $ver = Get-Version $Installed
        if ($ver -notmatch [regex]::Escape($NewVersion)) { throw "after in-app update the installed version is '$ver', expected $NewVersion" }
        $snapAfter = Get-DataSnapshot $UserData
        Assert-SameSnapshot $snapBefore $snapAfter "the in-app update"
    } finally {
        if ($null -ne $savedData -and $savedData -ne "") {
            $env:FREESPEAK_DATA = $savedData
        }
        [IO.File]::WriteAllText($winStop, "stop")
        Start-Sleep -Milliseconds 400
        try { Wait-Job $watch -Timeout 10 | Out-Null; Remove-Job $watch -Force } catch {}
        Get-Process -Name FreeSpeak -ErrorAction SilentlyContinue | ForEach-Object { try { Stop-Process -Id $_.Id -Force } catch {} }
    }
    $foreign = @()
    if (Test-Path $winOut) { $foreign = @(Get-Content $winOut) }
    if ($foreign.Count -gt 0) {
        $foreign | ForEach-Object { Write-Host "  foreign window: $_" }
        throw "in-app update showed $($foreign.Count) window(s) that are not FreeSpeak's own"
    }
    Write-Log "In-app update: no foreign windows, relaunched on $ver, user data unchanged"
    return @{ OldPid = $old.Id; NewPid = $new.Id; NewPath = $new.Path; Version = $ver; Foreign = 0; Files = @($snapAfter).Count }
}

foreach ($f in @($OldSetup, $NewSetup, $NewSums)) {
    if (-not (Test-Path $f)) { throw "missing: $f" }
}

Uninstall-FreeSpeak

# User data lives outside the install dir; seed recognisable files so the
# snapshot covers keys, spaces, friends, roles, and bot configs.
$userData = Join-Path $env:RUNNER_TEMP "freespeak-e2e-userdata"
if (Test-Path $userData) { Remove-Item $userData -Recurse -Force }
New-Item -ItemType Directory -Force -Path $userData | Out-Null
$env:FREESPEAK_DATA = $userData
foreach ($rel in @("e2e-sentinel\space-keys.bin", "e2e-sentinel\friends.bin", "e2e-sentinel\bot.toml", "e2e-sentinel\roles.bin")) {
    $f = Join-Path $userData $rel
    New-Item -ItemType Directory -Force -Path (Split-Path $f) | Out-Null
    [IO.File]::WriteAllBytes($f, [byte[]](1..64 | ForEach-Object { Get-Random -Maximum 256 }))
}

$exe = Install-Setup $OldSetup
$ver = Get-Version $exe
Write-Log "Installed $ver"
if ($ver -notmatch [regex]::Escape($OldVersion)) {
    throw "installed version '$ver' does not contain $OldVersion"
}

Write-Log "Verifying Authenticode of N+1 setup with the installed exe"
Assert-AuthenticodePinned -Exe $exe -Target $NewSetup

$stage = Join-Path $env:RUNNER_TEMP "freespeak-e2e-http"
if (Test-Path $stage) { Remove-Item $stage -Recurse -Force }
New-Item -ItemType Directory -Force -Path $stage | Out-Null
Copy-Item $NewSetup (Join-Path $stage "FreeSpeakSetup.exe") -Force
Copy-Item $NewSums (Join-Path $stage "SHA256SUMS.txt") -Force
$portFile = Join-Path $stage "port.txt"
$readyFile = Join-Path $stage "ready.txt"
$stopFile = Join-Path $stage "stop.txt"

# Pick a port in the job after bind so we never double-listen in this process.
$job = Start-Job -ScriptBlock {
    param($stage, $NewVersion)
    $ErrorActionPreference = "Stop"
    $setupPath = Join-Path $stage "FreeSpeakSetup.exe"
    $sumsPath = Join-Path $stage "SHA256SUMS.txt"
    $newSetupBytes = [IO.File]::ReadAllBytes($setupPath)
    $newSumsText = [IO.File]::ReadAllText($sumsPath)
    $listen = $null
    $bound = $null
    foreach ($port in 18080..18120) {
        $candidate = New-Object System.Net.HttpListener
        $prefix = "http://127.0.0.1:$port/"
        $candidate.Prefixes.Add($prefix)
        try {
            $candidate.Start()
            $listen = $candidate
            $bound = $prefix
            break
        } catch {
            try { $candidate.Close() } catch {}
        }
    }
    if (-not $listen) { throw "could not bind a loopback port for the fake Releases API" }
    [IO.File]::WriteAllText((Join-Path $stage "port.txt"), $bound)
    [IO.File]::WriteAllText((Join-Path $stage "ready.txt"), "ok")
    $assetsJson = "{""name"":""FreeSpeakSetup.exe"",""browser_download_url"":""${bound}FreeSpeakSetup.exe""}," +
        "{""name"":""SHA256SUMS.txt"",""browser_download_url"":""${bound}SHA256SUMS.txt""}"
    $ar = $null
    try {
        while (-not (Test-Path (Join-Path $stage "stop.txt"))) {
            # Keep one pending accept across polls. Starting a new
            # BeginGetContext every 500 ms strands requests on abandoned
            # ones, and the client then times out.
            if (-not $ar) { $ar = $listen.BeginGetContext($null, $null) }
            if (-not $ar.AsyncWaitHandle.WaitOne(500)) { continue }
            $ctx = $listen.EndGetContext($ar)
            $ar = $null
            try {
            $path = $ctx.Request.Url.AbsolutePath
            Add-Content -Path (Join-Path $stage "http.log") -Value ("{0} GET {1}" -f (Get-Date).ToString("s"), $ctx.Request.RawUrl)
            $bytes = [byte[]]@()
            $ctype = "text/plain"
            $code = 200
            if ($path -eq "/releases" -or $path -eq "/releases/") {
                $tag = "v$NewVersion"
                $releasesJson = "[{""tag_name"":""$tag"",""assets"":[" + $assetsJson + "]}]"
                $bytes = [Text.Encoding]::UTF8.GetBytes($releasesJson)
                $ctype = "application/json"
            } elseif ($path -match "SHA256SUMS") {
                $bytes = [Text.Encoding]::UTF8.GetBytes($newSumsText)
            } elseif ($path -match "FreeSpeakSetup") {
                $bytes = $newSetupBytes
                $ctype = "application/octet-stream"
            } else {
                $code = 404
                $bytes = [Text.Encoding]::ASCII.GetBytes("no")
            }
            $ctx.Response.StatusCode = $code
            $ctx.Response.ContentType = $ctype
            $ctx.Response.ContentLength64 = $bytes.Length
            $ctx.Response.OutputStream.Write($bytes, 0, $bytes.Length)
            $ctx.Response.Close()
            } catch {
                Add-Content -Path (Join-Path $stage "http.log") -Value ("error: {0}" -f $_)
                try { $ctx.Response.StatusCode = 500; $ctx.Response.Close() } catch {}
            }
        }
    } finally {
        try { $listen.Stop(); $listen.Close() } catch {}
    }
} -ArgumentList $stage, $NewVersion

$deadline = (Get-Date).AddSeconds(15)
while (-not (Test-Path $readyFile)) {
    if ((Get-Date) -gt $deadline) {
        $job | Receive-Job
        throw "HTTP job did not become ready: $($job.State)"
    }
    if ($job.State -eq "Failed" -or $job.State -eq "Stopped") {
        $job | Receive-Job
        throw "HTTP job failed: $($job.State)"
    }
    Start-Sleep -Milliseconds 200
}
$prefix = (Get-Content $portFile -Raw).Trim()
Write-Log "Fake Releases API at ${prefix}releases"

try {
    $env:FREESPEAK_RELEASES_URL = "${prefix}releases"
    Remove-Item Env:FREESPEAK_NO_UPDATE -ErrorAction SilentlyContinue
    # Run --apply-update from a copy so Inno can close/replace Program Files.
    $work = Join-Path $env:RUNNER_TEMP "freespeak-e2e-apply"
    New-Item -ItemType Directory -Force -Path $work | Out-Null
    $copied = Join-Path $work "FreeSpeak.exe"
    Copy-Item $exe $copied -Force
    $snapBefore1 = Get-DataSnapshot $userData
    Write-Log "Applying update via $copied (--apply-update) -> $NewVersion"
    $apply = Start-Process -FilePath $copied -ArgumentList @("--apply-update") -WorkingDirectory $work -Wait -PassThru -RedirectStandardOutput (Join-Path $work "apply-out.txt") -RedirectStandardError (Join-Path $work "apply-err.txt")
    Write-Host "--- apply stdout ---"
    if (Test-Path (Join-Path $work "apply-out.txt")) { Get-Content (Join-Path $work "apply-out.txt") | Write-Host }
    Write-Host "--- apply stderr ---"
    if (Test-Path (Join-Path $work "apply-err.txt")) { Get-Content (Join-Path $work "apply-err.txt") | Write-Host }
    if ($apply.ExitCode -ne 0) { throw "--apply-update exited $($apply.ExitCode)" }

    $installed = Get-InstalledExe
    if (-not $installed) { throw "FreeSpeak.exe missing after update" }
    $newVer = Get-Version $installed
    Write-Log "After update: $newVer"
    if ($newVer -notmatch [regex]::Escape($NewVersion)) {
        throw "updated version '$newVer' does not contain $NewVersion"
    }
    Assert-AuthenticodePinned -Exe $installed -Target $installed
    Assert-SameSnapshot $snapBefore1 (Get-DataSnapshot $userData) "the v$OldVersion -> v$NewVersion update"

    # Relaunch the replaced Program Files binary and confirm it is N+1.
    $relaunchDir = Join-Path $env:RUNNER_TEMP "freespeak-e2e-relaunch"
    New-Item -ItemType Directory -Force -Path $relaunchDir | Out-Null
    $env:FREESPEAK_GUI = "none"
    $env:FREESPEAK_AUDIO = "null"
    $env:FREESPEAK_NO_UPDATE = "1"
    Write-Log "Relaunching $installed --version and --smoke"
    $again = Get-Version $installed
    if ($again -notmatch [regex]::Escape($NewVersion)) {
        throw "relaunch --version '$again' is not $NewVersion"
    }
    $smoke = Start-Process -FilePath $installed -ArgumentList @("--smoke", "--data", $relaunchDir) -Wait -PassThru -RedirectStandardOutput (Join-Path $relaunchDir "smoke-out.txt") -RedirectStandardError (Join-Path $relaunchDir "smoke-err.txt")
    if (Test-Path (Join-Path $relaunchDir "smoke-out.txt")) { Get-Content (Join-Path $relaunchDir "smoke-out.txt") | Write-Host }
    if (Test-Path (Join-Path $relaunchDir "smoke-err.txt")) { Get-Content (Join-Path $relaunchDir "smoke-err.txt") | Write-Host }
    if ($smoke.ExitCode -ne 0) { throw "relaunch --smoke exited $($smoke.ExitCode)" }
    $phase2 = Invoke-InAppUpdate -Installed $installed -UserData $userData -Stage $stage
    $evidence = Join-Path $env:RUNNER_TEMP "freespeak-e2e-evidence.txt"
    @(
        "old=$OldVersion",
        "new=$NewVersion",
        "installed=$installed",
        "version_after=$newVer",
        "relaunch_version=$again",
        "relaunch_smoke_exit=$($smoke.ExitCode)",
        "authenticode=ok",
        "inapp_old_pid=$($phase2.OldPid)",
        "inapp_relaunched_pid=$($phase2.NewPid)",
        "inapp_relaunched_path=$($phase2.NewPath)",
        "inapp_version=$($phase2.Version)",
        "inapp_foreign_windows=$($phase2.Foreign)",
        "inapp_userdata_files=$($phase2.Files)"
    ) | Set-Content -Path $evidence -Encoding ascii
    Write-Host "---- e2e evidence ----"
    Get-Content $evidence | Write-Host
    Write-Log "Update E2E $OldVersion -> $NewVersion passed (verified, installed, relaunched)"
} finally {
    Remove-Item Env:FREESPEAK_RELEASES_URL -ErrorAction SilentlyContinue
    try { [IO.File]::WriteAllText($stopFile, "stop") } catch {}
    Start-Sleep -Milliseconds 600
    try { Stop-Job $job -ErrorAction SilentlyContinue; Remove-Job $job -Force -ErrorAction SilentlyContinue } catch {}
    Uninstall-FreeSpeak
}
