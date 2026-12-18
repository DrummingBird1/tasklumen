# Installs, checks, installs again, replaces Windows Task Manager and back, and uninstalls the setup
# that `cargo xtask package` has made. Then it compares Windows with how it was before. It changes
# the PC, so it runs only on the throwaway machines of GitHub, as administrator.
#
# The per-user copy is installed and checked too. Its uninstall belongs to `tasklumen.exe
# --uninstall`, which the app does not have yet, so this script removes that copy by hand.
param(
    [Parameter(Mandatory)] [string] $Setup,
    [int] $TimeoutSeconds = 180
)
$ErrorActionPreference = 'Stop'
$Setup = (Resolve-Path $Setup).Path
$version = (Get-Item $Setup).VersionInfo.ProductVersion
$failures = [System.Collections.Generic.List[string]]::new()

$machine = Join-Path $env:ProgramFiles 'Tasklumen'
$perUser = Join-Path $env:LOCALAPPDATA 'Programs\Tasklumen'
$keys = @{
    Machine = 'HKLM:\SOFTWARE\Tasklumen'
    MachineEntry = 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Tasklumen'
    UserEntry = 'HKCU:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Tasklumen'
    EventSource = 'HKLM:\SYSTEM\CurrentControlSet\Services\EventLog\Application\Tasklumen'
    TaskManager = 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\taskmgr.exe'
}
$programs = 'tasklumen.exe', 'tl.exe', 'tasklumen-launcher.exe', 'tasklumen-elevate.exe',
    'tasklumen-service.exe', 'tasklumen-setup.exe', 'tasklumen-shim.exe'

function Check([bool] $condition, [string] $what) {
    if ($condition) { Write-Host "  ok    $what" } else { Write-Host "  FAIL  $what"; $failures.Add($what) }
}

# Starts a program, waits for it and returns its exit code. A program that hangs is ended.
function Invoke-Program([string] $program, [string[]] $words) {
    Write-Host "> $program $($words -join ' ')"
    $process = Start-Process $program $words -PassThru -NoNewWindow
    $null = $process.Handle
    if (-not $process.WaitForExit($TimeoutSeconds * 1000)) {
        $process.Kill()
        return -1
    }
    $process.ExitCode
}

# A command line as the uninstall entry holds it: a quoted program, then words.
function Invoke-Line([string] $line) {
    if ($line -notmatch '^"([^"]+)"\s*(.*)$') { throw "not a command line: $line" }
    Invoke-Program $Matches[1] ($Matches[2] -split ' ' | Where-Object { $_ })
}

function Get-Value([string] $key, [string] $name) {
    (Get-ItemProperty $key -Name $name -ErrorAction SilentlyContinue).$name
}

