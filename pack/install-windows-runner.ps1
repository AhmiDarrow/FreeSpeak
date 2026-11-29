<#
.SYNOPSIS
  Install a self-hosted GitHub Actions runner on this Windows PC for
  AhmiDarrow/FreeSpeak, plus the tools the Windows installer gate needs.

.DESCRIPTION
  Run once from an elevated PowerShell (Start, type PowerShell, right-click,
  Run as administrator):

    gh auth login                      # as AhmiDarrow, scopes repo + workflow
    Set-ExecutionPolicy -Scope Process Bypass -Force
    .\install-windows-runner.ps1       # or add -Interactive, see below

  A short-lived registration token is fetched with gh at run time. It is
  never printed or written to disk. The official runner is pinned and
  checksum-verified.

  Runner:   v2.338.2 (official, actions/runner)
  Download: https://github.com/actions/runner/releases/download/v2.338.2/actions-runner-win-x64-2.338.2.zip
  SHA-256:  a1f17aa987fc8158bc7521d284912267a0d01b7c2c4684b33c86783b5e8221cc
  Labels:   self-hosted, windows, x64
  Folder:   C:\actions-runner\freespeak

.PARAMETER InstallDir
  Where to unpack the runner. Default C:\actions-runner\freespeak

.PARAMETER RunnerName
  Runner name shown on GitHub. Default: this computer's name.

.PARAMETER SkipPrereqs
  Only register and start the runner; do not install Git, Rust, VS, etc.

.PARAMETER Interactive
  Instead of a Windows service, start the runner at logon in your own
  desktop session (a scheduled task). Use this if you want the
  four-platform room to take real Windows screenshots: a service runs in
  session 0 and cannot see the desktop.
#>
[CmdletBinding()]
param(
    [string]$InstallDir = 'C:\actions-runner\freespeak',
    [string]$RunnerName = $env:COMPUTERNAME,
    [switch]$SkipPrereqs,
    [switch]$Interactive
)

$ErrorActionPreference = 'Stop'
$Repo = 'AhmiDarrow/FreeSpeak'
$RepoUrl = 'https://github.com/AhmiDarrow/FreeSpeak'
$RunnerVersion = '2.338.2'
$RunnerZip = 'actions-runner-win-x64-' + $RunnerVersion + '.zip'
$RunnerUrl = 'https://github.com/actions/runner/releases/download/v' + $RunnerVersion + '/' + $RunnerZip
$RunnerSha256 = 'a1f17aa987fc8158bc7521d284912267a0d01b7c2c4684b33c86783b5e8221cc'
$RunnerLabels = 'self-hosted,windows,x64'
$RustupHome = 'C:\Program Files\Rustup'
$CargoHome = 'C:\Program Files\Cargo'
$GitDir = Join-Path $env:ProgramFiles 'Git'

function Test-Admin {
    $id = [Security.Principal.WindowsIdentity]::GetCurrent()
    $p = New-Object Security.Principal.WindowsPrincipal($id)
    return $p.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
}

function Update-SessionPath {
    $machine = [Environment]::GetEnvironmentVariable('Path', 'Machine')
    $user = [Environment]::GetEnvironmentVariable('Path', 'User')
    $env:Path = $machine + ';' + $user
}

function Add-MachinePath([string]$Dir) {
    if (-not (Test-Path $Dir)) { return }
    $current = [Environment]::GetEnvironmentVariable('Path', 'Machine')
    $parts = $current -split ';'
    if ($parts -notcontains $Dir) {
        [Environment]::SetEnvironmentVariable('Path', ($current.TrimEnd(';') + ';' + $Dir), 'Machine')
    }
    Update-SessionPath
}

function Install-WingetPackage([string]$Id, [string[]]$ExtraArgs = @()) {
    Write-Host ('Installing {0} (winget)...' -f $Id)
    $wingetArgs = @('install', '-e', '--id', $Id, '--accept-package-agreements', '--accept-source-agreements', '-h') + $ExtraArgs
    & winget @wingetArgs
    # -1978335189 means already installed.
    if ($LASTEXITCODE -ne 0 -and $LASTEXITCODE -ne -1978335189) {
        Write-Warning ('winget install {0} exited {1}' -f $Id, $LASTEXITCODE)
    }
}

