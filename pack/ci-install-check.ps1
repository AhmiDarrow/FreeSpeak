# Real-use check of a signed FreeSpeakSetup.exe on Windows CI:
# first install, PE subsystem is WINDOWS (no console), no-args launch stays
# up, Start Menu and desktop shortcuts work, firewall rules exist on Private
# only, reinstall over the existing install works. Pair-smoke is run by
# ci-smoke.ps1 separately. Leaves the install in place unless -Uninstall.
param(
    [Parameter(Mandatory = $true)]
    [string]$Setup,
    [switch]$Uninstall,
    [int]$GuiSeconds = 15
)

$ErrorActionPreference = "Stop"
$env:FREESPEAK_CI_QUIET = "1"
. (Join-Path $PSScriptRoot "ci-install-marker.ps1")

function Write-Log([string]$Message) {
    Write-Host ("[{0}] {1}" -f (Get-Date).ToString("s"), $Message)
}

function Get-InstalledExe {
    $candidates = @(
        "C:\Program Files\FreeSpeak\FreeSpeak.exe",
        (Join-Path $env:LOCALAPPDATA "Programs\FreeSpeak\FreeSpeak.exe")
    )
    foreach ($c in $candidates) {
        if (Test-Path $c) { return $c }
    }
    return $null
}

function Get-Uninstaller {
    $candidates = @(
        "C:\Program Files\FreeSpeak\unins000.exe",
        (Join-Path $env:LOCALAPPDATA "Programs\FreeSpeak\unins000.exe")
    )
    foreach ($c in $candidates) {
        if (Test-Path $c) { return $c }
    }
    return $null
}

function Get-PeSubsystem([string]$Path) {
    $fs = [IO.File]::OpenRead($Path)
    try {
        $br = New-Object IO.BinaryReader($fs)
        $fs.Seek(0x3C, "Begin") | Out-Null
        $pe = $br.ReadInt32()
        # PE signature (4) + COFF (20) + OptionalHeader +0x44 = Subsystem
        $fs.Seek($pe + 4 + 20 + 0x44, "Begin") | Out-Null
        return [int]$br.ReadUInt16()
    } finally {
        $fs.Close()
    }
}

function Get-ShortcutTarget([string]$Path) {
    $shell = New-Object -ComObject WScript.Shell
    return [string]$shell.CreateShortcut($Path).TargetPath
}

function Wait-SetupIdle {
    # Inno's uninstaller re-launches itself from %TEMP% (_iu*.tmp) and the
    # parent returns at once; wait so the next Setup does not race it.
    $deadline = (Get-Date).AddSeconds(90)
    while ((Get-Date) -lt $deadline) {
        $busy = Get-Process -ErrorAction SilentlyContinue | Where-Object {
            $_.ProcessName -like '_iu*' -or $_.ProcessName -like 'unins0*' -or $_.ProcessName -like 'FreeSpeakSetup*'
        }
        if (-not $busy) { return }
        Start-Sleep -Milliseconds 500
    }
    $names = (Get-Process -ErrorAction SilentlyContinue | Where-Object {
        $_.ProcessName -like '_iu*' -or $_.ProcessName -like 'unins0*' -or $_.ProcessName -like 'FreeSpeakSetup*'
    } | ForEach-Object { "{0}({1})" -f $_.ProcessName, $_.Id }) -join ', '
    Write-Log "warning: setup/uninstall processes still running after 90s: $names"
}

# Setup defaults to a per-user install (no UAC). /ALLUSERS is the admin
# install that also adds the Private-profile firewall rules.
function Install-Setup([string]$SetupPath, [string]$Mode = "/ALLUSERS") {
    Wait-SetupIdle
    Write-Log "Silent install $SetupPath ($Mode, desktopicon)"
    Add-CiInstallPending
    try {
        $p = Start-Process -FilePath $SetupPath -ArgumentList @(
            "/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/CLOSEAPPLICATIONS",
            "/TASKS=desktopicon", $Mode
        ) -Wait -PassThru
    } finally {
        Sync-CiInstalls
    }
    if ($p.ExitCode -ne 0) { throw "Silent install failed with exit $($p.ExitCode)" }
    $exe = Get-InstalledExe
    if (-not $exe) { throw "FreeSpeak.exe was not found after install" }
    Write-Log "Installed at $exe"
    # The built-in themes' art, beside the program, whole.
    $themes = Join-Path (Split-Path -Parent $exe) "assets\themes"
    & python (Join-Path $PSScriptRoot "check-theme-assets.py") $themes
    if ($LASTEXITCODE -ne 0) { throw "the install has no complete assets\themes at $themes" }
    return $exe
}

