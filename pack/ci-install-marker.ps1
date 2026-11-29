# Dot-sourced by the Windows CI scripts. The runner is the owner's own PC, so CI may only
# replace, stop or uninstall a FreeSpeak it installed itself. The marker lists those
# installs, one FreeSpeak.exe path a line, and goes away once CI has uninstalled them all;
# a FreeSpeak anywhere else is the owner's ("Protect this PC" in windows-installer.yml).
$CiMarker = Join-Path $env:LOCALAPPDATA 'FreeSpeakCI\installed-by-ci.txt'
$CiInstallPaths = @('C:\Program Files\FreeSpeak\FreeSpeak.exe', (Join-Path $env:LOCALAPPDATA 'Programs\FreeSpeak\FreeSpeak.exe'))

function Get-CiInstalls {
    if (-not (Test-Path $CiMarker)) { return @() }
    # An older marker held only a run number; it names no install, so it vouches for none.
    return @(Get-Content $CiMarker | Where-Object { $CiInstallPaths -contains $_ })
}

# Before a setup runs: whichever place it installs to is CI's. "Protect this PC" has already
# refused to run over an install that is not CI's, so a copy appearing now is this job's.
function Add-CiInstallPending {
    New-Item -ItemType Directory -Force -Path (Split-Path $CiMarker) | Out-Null
    Set-Content -Path $CiMarker -Value $CiInstallPaths
}

# After a setup or an uninstall: keep only the CI installs that are still there.
function Sync-CiInstalls {
    $left = @(Get-CiInstalls | Where-Object { Test-Path $_ })
    if ($left.Count -gt 0) {
        Set-Content -Path $CiMarker -Value $left
    } else {
        Remove-Item $CiMarker -Force -ErrorAction SilentlyContinue
    }
}