# What Windows knows about us, to compare before and after.
function Get-Traces {
    [ordered]@{
        Folders = @($machine, $perUser | Where-Object { Test-Path $_ })
        Keys = @($keys.Machine, $keys.MachineEntry, $keys.UserEntry, $keys.EventSource |
            Where-Object { Test-Path $_ })
        Service = @(Get-Service TasklumenSvc -ErrorAction SilentlyContinue).Count
        Tasks = @(Get-ScheduledTask -TaskPath '\Tasklumen\' -ErrorAction SilentlyContinue).Count
        Debugger = "$(Get-Value $keys.TaskManager 'Debugger')"
        Shortcuts = @(Get-ChildItem "$env:ProgramData\Microsoft\Windows\Start Menu",
            "$env:APPDATA\Microsoft\Windows\Start Menu" -Recurse -Filter 'Tasklumen*.lnk' `
            -ErrorAction SilentlyContinue).Count
        Running = @(Get-Process | Where-Object { $_.Path -and $_.Path -like '*\Tasklumen\*' }).Count
    } | ConvertTo-Json -Compress
}

function Show-Diagnostics {
    Write-Host '--- LastResult and Journal'
    Get-ItemProperty 'HKLM:\SOFTWARE\Tasklumen\Setup' -ErrorAction SilentlyContinue | Format-List | Out-Host
    Write-Host '--- Application log'
    # Throws instead of returning nothing once the source is gone.
    try {
        Get-WinEvent -FilterHashtable @{ LogName = 'Application'; ProviderName = 'Tasklumen' } -MaxEvents 20 `
            -ErrorAction Stop | Format-List TimeCreated, Id, Message | Out-Host
    } catch { Write-Host "  none: $($_.Exception.Message)" }
    Write-Host '--- Files'
    Get-ChildItem $machine, $perUser -Recurse -ErrorAction SilentlyContinue | Select-Object FullName, Length | Out-Host
}

Write-Host "Setup $Setup, version $version"
$before = Get-Traces
Write-Host "Before: $before"

Write-Host "`n== Install for everybody"
Check ((Invoke-Program $Setup '--silent', '--machine', '--no-update-check') -eq 0) 'setup ends with 0'
$app = Join-Path $machine "app-$version"
foreach ($name in $programs) { Check (Test-Path (Join-Path $app $name)) "app-$version\$name" }
Check (Test-Path (Join-Path $app 'files.lst')) 'files.lst'
Check (Test-Path (Join-Path $machine 'tasklumen-launcher.exe')) 'launcher at its stable path'
# The shim is tl.exe there, so that other programs can name one path for every version.
Check (Test-Path (Join-Path $machine 'tl.exe')) 'shim at its stable path'
Check ((Get-Value $keys.Machine 'CurrentVersion') -eq $version) 'CurrentVersion'
Check ("$(Get-Value $keys.Machine 'InstallDir')".TrimEnd('\') -eq $machine) 'InstallDir'
Check ((Get-Value $keys.MachineEntry 'DisplayName') -eq 'Tasklumen') 'entry: DisplayName without a version'
Check ((Get-Value $keys.MachineEntry 'DisplayVersion') -eq $version) 'entry: DisplayVersion'
Check ((Get-Value $keys.MachineEntry 'Publisher') -eq 'Solvaris') 'entry: Publisher'
Check ([bool](Get-Value $keys.MachineEntry 'QuietUninstallString')) 'entry: QuietUninstallString'
Check (Test-Path $keys.EventSource) 'event source'
$service = Get-CimInstance Win32_Service -Filter "Name='TasklumenSvc'"
Check ([bool]$service) 'service exists'
Check ($service -and $service.PathName -like "*app-$version\tasklumen-service.exe*") 'service runs the new file'
Check ($service -and $service.State -eq 'Stopped') 'service is stopped again'
# Only SYSTEM and administrators may change what runs with their rights.
$acl = Get-Acl $machine -ErrorAction SilentlyContinue
$writers = $acl.Access | Where-Object {
    $_.AccessControlType -eq 'Allow' -and
    ($_.FileSystemRights -band [System.Security.AccessControl.FileSystemRights]'Write, Delete, ChangePermissions, TakeOwnership') -and
    $_.IdentityReference.Value -notin 'NT AUTHORITY\SYSTEM', 'BUILTIN\Administrators'
}
Check ($acl -and -not $writers) 'nobody else may write in the folder'
Check ($acl -and $acl.Owner -in 'NT AUTHORITY\SYSTEM', 'BUILTIN\Administrators', 'NT SERVICE\TrustedInstaller') 'owner of the folder'
foreach ($name in 'tasklumen-setup.exe', 'tasklumen-service.exe', 'tasklumen-elevate.exe') {
    Check ((Invoke-Program (Join-Path $app $name) '--selfcheck') -eq 0) "$name --selfcheck"
}

Write-Host "`n== The same version again"
Check ((Invoke-Program $Setup '--silent', '--machine', '--no-update-check') -eq 0) 'setup ends with 0'
Check ((Get-Value $keys.Machine 'CurrentVersion') -eq $version) 'still the same version'

Write-Host "`n== Replace Windows Task Manager, and back"
$installedSetup = Join-Path $app 'tasklumen-setup.exe'
$debuggerBefore = "$(Get-Value $keys.TaskManager 'Debugger')"
Check ((Invoke-Program $installedSetup 'replace', '--on', '--silent') -eq 0) 'replace --on ends with 0'
Check ("$(Get-Value $keys.TaskManager 'Debugger')" -like '*tasklumen-launcher.exe*') 'Debugger names the launcher'
Check ((Invoke-Program $installedSetup 'replace', '--off', '--silent') -eq 0) 'replace --off ends with 0'
Check ("$(Get-Value $keys.TaskManager 'Debugger')" -eq $debuggerBefore) 'Debugger as before'

Write-Host "`n== Uninstall"
$line = Get-Value $keys.MachineEntry 'QuietUninstallString'
Check ($line -and (Invoke-Line $line) -eq 0) 'QuietUninstallString ends with 0'
# Setup cannot remove its own running file: Windows removes what is left at the next start.
$atRestart = @((Get-ItemProperty 'HKLM:\SYSTEM\CurrentControlSet\Control\Session Manager' `
    -Name PendingFileRenameOperations -ErrorAction SilentlyContinue).PendingFileRenameOperations |
    Where-Object { $_ } | ForEach-Object { $_ -replace '^(\*\d+)?\\\?\?\\', '' })
$left = @(if (Test-Path $machine) { Get-ChildItem $machine -Recurse -Force | ForEach-Object FullName })
$notPlanned = @($left | Where-Object { $_ -notin $atRestart })
Write-Host "Left until the next start: $($left.Count), of which not planned: $($notPlanned -join ', ')"
if ($notPlanned) { Write-Host "Planned: $($atRestart -join ', ')" }
Check ($notPlanned.Count -eq 0) 'what is left goes at the next start'
# There is no next start here.
Remove-Item $machine -Recurse -Force -ErrorAction SilentlyContinue

Write-Host "`n== Install for this user only"
Check ((Invoke-Program $Setup '--silent', '--user', '--no-update-check') -eq 0) 'setup ends with 0'
Check (Test-Path (Join-Path $perUser 'tasklumen.exe')) 'tasklumen.exe in the folder of the user'
Check ((Get-Value $keys.UserEntry 'DisplayVersion') -eq $version) 'entry: DisplayVersion'
Check ("$(Get-Value $keys.UserEntry 'QuietUninstallString')" -like '*tasklumen.exe*--uninstall*') 'entry: the app removes itself'
Check (-not (Test-Path $keys.Machine)) 'nothing for everybody'
# By hand until the app can remove itself.
Remove-Item $perUser -Recurse -Force -ErrorAction SilentlyContinue
Remove-Item $keys.UserEntry -Recurse -Force -ErrorAction SilentlyContinue
Get-ChildItem "$env:APPDATA\Microsoft\Windows\Start Menu" -Recurse -Filter 'Tasklumen*.lnk' -ErrorAction SilentlyContinue |
    Remove-Item -Force

$after = Get-Traces
Write-Host "`nAfter:  $after"
Check ($after -eq $before) 'Windows is as it was before'

if ($failures.Count) {
    Show-Diagnostics
    Write-Host "`n$($failures.Count) checks failed:"
    $failures | ForEach-Object { Write-Host "  $_" }
    exit 1
}
Write-Host "`nAll checks passed."
