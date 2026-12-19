# Review by default. Only migrate a managed stale, auto-named Windows endpoint
# when the current session already has a working replacement. Never kill by name.
[CmdletBinding(SupportsShouldProcess)]
param([switch]$Apply, [string]$BackupDirectory = "$env:LOCALAPPDATA\dcc-mcp\handoff")

$ErrorActionPreference = "Stop"
$taskName = 'DccCuaResidentHost'
$bin = Join-Path $env:LOCALAPPDATA 'dcc-mcp\bin'
$canonical = Join-Path $bin 'dcc-cua.exe'
$session = [System.Diagnostics.Process]::GetCurrentProcess().SessionId
$expected = "dcc-cua-v1-session-$session"
$task = Get-ScheduledTask -TaskName $taskName -TaskPath '\'
if ($task.Actions.Count -ne 1 -or $task.Principal.LogonType -ne 'Interactive') { throw 'Unrecognized task configuration' }
$action = $task.Actions[0]
$oldPath = $action.Execute.Trim('"')
if ($oldPath -eq $canonical -and $action.Arguments -eq 'host --keep-awake') {
    return [pscustomobject]@{ status='current'; endpoint=$expected }
}
if ($oldPath -notin @($canonical,(Join-Path $bin 'dcc-cua-next.exe')) -or
    $action.Arguments -notmatch '^host --keep-awake --endpoint "\\\\\.\\pipe\\(dcc-cua-v1-session-\d+)"$') {
    throw 'Preserving custom host or explicit endpoint'
}
$old = $Matches[1]
if ($old -eq $expected) { throw 'Current endpoint must remain live' }

if (-not ('DccCuaPipePeer' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using Microsoft.Win32.SafeHandles;
public static class DccCuaPipePeer {
  [DllImport("kernel32.dll", SetLastError=true)]
  public static extern bool GetNamedPipeServerProcessId(SafePipeHandle pipe, out uint pid);
}
'@
}

function Get-ResidentOwner([string]$Endpoint, [string]$Image, [switch]$RequireIdle) {
    $pipe = [IO.Pipes.NamedPipeClientStream]::new('.', $Endpoint, [IO.Pipes.PipeDirection]::InOut,
        [IO.Pipes.PipeOptions]::None, [Security.Principal.TokenImpersonationLevel]::Identification)
    try {
        $pipe.Connect(900)
        [uint32]$owner = 0
        if (-not [DccCuaPipePeer]::GetNamedPipeServerProcessId($pipe.SafePipeHandle,[ref]$owner)) { throw 'Unverified endpoint owner' }
        $process = Get-Process -Id $owner
        if ($process.Path -ne $Image -or $process.SessionId -ne $session) { throw "Unexpected owner for $Endpoint" }
        # One probe plus the host's next pending listener, throughout the quiet interval.
        Start-Sleep -Milliseconds 180
        if ($RequireIdle) {
            for ($i=0;$i -lt 12;$i++) {
                if ($pipe.NumberOfServerInstances -ne 2) { throw 'Old host is busy or has no spare listener' }
                Start-Sleep -Milliseconds 125
            }
        }
        return [pscustomobject]@{pid=$owner;created=$process.StartTime.ToFileTimeUtc();instances=$pipe.NumberOfServerInstances}
    } finally { $pipe.Dispose() }
}

function Assert-ClientIdle {
    $inventory = & $canonical connections | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$inventory.registry_available -or $inventory.scan_truncated) { throw 'No complete MCP inventory' }
    $busy = @($inventory.connections | Where-Object {
        $_.process_status -eq 'live' -and ($_.request_in_flight -or $_.write_pending -or $_.tasks.active -or $_.tasks.pending)
    })
    if ($busy.Count) {throw 'A connected client is active. Drain before migration.'}
}

$service = New-Object -ComObject Schedule.Service
$service.Connect()
$running = @($service.GetRunningTasks(0) | Where-Object Path -eq "\$taskName")
if ($running.Count -ne 1) { throw 'Cannot uniquely identify the old scheduled instance' }
$next = Get-ResidentOwner $expected $canonical
$previous = Get-ResidentOwner $old $oldPath -RequireIdle
if ($previous.pid -ne $running[0].EnginePID) { throw 'Scheduler and endpoint identities differ' }
Assert-ClientIdle
$result = [ordered]@{status='ready'; current=$next; previous=$previous; oldEndpoint=$old; endpoint=$expected}
if ($Apply -and $PSCmdlet.ShouldProcess($taskName, 'Migrate idle session-bound Host to the installed CLI and retire only its previous scheduled instance')) {
    $xml = Export-ScheduledTask -TaskName $taskName -TaskPath '\'
    New-Item -Path $BackupDirectory -ItemType Directory -Force | Out-Null
    $backup = Join-Path $BackupDirectory ("resident-" + [guid]::NewGuid().ToString('N') + '.xml')
    [IO.File]::WriteAllText($backup,$xml,[Text.Encoding]::Unicode)
    $result.backup = $backup
    $replacement = New-ScheduledTaskAction -Execute $canonical -Argument 'host --keep-awake'
    if ($action.WorkingDirectory) {$replacement.WorkingDirectory = $action.WorkingDirectory}
    if ((Export-ScheduledTask -TaskName $taskName -TaskPath '\') -ne $xml) {throw 'Scheduled host changed'}
    Set-ScheduledTask -TaskName $taskName -TaskPath '\' -Action $replacement | Out-Null
    $result.status='migrated'
    $registration = (Get-ScheduledTask -TaskName $taskName -TaskPath '\').Actions[0]
    if ($registration.Execute.Trim('"') -ne $canonical -or $registration.Arguments -ne 'host --keep-awake') {throw 'Readback failed. Backup preserved.'}
    $oldProcess = Get-Process -Id $previous.pid -ErrorAction SilentlyContinue
    if ($oldProcess) {
        $stillCurrent = Get-ResidentOwner $expected $canonical
        $stillOld = Get-ResidentOwner $old $oldPath -RequireIdle
        Assert-ClientIdle
        if ($stillCurrent.created -ne $next.created -or $stillCurrent.pid -ne $next.pid -or
            $stillOld.created -ne $previous.created -or $stillOld.pid -ne $previous.pid) {throw 'Owner changed; deferred retirement'}
        $running[0].Refresh()
        if ($running[0].EnginePID -ne $previous.pid) {throw 'Task owner changed; deferred retirement'}
        $running[0].Stop()
        if (!$oldProcess.WaitForExit(8000)) { throw 'Scheduled instance retirement still pending' }
    }
    $result.status='retired'
    $result.current=Get-ResidentOwner $expected $canonical
}
[pscustomobject]$result
