# SPDX-License-Identifier: GPL-3.0-or-later
# PyInstaller build of mupp and mupp-gui, then the Inno Setup installer. Run it in the root of the repository, on
# Windows, with Python 3.9 to 3.13 and Inno Setup 6 (iscc). Output: build/windows/openmupp/ and
# build/windows/openmupp-setup-<version>.exe. The CI runs it (.github/workflows/windows-installer.yml).
$ErrorActionPreference = "Stop"

function Invoke-Native {
    & $args[0] $args[1..($args.Length - 1)]
    if ($LASTEXITCODE -ne 0) { throw "$($args -join ' ') failed with exit code $LASTEXITCODE" }
}

# Fixed versions give the same build each time. They are the versions of the Linux packages (packaging/linux/build.sh).
Invoke-Native python -m pip install "./host[gui]" "PySide6==6.8.1" "pyinstaller==6.11.1" setuptools-scm

New-Item -ItemType Directory -Force build/windows | Out-Null
Push-Location host
$version = (python -m setuptools_scm).Trim()
Pop-Location
Set-Content -NoNewline -Path build/windows/version -Value $version

# The same PyInstaller configuration as the Linux packages
Invoke-Native pyinstaller --noconfirm --distpath build/windows --workpath build/windows/work packaging/linux/openmupp.spec
# Without these files, the programs start but find no probe or show no window
foreach ($pattern in "libusb*.dll", "qwindows.dll", "qoffscreen.dll") {
    if (-not (Get-ChildItem -Recurse -Filter $pattern build/windows/openmupp)) { throw "$pattern is missing in the build" }
}

# "+" of a local version is not good in a file name. Inno Setup shows the version text as it is.
$fileVersion = $version -replace "\+", "-"
Invoke-Native iscc "/DAppVersion=$version" "/DFileVersion=$fileVersion" "/O$PWD/build/windows" packaging/windows/openmupp.iss
Write-Host "openmupp $version in build/windows"
