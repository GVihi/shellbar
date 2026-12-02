<#
.SYNOPSIS
    Undo install-shell.ps1: go back to Explorer as the shell.
.PARAMETER StartExplorer
    Also start explorer.exe right now (use this when you are currently in a session without one).
.EXAMPLE
    powershell -ExecutionPolicy Bypass -File scripts\restore-shell.ps1 -StartExplorer
#>
param([switch]$StartExplorer)

$key = 'HKCU:\Software\Microsoft\Windows NT\CurrentVersion\Winlogon'
Remove-ItemProperty -Path $key -Name Shell -ErrorAction SilentlyContinue
Write-Host "Per-user shell override removed; Explorer will be the shell at next sign-in."

if ($StartExplorer) {
    & "$PSScriptRoot\stop.ps1"
    Start-Process explorer.exe
    Write-Host "Started explorer.exe."
}
