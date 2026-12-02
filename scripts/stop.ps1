<#
.SYNOPSIS
    Stop any running ShellBar instance. Silent if there is none.
#>
Get-Process -Name shellbar -ErrorAction SilentlyContinue | Stop-Process -Force
exit 0
