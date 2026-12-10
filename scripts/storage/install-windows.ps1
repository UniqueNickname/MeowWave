# Run under the account that owns the private Storage directory.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Binary,
    [Parameter(Mandatory)][string]$Root,
    [long]$BudgetBytes = 80000000000,
    [long]$ReserveBytes = 5000000000,
    [ValidatePattern('^127\.0\.0\.1:[0-9]{1,5}$')][string]$Listen = '127.0.0.1:8788',
    [string]$TaskName = 'MeowWave Storage'
)
$ErrorActionPreference = 'Stop'
$Binary = (Resolve-Path -LiteralPath $Binary).Path
$Root = (Resolve-Path -LiteralPath $Root).Path
if (-not (Test-Path -LiteralPath $Binary -PathType Leaf) -or
    -not (Test-Path -LiteralPath $Root -PathType Container)) {
    throw 'Binary and Storage directory must exist.'
}
if (-not (Test-Path -LiteralPath (Join-Path $Root 'node-credential.json') -PathType Leaf)) {
    throw 'Pair the Storage node before installing autostart.'
}
if ($BudgetBytes -le 0 -or $ReserveBytes -lt 0 -or $Root.Contains('"') -or $Root.EndsWith('\')) {
    throw 'Invalid limits or Storage path (use a directory without a trailing slash).'
}
$port = [int]($Listen.Split(':')[1])
if ($port -lt 1 -or $port -gt 65535) { throw 'Invalid port.' }
$user = [System.Security.Principal.WindowsIdentity]::GetCurrent().Name
$arguments = 'serve "{0}" {1} {2} {3}' -f $Root, $BudgetBytes, $ReserveBytes, $Listen
$action = New-ScheduledTaskAction -Execute $Binary -Argument $arguments -WorkingDirectory (Split-Path $Binary)
$trigger = New-ScheduledTaskTrigger -AtLogOn -User $user
$principal = New-ScheduledTaskPrincipal -UserId $user -LogonType Interactive -RunLevel Limited
$settings = New-ScheduledTaskSettingsSet -RestartCount 3 -RestartInterval (New-TimeSpan -Minutes 1) `
    -ExecutionTimeLimit ([TimeSpan]::Zero) -MultipleInstances IgnoreNew `
    -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -StartWhenAvailable
Register-ScheduledTask -TaskName $TaskName -Action $action -Trigger $trigger -Principal $principal -Settings $settings
Write-Host "Registered $TaskName. Start-ScheduledTask -TaskName '$TaskName'"
