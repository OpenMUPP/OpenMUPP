# SPDX-License-Identifier: GPL-3.0-or-later
# Installs the installer silently, checks the installation without a probe, and uninstalls it. The CI runs it on
# Windows with the administrator account. Usage: smoke-test.ps1 <path of openmupp-setup-*.exe>
param([Parameter(Mandatory = $true)][string]$Installer)
$ErrorActionPreference = "Stop"

$dir = "C:\openmupp-smoke"
$machinePath = { [Environment]::GetEnvironmentVariable("Path", "Machine") -split ";" }
$log = if ($env:RUNNER_TEMP) { $env:RUNNER_TEMP } else { $env:TEMP }

# The installer is a GUI program: "&" does not wait for it, Start-Process -Wait does
$run = Start-Process -Wait -PassThru -FilePath $Installer -ArgumentList "/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/SP-", "/TASKS=addtopath", "/DIR=$dir", "/LOG=$log\install.log"
if ($run.ExitCode -ne 0) { throw "the installer stopped with exit code $($run.ExitCode)" }

foreach ($file in "mupp.exe", "mupp-gui.exe", "unins000.exe") {
    if (-not (Test-Path "$dir\$file")) { throw "$file is missing" }
}
if (-not (Get-ChildItem -Recurse -Filter "libusb*.dll" $dir)) { throw "the libusb DLL is missing" }
if (-not ((& $machinePath) -contains $dir)) { throw "the folder is not in the PATH" }
$menu = "$env:ProgramData\Microsoft\Windows\Start Menu\Programs\OpenMUPP"
foreach ($link in "OpenMUPP GUI.lnk", "OpenMUPP command prompt.lnk") {
    if (-not (Test-Path "$menu\$link")) { throw "the Start menu entry $link is missing" }
}

& "$dir\mupp.exe" --help | Out-Null
if ($LASTEXITCODE -ne 0) { throw "mupp --help stopped with exit code $LASTEXITCODE" }

# The GUI has no console. It must run until Stop-Process ends it.
$env:QT_QPA_PLATFORM = "offscreen"
$gui = Start-Process -FilePath "$dir\mupp-gui.exe" -PassThru
Start-Sleep -Seconds 10
if ($gui.HasExited) { throw "mupp-gui stopped with exit code $($gui.ExitCode)" }
Stop-Process -Id $gui.Id -Force
Remove-Item Env:QT_QPA_PLATFORM

$run = Start-Process -Wait -PassThru -FilePath "$dir\unins000.exe" -ArgumentList "/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/LOG=$log\uninstall.log"
if ($run.ExitCode -ne 0) { throw "the uninstaller stopped with exit code $($run.ExitCode)" }
# The uninstaller can finish its work in a second process, and it changes the PATH after it deletes the files. So wait
# until everything is gone.
$uninstallKey = "HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{6E0B5B0A-3C0E-4D55-9F1C-5B0E0A0D4F21}_is1"
$left = {
    $items = @()
    if (Test-Path $dir) { $items += "the folder $dir" }
    if ((& $machinePath) -contains $dir) { $items += "the PATH entry" }
    if (Test-Path $menu) { $items += "the Start menu folder" }
    if (Test-Path $uninstallKey) { $items += "the uninstall key" }
    $items
}
$deadline = (Get-Date).AddSeconds(60)
while ((& $left).Count -gt 0 -and (Get-Date) -lt $deadline) { Start-Sleep -Seconds 2 }
$remaining = & $left
if ($remaining.Count -gt 0) {
    if (Test-Path $dir) { Get-ChildItem -Recurse -Force $dir | ForEach-Object FullName }
    throw "the uninstaller left: $($remaining -join ', ')"
}
Write-Host "smoke test passed"
