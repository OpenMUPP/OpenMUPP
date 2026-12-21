# SPDX-License-Identifier: GPL-3.0-or-later
# Builds the MSI of the Rust host tools. Run it in the root of the repository, with a Rust toolchain, WiX 3 and
# cargo-wix (cargo install cargo-wix --locked). Output: build/host-rs/openmupp-<version>-x86_64.msi
# The version is the semantic version for the binaries (OPENMUPP_VERSION) and the numeric version for the MSI.
$ErrorActionPreference = "Stop"

$version = bash packaging/host-rs/version.sh
$msiVersion = bash packaging/host-rs/version.sh msi
$out = Join-Path (Get-Location) "build/host-rs"
New-Item -ItemType Directory -Force $out | Out-Null

Push-Location host-rs
try {
    $env:OPENMUPP_VERSION = $version
    cargo build --release --locked -p mupp -p mupp-gui
    if ($LASTEXITCODE -ne 0) { throw "cargo build stopped with exit code $LASTEXITCODE" }
    # The wxs file of the package mupp has both programs
    cargo wix -p mupp --no-build --nocapture --install-version $msiVersion --output "$out/openmupp-$version-x86_64.msi"
    if ($LASTEXITCODE -ne 0) { throw "cargo wix stopped with exit code $LASTEXITCODE" }
} finally {
    Pop-Location
}
Set-Content -NoNewline -Path "$out/version" -Value $version
Write-Host "openmupp $version (MSI version $msiVersion) in $out"