function Assert-Firewall {
    foreach ($name in @(
        "FreeSpeak chat and voice (TCP)",
        "FreeSpeak voice (UDP)",
        "FreeSpeak relay (TCP)"
    )) {
        $raw = & netsh advfirewall firewall show rule name="$name" verbose
        $text = ($raw | Out-String)
        Write-Host $text
        if ($text -notmatch "Enabled:\s+Yes") { throw "firewall rule missing or disabled: $name" }
        if ($text -notmatch "Profiles?:\s+Private") { throw "firewall rule $name is not Private-only" }
        if ($text -match "Profiles?:\s+.*Public") { throw "firewall rule $name includes Public" }
        if ($text -notmatch "Program:\s+.*FreeSpeak\.exe") { throw "firewall rule $name is not limited to FreeSpeak.exe" }
        # The relay's rule is for its usual port only: a rule with no port would let in every port FreeSpeak.exe listens on.
        if ($name -match "relay" -and $text -notmatch "LocalPort:\s+7430") { throw "relay rule is not limited to port 7430" }
        if ($name -match "chat.*TCP" -and $text -notmatch "LocalPort:\s+7420") { throw "TCP rule is missing port 7420" }
        if ($name -match "UDP" -and $text -notmatch "LocalPort:\s+7420") { throw "UDP rule is missing port 7420" }
        if ($name -match "TCP" -and $text -notmatch "Protocol:\s+TCP") { throw "TCP rule protocol mismatch" }
        if ($name -match "UDP" -and $text -notmatch "Protocol:\s+UDP") { throw "UDP rule protocol mismatch" }
    }
    Write-Log "Firewall rules TCP/UDP 7420 and the relay's TCP present on Private profiles, FreeSpeak.exe only"
}

function Assert-NoFirewall {
    foreach ($name in @(
        "FreeSpeak chat and voice (TCP)",
        "FreeSpeak voice (UDP)",
        "FreeSpeak relay (TCP)"
    )) {
        $raw = & netsh advfirewall firewall show rule name="$name" 2>&1 | Out-String
        if ($raw -match "Enabled:") {
            throw "firewall rule still present after uninstall: $name"
        }
    }
}

function Assert-Shortcuts([string]$Exe) {
    $start = Join-Path $env:ProgramData "Microsoft\Windows\Start Menu\Programs\FreeSpeak.lnk"
    $desk = Join-Path ([Environment]::GetFolderPath("CommonDesktopDirectory")) "FreeSpeak.lnk"
    if (-not (Test-Path $start)) { throw "Start Menu shortcut missing: $start" }
    if (-not (Test-Path $desk)) { throw "Desktop shortcut missing: $desk" }
    $st = Get-ShortcutTarget $start
    $dt = Get-ShortcutTarget $desk
    Write-Log "Start Menu shortcut -> $st"
    Write-Log "Desktop shortcut -> $dt"
    $want = [IO.Path]::GetFullPath($Exe)
    if ([IO.Path]::GetFullPath($st) -ne $want) { throw "Start Menu shortcut target mismatch: $st" }
    if ([IO.Path]::GetFullPath($dt) -ne $want) { throw "Desktop shortcut target mismatch: $dt" }
    return @{ Start = $start; Desktop = $desk }
}

