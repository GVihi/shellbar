<#
.SYNOPSIS
    Build ShellBar.
.PARAMETER Release
    Build the optimised binary (target\release\shellbar.exe) instead of the debug one.
.EXAMPLE
    powershell -ExecutionPolicy Bypass -File scripts\build.ps1 -Release
#>
param([switch]$Release)

$ErrorActionPreference = 'Stop'
Set-Location (Split-Path $PSScriptRoot -Parent)

if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    throw "cargo not found. Install Rust from https://rustup.rs and reopen the terminal."
}

$cargoArgs = @('build')
$profileDir = 'debug'
if ($Release) {
    $cargoArgs += '--release'
    $profileDir = 'release'
}

# A running exe is locked on disk and the linker cannot overwrite it.
& "$PSScriptRoot\stop.ps1"

cargo @cargoArgs
if ($LASTEXITCODE -ne 0) { throw "cargo build failed (exit code $LASTEXITCODE)" }

Write-Host "Built: $(Resolve-Path "target\$profileDir\shellbar.exe")"