function Show-Tool([string]$Label, $Path) {
    if ($Path) {
        Write-Host ('  OK       {0}: {1}' -f $Label, $Path)
        return $true
    }
    Write-Host ('  MISSING  {0}' -f $Label)
    return $false
}

if (-not (Test-Admin)) {
    throw 'Re-run this script from an elevated PowerShell (Run as administrator).'
}

# --- gh login check (tokens are never printed) ------------------------------
if (-not (Get-Command gh -ErrorAction SilentlyContinue)) {
    if (Get-Command winget -ErrorAction SilentlyContinue) {
        Install-WingetPackage 'GitHub.cli'
        Add-MachinePath (Join-Path $env:ProgramFiles 'GitHub CLI')
    }
    if (-not (Get-Command gh -ErrorAction SilentlyContinue)) {
        throw 'GitHub CLI (gh) is required: install it from https://cli.github.com/, run gh auth login as AhmiDarrow, then re-run this script.'
    }
}
$auth = (& gh auth status 2>&1 | Out-String)
if ($LASTEXITCODE -ne 0 -or $auth -notmatch 'account AhmiDarrow') {
    throw 'gh is not logged in as AhmiDarrow. Run: gh auth login   (scopes repo and workflow), then re-run this script.'
}
if ($auth -notmatch 'workflow') {
    Write-Warning 'The gh login may lack the workflow scope. If registration fails, run: gh auth refresh -s repo,workflow'
}

# --- Prerequisites for the installer gate ------------------------------------
if (-not $SkipPrereqs) {
    Write-Host 'Installing prerequisites for the FreeSpeak Windows jobs...'
    if (Get-Command winget -ErrorAction SilentlyContinue) {
        Install-WingetPackage 'Git.Git'
        Install-WingetPackage 'Python.Python.3.12' @('--scope', 'machine')
        Write-Host 'Installing Visual Studio 2022 Build Tools (MSVC + Windows 11 SDK, which has signtool). This can take 15-30 minutes...'
        $vsOverride = '--wait --quiet --norestart --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended --add Microsoft.VisualStudio.Component.Windows11SDK.22621'
        Install-WingetPackage 'Microsoft.VisualStudio.2022.BuildTools' @('--override', $vsOverride)
        Install-WingetPackage 'JRSoftware.InnoSetup' @('--scope', 'machine')
    } else {
        Write-Warning 'winget not found. Install Git for Windows, Python 3, VS 2022 Build Tools (MSVC + Windows SDK) and Inno Setup 6 by hand.'
    }
    Update-SessionPath

    # Workflows use shell: bash, so Git for Windows bash must be on the machine PATH.
    Add-MachinePath (Join-Path $GitDir 'bin')
    Add-MachinePath (Join-Path $GitDir 'cmd')

    # Cargo vendor trees have long paths.
    New-ItemProperty -Path 'HKLM:\SYSTEM\CurrentControlSet\Control\FileSystem' -Name 'LongPathsEnabled' -Value 1 -PropertyType DWORD -Force | Out-Null
    & git config --system core.longpaths true

    # Machine-wide Rust (MSVC host) so the runner service account can use it.
    New-Item -ItemType Directory -Force -Path $RustupHome, $CargoHome | Out-Null
    [Environment]::SetEnvironmentVariable('RUSTUP_HOME', $RustupHome, 'Machine')
    [Environment]::SetEnvironmentVariable('CARGO_HOME', $CargoHome, 'Machine')
    $env:RUSTUP_HOME = $RustupHome
    $env:CARGO_HOME = $CargoHome
    $rustup = Join-Path $CargoHome 'bin\rustup.exe'
    if (-not (Test-Path $rustup)) {
        $init = Join-Path $env:TEMP 'rustup-init.exe'
        Invoke-WebRequest -UseBasicParsing -Uri 'https://static.rust-lang.org/rustup/dist/x86_64-pc-windows-msvc/rustup-init.exe' -OutFile $init
        & $init -y --no-modify-path --default-toolchain stable --default-host x86_64-pc-windows-msvc --profile minimal -c clippy -c rustfmt
        if ($LASTEXITCODE -ne 0) { throw 'rustup-init failed' }
    } else {
        & $rustup toolchain install stable-x86_64-pc-windows-msvc --profile minimal -c clippy -c rustfmt
        & $rustup default stable-x86_64-pc-windows-msvc
    }
    Add-MachinePath (Join-Path $CargoHome 'bin')
    # The runner service (NETWORK SERVICE) must be able to update toolchains.
    foreach ($d in @($RustupHome, $CargoHome)) {
        & icacls $d /grant '*S-1-5-20:(OI)(CI)M' /T /Q | Out-Null
    }

    # Fallback for Inno Setup if winget did not install it.
    $isccDefault = Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 6\ISCC.exe'
    if (-not (Test-Path $isccDefault) -and -not (Get-Command iscc -ErrorAction SilentlyContinue)) {
        if (-not (Get-Command choco -ErrorAction SilentlyContinue)) {
            Write-Host 'Installing Chocolatey (for Inno Setup)...'
            Set-ExecutionPolicy Bypass -Scope Process -Force
            [System.Net.ServicePointManager]::SecurityProtocol = [System.Net.ServicePointManager]::SecurityProtocol -bor 3072
            Invoke-Expression ((New-Object System.Net.WebClient).DownloadString('https://community.chocolatey.org/install.ps1'))
            Add-MachinePath (Join-Path $env:ProgramData 'chocolatey\bin')
        }
        & choco install innosetup --no-progress -y
    }
}
Update-SessionPath

