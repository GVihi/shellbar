<#
.SYNOPSIS
    Build and run the Neon file manager (work in progress).
.PARAMETER Release
    Run the optimised build.
.EXAMPLE
    powershell -ExecutionPolicy Bypass -File scripts\run-files.ps1
#>
param([switch]$Release)

$ErrorActionPreference = 'Stop'
Set-Location (Split-Path $PSScriptRoot -Parent)

# A running exe is locked on disk and the linker cannot overwrite it.
Get-Process -Name filemanager -ErrorAction SilentlyContinue | Stop-Process -Force

$cargoArgs = @('run', '-p', 'filemanager')
if ($Release) { $cargoArgs += '--release' }

# Runs in the foreground: panics and println! output show up here (debug build keeps its console).
cargo @cargoArgs