# This runner is someone's PC: FreeSpeak (FREESPEAK_CI_QUIET=1) must never
# become the foreground window or cover the screen.
Add-Type -Namespace FsCi -Name User32 -MemberDefinition @'
[DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
[DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
'@
function Assert-NotForeground {
    $fg = [FsCi.User32]::GetForegroundWindow()
    if ($fg -eq [IntPtr]::Zero) { return }
    [uint32]$fgPid = 0
    [FsCi.User32]::GetWindowThreadProcessId($fg, [ref]$fgPid) | Out-Null
    $p = Get-Process -Id $fgPid -ErrorAction SilentlyContinue
    if ($p -and $p.ProcessName -like 'FreeSpeak*') { throw "FreeSpeak took the foreground window (pid $fgPid) during a CI GUI test" }
}

function Start-NoArgsGui([string]$ExeOrLnk, [int]$Seconds) {
    Write-Log "Launching (no args): $ExeOrLnk"
    $out = Join-Path $env:TEMP ("freespeak-gui-" + [guid]::NewGuid().ToString() + ".out")
    $err = Join-Path $env:TEMP ("freespeak-gui-" + [guid]::NewGuid().ToString() + ".err")
    $start = @{ FilePath = $ExeOrLnk; PassThru = $true }
    # .lnk shortcuts may not accept redirected handles; the exe does.
    if ([IO.Path]::GetExtension($ExeOrLnk) -ieq ".exe") {
        $start.RedirectStandardOutput = $out
        $start.RedirectStandardError = $err
    }
    $p = Start-Process @start
    if (-not $p) { throw "failed to start $ExeOrLnk" }
    Start-Sleep -Seconds $Seconds
    try { $p.Refresh() } catch {}
    if ($p.HasExited) {
        $so = ""; $se = ""
        if (Test-Path $out) { $so = Get-Content $out -Raw -ErrorAction SilentlyContinue }
        if (Test-Path $err) { $se = Get-Content $err -Raw -ErrorAction SilentlyContinue }
        $launchErr = Join-Path $env:LOCALAPPDATA "FreeSpeak\last-launch-error.txt"
        $le = ""
        if (Test-Path $launchErr) { $le = Get-Content $launchErr -Raw -ErrorAction SilentlyContinue }
        throw ("no-args launch of $ExeOrLnk exited after ${Seconds}s with code $($p.ExitCode) (GUI should stay open). stdout=$so stderr=$se last-launch-error=$le")
    }
    Assert-NotForeground
    Write-Log "Process $($p.Id) still running after ${Seconds}s (no-args GUI, not foreground)"
    try { Stop-Process -Id $p.Id -Force -ErrorAction Stop } catch {
        Write-Log "warning: could not stop $($p.Id): $_"
    }
    Get-Process -Name "freespeak","FreeSpeak" -ErrorAction SilentlyContinue | ForEach-Object {
        try { Stop-Process -Id $_.Id -Force } catch {}
    }
    Start-Sleep -Seconds 1
}

function Stop-AllFreeSpeak {
    Get-Process -Name "freespeak","FreeSpeak" -ErrorAction SilentlyContinue | ForEach-Object {
        try { Stop-Process -Id $_.Id -Force } catch {}
    }
    Start-Sleep -Seconds 1
}

# One FreeSpeak per user: a second launch (with an invite link) must hand
# off to the running window and exit 0; an updater relaunch
# (--wait-instance) must wait for the old window and then take over.
function Assert-SingleInstance([string]$Exe, [int]$Seconds) {
    Write-Log "Single-instance check"
    Stop-AllFreeSpeak
    $first = Start-Process -FilePath $Exe -PassThru
    Start-Sleep -Seconds $Seconds
    $first.Refresh()
    if ($first.HasExited) { throw "first launch exited early (code $($first.ExitCode))" }

    $base = Join-Path $env:TEMP ("freespeak-second-" + [guid]::NewGuid().ToString())
    $second = Start-Process -FilePath $Exe -ArgumentList @("--invite", "freespeak://join/ci-single-instance") -PassThru -RedirectStandardOutput "$base.out" -RedirectStandardError "$base.err"
    if (-not $second.WaitForExit(30000)) {
        try { Stop-Process -Id $second.Id -Force } catch {}
        throw "second launch did not exit; it should hand off to the running FreeSpeak"
    }
    $so = ""
    if (Test-Path "$base.out") { $so = Get-Content "$base.out" -Raw -ErrorAction SilentlyContinue }
    Write-Log ("second launch exit {0} stdout={1}" -f $second.ExitCode, $so)
    if ($second.ExitCode -ne 0) { throw "second launch exited with $($second.ExitCode)" }
    if ($so -notmatch 'already running') { throw "second launch did not report a hand-off: $so" }
    $first.Refresh()
    if ($first.HasExited) { throw "the running FreeSpeak exited after the hand-off" }

    $relaunch = Start-Process -FilePath $Exe -ArgumentList @("--wait-instance") -PassThru
    Start-Sleep -Seconds 3
    $relaunch.Refresh()
    if ($relaunch.HasExited) { throw "--wait-instance exited instead of waiting (code $($relaunch.ExitCode))" }
    try { Stop-Process -Id $first.Id -Force -ErrorAction Stop } catch {}
    Start-Sleep -Seconds $Seconds
    $relaunch.Refresh()
    if ($relaunch.HasExited) { throw "--wait-instance did not take over after the old window closed (code $($relaunch.ExitCode))" }
    Assert-NotForeground
    Write-Log "Single-instance check passed"
    Stop-AllFreeSpeak
}

# Default per-user install: what a normal user (and every in-app update of
# it) gets. No UAC, no Program Files, no firewall rules.
# Setup/uninstall processes left by an earlier, cancelled CI run would
# hold files open; they are CI's own (see "Protect this PC"), so stop them.
function Stop-StaleSetup {
    $cutoff = (Get-Date).AddMinutes(-1)
    Get-Process -ErrorAction SilentlyContinue | Where-Object {
        ($_.ProcessName -like '_iu*' -or $_.ProcessName -like 'unins0*' -or $_.ProcessName -like 'FreeSpeakSetup*') -and $_.StartTime -lt $cutoff
    } | ForEach-Object {
        Write-Log ("Stopping stale {0} pid {1} (started {2})" -f $_.ProcessName, $_.Id, $_.StartTime)
        try { Stop-Process -Id $_.Id -Force } catch {}
    }
}

function Test-PerUserInstall {
    Stop-StaleSetup
    Write-Log "Per-user install (default, no UAC)"
    # Start clean: remove any all-users copy a previous job left behind.
    foreach ($u0 in @("C:\Program Files\FreeSpeak\unins000.exe", (Join-Path $env:LOCALAPPDATA "Programs\FreeSpeak\unins000.exe"))) {
        if (Test-Path $u0) {
            Write-Log "Removing leftover install via $u0"
            Start-Process -FilePath $u0 -ArgumentList @("/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART") -Wait | Out-Null
            Wait-SetupIdle
            Start-Sleep -Seconds 2
        }
    }
    # A half-finished uninstall (the runner kills the relaunched _iu*.tmp
    # uninstaller when a job ends) can leave files without unins000.exe.
    # Removed only when the marker names this exact install as CI's.
    $pf = "C:\Program Files\FreeSpeak"
    if ((Test-Path "$pf\FreeSpeak.exe") -and ((Get-CiInstalls) -contains "$pf\FreeSpeak.exe")) {
        Write-Log "Removing orphaned CI files in $pf"
        Stop-AllFreeSpeak
        Remove-Item $pf -Recurse -Force -ErrorAction SilentlyContinue
    }
    Sync-CiInstalls
    if (Test-Path "$pf\FreeSpeak.exe") { throw "could not remove the leftover all-users install" }
    Install-Setup $Setup "/CURRENTUSER" | Out-Null
    $pu = Join-Path $env:LOCALAPPDATA "Programs\FreeSpeak\FreeSpeak.exe"
    if (-not (Test-Path $pu)) { throw "per-user install did not create $pu" }
    if (Test-Path "C:\Program Files\FreeSpeak\FreeSpeak.exe") { throw "per-user install wrote to Program Files" }
    $ustart = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs\FreeSpeak.lnk"
    if (-not (Test-Path $ustart)) { throw "per-user Start Menu shortcut missing: $ustart" }
    if ([IO.Path]::GetFullPath((Get-ShortcutTarget $ustart)) -ne [IO.Path]::GetFullPath($pu)) { throw "per-user Start Menu shortcut target mismatch" }
    Assert-NoFirewall
    Start-NoArgsGui $pu 5
    $punins = Join-Path (Split-Path $pu) "unins000.exe"
    $u = Start-Process -FilePath $punins -ArgumentList @("/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART") -Wait -PassThru
    if ($u.ExitCode -ne 0) { throw "per-user uninstaller exited $($u.ExitCode)" }
    Wait-SetupIdle
    $deadline = (Get-Date).AddSeconds(30)
    while ((Test-Path $pu) -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 500 }
    Sync-CiInstalls
    if (Test-Path $pu) {
        Get-Process -ErrorAction SilentlyContinue | Where-Object { $_.ProcessName -like 'FreeSpeak*' -or $_.ProcessName -like '_iu*' } | ForEach-Object { Write-Log ("still running: {0} pid {1}" -f $_.ProcessName, $_.Id) }
        throw "per-user FreeSpeak.exe still present after uninstall (uninstaller exit $($u.ExitCode))"
    }
    if (Test-Path $ustart) { throw "per-user Start Menu shortcut left behind" }
    Write-Log "Per-user install/uninstall passed"
}

if (-not (Test-Path $Setup)) { throw "setup missing: $Setup" }

Test-PerUserInstall

$exe = Install-Setup $Setup

$sub = Get-PeSubsystem $exe
Write-Log "PE subsystem=$sub (2=WINDOWS, 3=CONSOLE)"
if ($sub -ne 2) { throw "FreeSpeak.exe subsystem is $sub; expected 2 (WINDOWS, no console window)" }

# GUI-subsystem binaries do not reliably set $LASTEXITCODE when invoked
# with `&`, and they can panic if a console pipe closes early. Use the
# same Start-Process + redirected-file capture as pack/ci-e2e-update.ps1.
$verBase = Join-Path $env:TEMP ("freespeak-ver-" + [guid]::NewGuid().ToString())
$verOut = "$verBase.out"
$verErr = "$verBase.err"
$verProc = Start-Process -FilePath $exe -ArgumentList "--version" -Wait -PassThru -RedirectStandardOutput $verOut -RedirectStandardError $verErr
$ver = ""
if (Test-Path $verOut) { $ver = (Get-Content $verOut -Raw -ErrorAction SilentlyContinue) }
$verE = ""
if (Test-Path $verErr) { $verE = (Get-Content $verErr -Raw -ErrorAction SilentlyContinue) }
Write-Log ("--version exit {0} stdout={1} stderr={2}" -f $verProc.ExitCode, $ver, $verE)
if ($verProc.ExitCode -ne 0 -or -not $ver) { throw "--version failed (exit $($verProc.ExitCode)): stdout=$ver stderr=$verE" }

$links = Assert-Shortcuts $exe
Assert-Firewall

Start-NoArgsGui $exe $GuiSeconds
Start-NoArgsGui $links.Start $GuiSeconds
Start-NoArgsGui $links.Desktop $GuiSeconds
Assert-SingleInstance $exe $GuiSeconds

Write-Log "Reinstall over the existing install"
$exe2 = Install-Setup $Setup
if (-not (Test-Path $exe2)) { throw "FreeSpeak.exe missing after reinstall" }
$sub2 = Get-PeSubsystem $exe2
if ($sub2 -ne 2) { throw "subsystem changed after reinstall: $sub2" }
Assert-Shortcuts $exe2 | Out-Null
Assert-Firewall
Start-NoArgsGui $exe2 5
Write-Log "Reinstall over existing install succeeded"

if ($Uninstall) {
    $unins = Get-Uninstaller
    if (-not $unins) { throw "uninstaller not found" }
    Write-Log "Silent uninstall $unins"
    $u = Start-Process -FilePath $unins -ArgumentList @("/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART") -Wait -PassThru
    if ($u.ExitCode -ne 0) { throw "Uninstaller exited $($u.ExitCode)" }
    Wait-SetupIdle
    Start-Sleep -Seconds 2
    Sync-CiInstalls
    if (Test-Path $exe2) { throw "FreeSpeak.exe still present after uninstall: $exe2" }
    $appDir = Split-Path $exe2
    if (Test-Path $appDir) { throw "install directory still present after uninstall: $appDir" }
    $start = Join-Path $env:ProgramData "Microsoft\Windows\Start Menu\Programs\FreeSpeak.lnk"
    $desk = Join-Path ([Environment]::GetFolderPath("CommonDesktopDirectory")) "FreeSpeak.lnk"
    if (Test-Path $start) { throw "Start Menu shortcut left behind" }
    if (Test-Path $desk) { throw "Desktop shortcut left behind" }
    Assert-NoFirewall
    Write-Log "Uninstall left no exe, shortcuts, app dir, or firewall rules"
}

Write-Log "Install real-use check passed"