# --- Prerequisite report ------------------------------------------------------
Write-Host ''
Write-Host 'Prerequisite check (Windows CI + installer gate):'
$ok = $true
$ok = (Show-Tool 'git' (Get-Command git -ErrorAction SilentlyContinue).Source) -and $ok
$bash = @((Join-Path $GitDir 'bin\bash.exe'), (Join-Path $GitDir 'usr\bin\bash.exe')) | Where-Object { Test-Path $_ } | Select-Object -First 1
$ok = (Show-Tool 'bash (Git for Windows)' $bash) -and $ok
$ok = (Show-Tool 'python' (Get-Command python -ErrorAction SilentlyContinue).Source) -and $ok
$ok = (Show-Tool 'gh' (Get-Command gh -ErrorAction SilentlyContinue).Source) -and $ok
$ok = (Show-Tool 'cargo (Rust, MSVC host)' (Get-Command cargo -ErrorAction SilentlyContinue).Source) -and $ok
$iscc = @(
    (Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 6\ISCC.exe'),
    (Join-Path $env:ProgramFiles 'Inno Setup 6\ISCC.exe'),
    (Join-Path $env:USERPROFILE 'scoop\apps\inno-setup\current\ISCC.exe'),
    (Join-Path $env:USERPROFILE 'scoop\shims\iscc.exe')
) | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $iscc) { $iscc = (Get-Command iscc -ErrorAction SilentlyContinue).Source }
$ok = (Show-Tool 'ISCC.exe (Inno Setup 6)' $iscc) -and $ok
$signtool = Get-ChildItem -ErrorAction SilentlyContinue -Path (Join-Path ${env:ProgramFiles(x86)} 'Windows Kits\10\bin\*\x64\signtool.exe') | Sort-Object FullName -Descending | Select-Object -First 1
$ok = (Show-Tool 'signtool (Windows SDK)' $(if ($signtool) { $signtool.FullName } else { $null })) -and $ok
$vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
$vs = $null
if (Test-Path $vswhere) {
    $vs = & $vswhere -latest -products '*' -requires 'Microsoft.VisualStudio.Component.VC.Tools.x86.x64' -property installationPath
}
$ok = (Show-Tool 'MSVC build tools' $vs) -and $ok
if (-not $ok) {
    Write-Warning 'Some prerequisites are missing. The runner is still registered, but Windows jobs will fail until the MISSING lines are fixed. Re-running this script is safe.'
}

