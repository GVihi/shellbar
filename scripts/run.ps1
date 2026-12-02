<#
.SYNOPSIS
    Build and run ShellBar next to Explorer (safe development mode).
.PARAMETER Edge
    Screen edge to dock to. 'top' (default) avoids Explorer's own bottom taskbar.
.PARAMETER Release
    Run the optimised build.
.EXAMPLE
    powershell -ExecutionPolicy Bypass -File scripts\run.ps1
    powershell -ExecutionPolicy Bypass -File scripts\run.ps1 -Edge bottom -Release
#>
param(
    [ValidateSet('top', 'bottom')][string]$Edge = 'top',
    [switch]$Release
)

$ErrorActionPreference = 'Stop'
Set-Location (Split-Path $PSScriptRoot -Parent)

& "$PSScriptRoot\stop.ps1"

$cargoArgs = @('run')
if ($Release) { $cargoArgs += '--release' }
$cargoArgs += @('--', '--edge', $Edge)

# Runs in the foreground: panics and println! output show up here (debug build keeps its console).
# Ctrl+C or the bar's right-click menu -> "Quit ShellBar" ends it.
cargo @cargoArgs
