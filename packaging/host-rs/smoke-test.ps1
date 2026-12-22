# SPDX-License-Identifier: GPL-3.0-or-later
# Installs the MSI silently, checks the installation without a probe, and uninstalls it. The CI runs it on Windows
# with the administrator account. Usage: smoke-test.ps1 <path of openmupp-*.msi> <semantic version of the build>
param(
    [Parameter(Mandatory = $true)][string]$Msi,
    [Parameter(Mandatory = $true)][string]$Version
)
$ErrorActionPreference = "Stop"

$dir = "$env:ProgramFiles\OpenMUPP"
# The PATH entry of the MSI ends with a backslash
$machinePath = { [Environment]::GetEnvironmentVariable("Path", "Machine") -split ";" | ForEach-Object { $_.TrimEnd("\") } }
$menu = "$env:ProgramData\Microsoft\Windows\Start Menu\Programs\OpenMUPP"
$log = if ($env:RUNNER_TEMP) { $env:RUNNER_TEMP } else { $env:TEMP }
$msi = (Resolve-Path $Msi).Path

$run = Start-Process -Wait -PassThru -FilePath msiexec.exe -ArgumentList "/i", "`"$msi`"", "/qn", "/norestart", "/l*v", "`"$log\install.log`""
if ($run.ExitCode -ne 0) { throw "the installation stopped with exit code $($run.ExitCode)" }

foreach ($file in "mupp.exe", "mupp-gui.exe", "FONT-LICENSES.txt") {
    if (-not (Test-Path "$dir\$file")) { throw "$file is missing" }
}
if (-not ((& $machinePath) -contains $dir)) { throw "the folder is not in the PATH" }
foreach ($link in "OpenMUPP GUI.lnk", "OpenMUPP command prompt.lnk") {
    if (-not (Test-Path "$menu\$link")) { throw "the Start menu entry $link is missing" }
}
# libusb is linked into the program: no DLL
if (Get-ChildItem -Recurse -Filter "libusb*.dll" $dir) { throw "the installation has a libusb DLL" }

$output = & "$dir\mupp.exe" --version
if ($LASTEXITCODE -ne 0) { throw "mupp --version stopped with exit code $LASTEXITCODE" }
Write-Host $output
if ("$output" -ne "mupp $Version") { throw "mupp has not the version $Version" }
& "$dir\mupp.exe" --help | Out-Null
if ($LASTEXITCODE -ne 0) { throw "mupp --help stopped with exit code $LASTEXITCODE" }
# The runner has no OpenGL display: the test of mupp-gui does not start the GUI

$run = Start-Process -Wait -PassThru -FilePath msiexec.exe -ArgumentList "/x", "`"$msi`"", "/qn", "/norestart", "/l*v", "`"$log\uninstall.log`""
if ($run.ExitCode -ne 0) { throw "the uninstallation stopped with exit code $($run.ExitCode)" }
$left = @()
if (Test-Path $dir) { $left += "the folder $dir" }
if ((& $machinePath) -contains $dir) { $left += "the PATH entry" }
if (Test-Path $menu) { $left += "the Start menu folder" }
if ($left.Count -gt 0) { throw "the uninstallation left: $($left -join ', ')" }
Write-Host "smoke test passed"