# --- Download and verify the runner ------------------------------------------
Write-Host ''
Write-Host ('Downloading the official runner v{0}...' -f $RunnerVersion)
New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
$zipPath = Join-Path $InstallDir $RunnerZip
if (-not (Test-Path $zipPath)) {
    Invoke-WebRequest -UseBasicParsing -Uri $RunnerUrl -OutFile $zipPath
}
$got = (Get-FileHash $zipPath -Algorithm SHA256).Hash.ToLower()
if ($got -ne $RunnerSha256) {
    Remove-Item $zipPath -Force
    throw ('Runner zip SHA-256 {0} does not match {1}; deleted it. Re-run to download again.' -f $got, $RunnerSha256)
}
$config = Join-Path $InstallDir 'config.cmd'
if (-not (Test-Path $config)) {
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    [System.IO.Compression.ZipFile]::ExtractToDirectory($zipPath, $InstallDir)
}

# --- Register (token fetched now, never printed or saved) --------------------
Write-Host 'Requesting a short-lived registration token (not printed)...'
$token = (& gh api -X POST ('repos/' + $Repo + '/actions/runners/registration-token') --jq '.token')
if ($LASTEXITCODE -ne 0 -or -not $token -or $token.Length -lt 20) {
    throw 'Could not get a registration token. Check that gh is logged in as AhmiDarrow with repo and workflow scopes.'
}

Push-Location $InstallDir
try {
    if (Test-Path (Join-Path $InstallDir '.runner')) {
        Write-Host 'A runner is already configured here; removing it first.'
        Get-Service -Name 'actions.runner.*' -ErrorAction SilentlyContinue | Stop-Service -ErrorAction SilentlyContinue
        & $config remove --token $token | Out-Null
    }
    $cfgArgs = @('--url', $RepoUrl, '--token', $token, '--name', $RunnerName, '--labels', $RunnerLabels, '--work', '_work', '--unattended', '--replace')
    if (-not $Interactive) {
        # Windows service under NETWORK SERVICE; starts at boot.
        $cfgArgs += '--runasservice'
    }
    & $config @cfgArgs
    if ($LASTEXITCODE -ne 0) { throw 'config.cmd failed' }
} finally {
    Pop-Location
    $token = $null
    $cfgArgs = $null
    [GC]::Collect()
}

if ($Interactive) {
    # Start run.cmd at logon in this user's desktop session.
    $run = Join-Path $InstallDir 'run.cmd'
    $action = New-ScheduledTaskAction -Execute $run -WorkingDirectory $InstallDir
    $trigger = New-ScheduledTaskTrigger -AtLogOn -User ($env:USERDOMAIN + '\' + $env:USERNAME)
    $settings = New-ScheduledTaskSettingsSet -ExecutionTimeLimit ([TimeSpan]::Zero) -RestartCount 999 -RestartInterval (New-TimeSpan -Minutes 1) -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries
    Register-ScheduledTask -TaskName 'FreeSpeak GitHub runner' -Action $action -Trigger $trigger -Settings $settings -RunLevel Highest -Force | Out-Null
    Start-ScheduledTask -TaskName 'FreeSpeak GitHub runner'
    Write-Host 'Runner registered; it runs at logon in your session (task: FreeSpeak GitHub runner).'
} else {
    $svcObj = Get-Service -Name 'actions.runner.*' -ErrorAction SilentlyContinue | Where-Object { $_.Name -like ('*' + $RunnerName + '*') } | Select-Object -First 1
    if ($svcObj) {
        Set-Service -Name $svcObj.Name -StartupType Automatic
        if ($svcObj.Status -ne 'Running') { Start-Service -Name $svcObj.Name }
        Write-Host ('Runner service {0} is running and starts at boot.' -f $svcObj.Name)
    } else {
        Write-Warning 'Runner service not found; check services.msc for GitHub Actions Runner.'
    }
}

# Let the workflows add their Windows jobs now that a Windows runner exists.
& gh variable set FREESPEAK_WINDOWS_RUNNER --body 'true' --repo $Repo
if ($LASTEXITCODE -ne 0) {
    Write-Warning 'Could not set the repo variable FREESPEAK_WINDOWS_RUNNER=true; Windows jobs stay skipped until it is set.'
}

Write-Host ''
Write-Host 'Done. Check the runner is online with:'
Write-Host ('  gh api repos/' + $Repo + '/actions/runners --jq ''.runners[] | {name, status, labels: [.labels[].name]}''')
Write-Host 'Workflows use  runs-on: [self-hosted, windows]'
