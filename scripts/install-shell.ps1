<#
.SYNOPSIS
    Make ShellBar this user's shell INSTEAD of explorer.exe. Takes effect at the next sign-in.

.DESCRIPTION
    Builds the release exe, copies it to %LOCALAPPDATA%\ShellBar, and sets the per-user
    Winlogon "Shell" value. Nothing system-wide is touched: undo it with restore-shell.ps1.

    DO THIS ONLY IN THE VM, AND TAKE A CHECKPOINT/SNAPSHOT FIRST.

    With no Explorer there is no desktop (black background, no icons), no system tray and no
    Start menu - only what ShellBar itself provides. Recovery if you get stuck:
      Ctrl+Shift+Esc -> File -> Run new task -> powershell -> run scripts\restore-shell.ps1 -StartExplorer
    or simply revert the VM checkpoint.
#>
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent

Write-Host "This replaces explorer.exe as your shell at next sign-in." -ForegroundColor Yellow
Write-Host "Only continue inside the VM, with a checkpoint taken." -ForegroundColor Yellow
if ((Read-Host "Type YES to continue") -ne 'YES') { Write-Host "Aborted."; exit 1 }

& "$PSScriptRoot\build.ps1" -Release

$installDir = Join-Path $env:LOCALAPPDATA 'ShellBar'
$exe = Join-Path $installDir 'shellbar.exe'
New-Item -ItemType Directory -Force $installDir | Out-Null
Copy-Item (Join-Path $root 'target\release\shellbar.exe') $exe -Force

$key = 'HKCU:\Software\Microsoft\Windows NT\CurrentVersion\Winlogon'
if (-not (Test-Path $key)) { New-Item -Path $key -Force | Out-Null }
Set-ItemProperty -Path $key -Name Shell -Value "`"$exe`" --edge bottom"

Write-Host ""
Write-Host "Installed to $exe"
Write-Host "Sign out and back in to start using ShellBar as the shell."
Write-Host "To undo: scripts\restore-shell.ps1"
