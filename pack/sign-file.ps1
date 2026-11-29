param(
  [Parameter(Mandatory = $true, Position = 0)]
  [string]$FilePath
)
$ErrorActionPreference = "Stop"
# The certificate is in the CurrentUser store (imported by the workflow), so no password
# goes on signtool's command line, where other programs on the PC can read it.
$thumb = $env:FREESPEAK_SIGN_THUMBPRINT
if (-not $thumb -or $thumb -notmatch '^[0-9A-Fa-f]{40}$') {
  throw "Signing environment is not configured."
}
if (-not (Test-Path $FilePath)) {
  throw "File to sign was not found: $FilePath"
}
$signtool = @(
  Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\x64\signtool.exe" -ErrorAction SilentlyContinue
  Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\App Certification Kit\signtool.exe" -ErrorAction SilentlyContinue
) | Sort-Object FullName -Descending | Select-Object -First 1
if (-not $signtool) {
  throw "signtool.exe not found. The Windows SDK is required to sign."
}
& $signtool.FullName sign /fd SHA256 /td SHA256 /tr http://timestamp.digicert.com /s My /sha1 $thumb $FilePath
if ($LASTEXITCODE -ne 0) {
  throw "signtool failed for $FilePath"
}
