# SPDX-License-Identifier: GPL-3.0-or-later
#
# Runner of spike S3, Windows part (ADR-0008): runs one capture case of
# `crates/garim-capture/examples/spike_s3.rs` (`open` on the capture trait's
# Media Foundation backend), or OpenCV's reading of the same camera
# (`scripts/camera_rate_windows.py`), with the in-use probe
# `scripts/camera_in_use_windows.py` beside it, under the guards below.
# Run inside the Windows guest with Windows PowerShell 5.1, 64-bit, on
# ARM64 or AMD64 (the registry view the guard reads).
#
#   run_spike_s3_windows.ps1 -Scratch <dir> list
#   run_spike_s3_windows.ps1 -Scratch <dir> abort-check
#   run_spike_s3_windows.ps1 -Scratch <dir> case <width>x<height> <fps|max>
#   run_spike_s3_windows.ps1 -Scratch <dir> system-rate <W>x<H> <fps> <YUY2|MJPG>
#
# `case` and `system-rate` open the camera to stream and refuse unless
# GARIM_OPEN_REAL_CAMERA is set as .claude/rules/engineering.md ("Checks on
# a real camera") asks; `list` and `abort-check` start no stream and are not
# gated. The runner reads its process environment and never sets the
# variable; a value set for the user or the machine reaches every new shell.
#
# Build the example first: cargo build --release -p garim-capture --example spike_s3
#
# The scratch directory lies outside any git work tree (asked of git, and
# the parents are searched for `.git`); runs happen with it as the working
# directory and their output goes there (timings, sizes, counts, never a
# pixel). The only files the runner deletes are its own stale `<name>.pid`
# and `<name>.pid.new` files there, before it starts a process of that name.
#
# The device is never typed: `case` takes the `unique_id=` of the single
# `list` line whose name is not "Garim Camera" and runs the example as
# `open <id> <width>x<height> <fps|max>`, as scripts/run_spike_s3_linux.sh
# does (the backend chooses the format); `system-rate` needs exactly one
# camera listed, Garim Camera included, because OpenCV opens by index.
# For a like-for-like comparison, `system-rate`'s <YUY2|MJPG> is taken from
# the `active_format ... fourcc=` line of the matching `case` run, whose
# format the backend chose; a format the system converted, such as NV12,
# has no word here, and then only the rates are compared.
# Windows PowerShell 5.1 joins `-ArgumentList` with spaces and adds no
# quotes (PowerShell issue 5576), so every command line is built here with
# the C runtime's quoting rules
# (https://learn.microsoft.com/en-us/cpp/c-language/parsing-c-command-line-arguments).
# Python runs with `-E` (no PYTHON* variable applies) and `-X utf8`.
#
# Crash guard (`abort-check`, `case`, `system-rate`). Error reporting is off
# for the whole guest, which ADR-0008 asks for and which also covers a crash
# of the system's camera service. Each reading is printed and one that
# cannot be read refuses; the runner never writes the registry:
#   - Windows Error Reporting's machine `Disabled` value, or the policy value
#     of the same name, is 1
#     (https://learn.microsoft.com/en-us/windows/win32/wer/wer-settings);
#   - the Windows Error Reporting service (`WerSvc`) has start type
#     Disabled and status Stopped. Measured in the test guest on 2026-11-30
#     (Windows 11 on ARM, build 26300.9457): with `Disabled` = 1 alone, each
#     abort still made Windows Error Reporting create and delete entries in
#     the machine report queue, report archive and WER\Temp, which only the
#     watcher below saw; with the service disabled as well, nothing was
#     written, not even the Application-log event 1000. After a run the
#     service's status is read again and a running service counts as a
#     crash trace;
#   - no HKLM `LocalDumps` key
#     (https://learn.microsoft.com/en-us/windows/win32/wer/collecting-user-mode-dumps);
#   - `AeDebug` has no `Debugger` with `Auto` = 1;
#   - kernel crash dumps are off (`CrashControl\CrashDumpEnabled` = 0), and
#     no dump of an earlier crash exists: no %SystemRoot%\MEMORY.DMP and no
#     file under %SystemRoot%\Minidump or %SystemRoot%\LiveKernelReports. A
#     bugcheck during a run would take the runner down with the guest, so a
#     dump it left would otherwise stand unnoticed in the next run's listing;
#   - the Windows version and build can be read (they go into the marker);
#   - printed, not required: `DontShowUI` and the user and policy values,
#     and `DefaultConsent` (machine, user).
# The Python scripts print `pid=` and `image=`; a PID other than the started
# process's refuses.
#
# `abort-check` (opens no camera) compiles `fn main() { std::process::abort() }`
# with rustc to `<scratch>\abort\spike_s3.exe`, runs it, then runs the
# interpreter with `-c "import os; os.abort()"`. Both must end with the
# fast-fail status 0xC0000409 (compared as signed 32-bit, -1073740791), no
# crash trace may be written (below), and no Application-log event 1001 (a
# report) may appear; then it writes `<scratch>\abort-check.passed`, holding
# the guard's whole printed state, the Windows version and build, and the
# SHA-256 of the example and of the interpreter. `case` and `system-rate`
# refuse unless all of it is identical now. It changes no setting.
#
# Crash traces. A FileSystemWatcher on the machine and user WER report
# queues, report archives and WER\Temp runs from before the run until after
# the settle time; every file it sees is printed and counts as a trace.
# Before and after, these places are listed (names and sizes, never
# deleted), once no WerFault or wermgr process runs (up to 60 s, else
# `wer_still_running=1`): %LOCALAPPDATA%\CrashDumps, the watched places,
# %TEMP%\WER*, %SystemRoot%\MEMORY.DMP, %SystemRoot%\Minidump,
# %SystemRoot%\LiveKernelReports and *.dmp in the scratch directory; a place
# that cannot be listed is `unknown`, which also counts. Application-log
# events 1000 ("Application Error", expected for an abort, holds no frame)
# and 1001 (a report) since the run began are printed, and so is the
# WerSvc service's status after the run. In `case` and
# `system-rate` a trace or an event 1001 ends the run with
# `crash_trace_result=failed` and exit status 4.
#
# A run still alive after the limit is ended with `taskkill /T /F`; that is
# a failure ("a call that does not return", ADR-0008), and the last
# `start=` line is printed as `pending=`. Statuses are printed in decimal
# and hexadecimal; 0xC0000409 is an abort, 0xC0000005 an access violation,
# 0xC000013A an interruption, 101 a panic. After `case`,
# `example_exit_meaning=` names the example's own statuses 2, 3, 5, 6 and 7
# (the example's header), and `failure_kind=environment` marks a camera the
# session refused (status 3, or an `error=Permission` line on stderr).
#
# The probe must be reading within 5 s before the example starts. A release
# reading is the first probe line that began at or after event + 1 s; it
# counts only if it ended within 1.5 s of the event, a sensor activity
# report arrived at or after the event, and the probe saw the example listed
# while it streamed; otherwise it is `unknown`, with the reason. A line
# without numeric `wall_ms` and `end_ms` is `unknown`. A gone process alone
# is not a release. "free" means free per the sensor activity report.
#
# Testing variables, for showing the runner without a camera only; each one
# set is printed as `override=`, no capture mode runs and no marker is
# written while any is set:
#   SPIKE_S3_LIMIT_SECONDS   outside limit per run (default 60)
#   SPIKE_S3_SETTLE_SECONDS  wait before the crash-trace scan (default 10)
#   SPIKE_S3_PYTHON          the interpreter (default: python.exe on PATH,
#                            resolved to sys._base_executable)
#   SPIKE_S3_REGISTRY_ROOT   a key under which the guard reads HKCU\... and
#                            HKLM\... instead of the real hives, and the
#                            WerSvc service from stand-in values there; the
#                            Windows version is read there too
#   SPIKE_S3_TRACE_ROOT      a directory under which the crash-trace places
#                            are taken (<root>\ProgramData\..., <root>\SystemRoot\...)
#
# Exit status: 0 measured (the run's own result is in `exit=`); 1 `list`
# failed; 2 usage; 3 a guard refused (the real-camera switch included,
# checked before the mode's arguments, so bad arguments give 3 without the
# switch and 2 with it) or `abort-check` failed; 4 a crash trace appeared
# during `case` or `system-rate`.

[CmdletBinding(PositionalBinding = $false)]
param(
  [string]$Scratch,
  [Parameter(ValueFromRemainingArguments = $true)][string[]]$Rest
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$script:AbortStatus = -1073740791   # 0xC0000409
$script:WerKey = 'Software\Microsoft\Windows\Windows Error Reporting'
$script:Utf8 = New-Object System.Text.UTF8Encoding($false)
$script:Refusal = $null
$script:RefusalCode = 3
$script:RunStart = Get-Date
$script:Watch = $null

# --- output and failure -------------------------------------------------

# Straight to stdout: never into a function's return value.
function Say([string]$Line) { [Console]::Out.WriteLine($Line) }

function Refuse([string]$Reason, [int]$Code = 3) {
  $script:Refusal = $Reason
  $script:RefusalCode = $Code
  throw "run_spike_s3_windows.ps1: $Reason"
}

function Show-Usage {
  Refuse ("usage: run_spike_s3_windows.ps1 -Scratch <dir> list | abort-check | " +
    "case <width>x<height> <fps|max> | system-rate <W>x<H> <fps> <YUY2|MJPG>") 2
}

function Get-NowMs { [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds() }

function Write-Utf8([string]$Path, [string]$Text) {
  [IO.File]::WriteAllText($Path, $Text, $script:Utf8)
}

# Lines of a file another process may still be writing.
function Read-Lines([string]$Path) {
  if (-not (Test-Path -LiteralPath $Path)) { return }
  $stream = New-Object IO.FileStream($Path, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::ReadWrite)
  try {
    $reader = New-Object IO.StreamReader($stream, $script:Utf8)
    $text = $reader.ReadToEnd()
  } finally { $stream.Dispose() }
  $lines = @($text -split "`r?`n")
  if ($lines.Count -gt 0 -and $lines[$lines.Count - 1] -eq '') {
    $lines = @($lines | Select-Object -First ($lines.Count - 1))
  }
  $lines
}

# --- settings -------------------------------------------------------------

function Get-TestingVariables {
  @(Get-ChildItem Env: | Where-Object { $_.Name -like 'SPIKE_S3_*' } | Sort-Object Name |
    ForEach-Object { "$($_.Name)=$($_.Value)" })
}

function Get-Seconds([string]$Name, [int]$Default) {
  $value = [Environment]::GetEnvironmentVariable($Name)
  if ($null -eq $value) { return $Default }
  if ($value -notmatch '^[0-9]+$') { Refuse "$Name must be a number of seconds, not '$value'" 2 }
  [int]$value
}

function Initialize-Settings([string]$ScratchDir) {
  $script:Root = Split-Path -Parent $PSScriptRoot
  $script:Example = Join-Path $script:Root 'target\release\examples\spike_s3.exe'
  $script:ProbeScript = Join-Path $script:Root 'scripts\camera_in_use_windows.py'
  $script:RateTool = Join-Path $script:Root 'scripts\camera_rate_windows.py'
  $script:Limit = Get-Seconds 'SPIKE_S3_LIMIT_SECONDS' 60
  $script:Settle = Get-Seconds 'SPIKE_S3_SETTLE_SECONDS' 10
  $script:RegistryRoot = [Environment]::GetEnvironmentVariable('SPIKE_S3_REGISTRY_ROOT')
  $script:TraceRoot = [Environment]::GetEnvironmentVariable('SPIKE_S3_TRACE_ROOT')
  $script:WorkDir = $ScratchDir
}

function Assert-Platform {
  $arch = $env:PROCESSOR_ARCHITECTURE
  Say "process_64bit=$([Environment]::Is64BitProcess) processor_architecture=$arch"
  if (-not [Environment]::Is64BitProcess -or ($arch -ne 'ARM64' -and $arch -ne 'AMD64')) {
    Refuse 'run this from 64-bit Windows PowerShell on ARM64 or AMD64 (the registry view the guard reads)'
  }
}

# --- C runtime quoting ----------------------------------------------------

# One argument quoted so that the C runtime (and Rust's std) reads it back
# unchanged: backslashes are literal unless they precede a quote, so those
# before a quote and before the closing quote are doubled.
function ConvertTo-QuotedArgument([string]$Argument) {
  if ($Argument.Length -gt 0 -and $Argument -notmatch '[\s"]') { return $Argument }
  $out = '"'
  $slashes = 0
  foreach ($c in $Argument.ToCharArray()) {
    if ($c -eq [char]92) { $slashes++; continue }
    if ($c -eq [char]34) {
      $out += ('\' * (2 * $slashes + 1)) + '"'
    } else {
      $out += ('\' * $slashes) + $c
    }
    $slashes = 0
  }
  $out + ('\' * (2 * $slashes)) + '"'
}

function ConvertTo-CommandLine([string[]]$Arguments) {
  if ($null -eq $Arguments) { return '' }
  (@($Arguments | ForEach-Object { ConvertTo-QuotedArgument $_ })) -join ' '
}

# --- statuses -------------------------------------------------------------

function Format-Status([int]$Status) {
  $hex = '0x{0:X8}' -f $Status
  $meaning = ''
  if ($Status -eq -1073740791) { $meaning = 'abort (0xC0000409, fast fail)' }
  elseif ($Status -eq -1073741819) { $meaning = 'access violation (0xC0000005)' }
  elseif ($Status -eq -1073741510) { $meaning = 'interrupted (0xC000013A)' }
  elseif ($Status -eq 101) { $meaning = 'panic' }
  $line = "exit=$Status exit_hex=$hex"
  if ($meaning) { $line += " exit_meaning=$meaning" }
  $line
}

# --- processes ------------------------------------------------------------

# Starts <exe> with stdout and stderr in <scratch>\<name>.out/.err and its
# PID in <name>.pid (renamed into place, so a reader never sees half of it).
function Start-Captured([string]$Name, [string]$Exe, [string[]]$Arguments) {
  $pidFile = Join-Path $script:WorkDir "$Name.pid"
  foreach ($stale in @($pidFile, "$pidFile.new")) {
    if (Test-Path -LiteralPath $stale) { Remove-Item -LiteralPath $stale -Force }
  }
  $params = @{
    FilePath = $Exe; PassThru = $true; NoNewWindow = $true
    RedirectStandardOutput = (Join-Path $script:WorkDir "$Name.out")
    RedirectStandardError = (Join-Path $script:WorkDir "$Name.err")
    WorkingDirectory = $script:WorkDir
  }
  $line = ConvertTo-CommandLine $Arguments
  if ($line) { $params['ArgumentList'] = $line }
  $process = Start-Process @params
  # Touching the handle keeps the exit code readable after the process ends.
  $null = $process.Handle
  Write-Utf8 "$pidFile.new" "$($process.Id)"
  [IO.File]::Move("$pidFile.new", $pidFile)
  $process
}

function Stop-Tree($Process, [string]$Name) {
  if ($Process.HasExited) { return }
  $kill = Start-Captured "$Name-taskkill" "$env:SystemRoot\System32\taskkill.exe" @('/PID', "$($Process.Id)", '/T', '/F')
  $null = $kill.WaitForExit(15000)
  $null = $Process.WaitForExit(10000)
}

# Runs <exe> under the outside limit; prints `run=`, `exit=`, `killed=`
# and, after a kill, `failure=` and `pending=`.
function Invoke-Limited([string]$Name, [string]$Exe, [string[]]$Arguments) {
  $startMs = Get-NowMs
  $process = Start-Captured $Name $Exe $Arguments
  Say "run=$Name pid=$($process.Id)"
  $killed = -not $process.WaitForExit($script:Limit * 1000)
  if ($killed) { Stop-Tree $process $Name } else { $process.WaitForExit() }
  $exitMs = Get-NowMs
  $status = $null
  if ($process.HasExited) {
    $status = [int]$process.ExitCode
    Say (Format-Status $status)
  } else {
    Say 'exit=unknown (still running after taskkill)'
  }
  Say "killed=$([int]$killed)"
  if ($killed) {
    Say 'failure=a call that does not return'
    $pending = @(Read-Lines (Join-Path $script:WorkDir "$Name.out") | Where-Object { $_ -like 'start=*' })
    if ($pending.Count -gt 0) { Say "pending=$($pending[$pending.Count - 1])" } else { Say 'pending=' }
  }
  New-Object PSObject -Property @{
    Name = $Name; Pid = $process.Id; Status = $status; Killed = $killed
    StartMs = $startMs; ExitMs = $exitMs
  }
}

# Refuses when a process of this spike already runs: the example by its
# full path, the Python scripts by their full path in the command line.
function Assert-NoRunningSpike {
  $paths = @($script:ProbeScript, $script:RateTool)
  foreach ($process in @(Get-CimInstance Win32_Process)) {
    $exe = $process.ExecutablePath
    if ($exe -and [string]::Equals($exe, $script:Example, [StringComparison]::OrdinalIgnoreCase)) {
      Refuse "process $($process.ProcessId) already runs $exe"
    }
    $line = $process.CommandLine
    foreach ($path in $paths) {
      if ($line -and $line.IndexOf($path, [StringComparison]::OrdinalIgnoreCase) -ge 0) {
        Refuse "process $($process.ProcessId) already runs $path"
      }
    }
  }
}

# --- scratch directory ----------------------------------------------------

function Initialize-Scratch([string]$Dir) {
  if (-not $Dir) { Show-Usage }
  $full = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Dir)
  $parent = $full
  while (-not (Test-Path -LiteralPath $parent)) {
    $up = Split-Path -Parent $parent
    if (-not $up) { Refuse "cannot find an existing parent of $full" }
    $parent = $up
  }
  $git = Get-Command git.exe -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
  if ($null -eq $git) { Refuse 'git is needed to check that the scratch directory lies outside a work tree' }
  # The scratch directory does not exist yet and nothing is written outside
  # it, so git's answer (`true`, `false` or "not a git repository") goes to
  # this console.
  Say 'git_check='
  $check = Start-Process -FilePath $git.Source -PassThru -NoNewWindow `
    -ArgumentList (ConvertTo-CommandLine @('-C', $parent, 'rev-parse', '--is-inside-work-tree'))
  $null = $check.Handle
  $check.WaitForExit()
  if ([int]$check.ExitCode -eq 0) { Refuse "the scratch directory must lie outside any git repository: $full" }
  $dir = $parent
  while ($dir) {
    if (Test-Path -LiteralPath (Join-Path $dir '.git')) {
      Refuse "the scratch directory must lie outside any git repository: $dir\.git"
    }
    $dir = Split-Path -Parent $dir
  }
  $null = New-Item -ItemType Directory -Force -Path $full
  $script:WorkDir = $full
  Set-Location -LiteralPath $full
  [Environment]::CurrentDirectory = $full
}

# --- registry -------------------------------------------------------------

# `HKCU:\X` or `HKLM:\X`, or under the testing root `<root>\HKCU\X`.
function Resolve-Key([string]$Hive, [string]$SubKey) {
  if ($script:RegistryRoot) { return (Join-Path $script:RegistryRoot "$Hive\$SubKey") }
  "${Hive}:\$SubKey"
}

# The key, or $null when it does not exist; anything else refuses.
function Get-Key([string]$Path) {
  try { Get-Item -LiteralPath $Path -ErrorAction Stop }
  catch {
    if ($_.Exception -is [System.Management.Automation.ItemNotFoundException] -or
      $_.CategoryInfo.Category -eq 'ObjectNotFound') { return $null }
    Refuse "cannot read $Path : $($_.Exception.Message)"
  }
}

function Format-Value($Value) {
  if ($null -eq $Value) { return 'absent' }
  ("$Value" -replace '[\x00-\x1f]', ' ')
}

function Read-Value([string]$Path, [string]$Name) {
  $key = Get-Key $Path
  if ($null -eq $key) { return 'absent' }
  try { Format-Value ($key.GetValue($Name, $null)) }
  catch { Refuse "cannot read $Path\$Name : $($_.Exception.Message)" }
}

# Every reading the guard takes, one `key=value` line each, in a fixed order.
function Get-GuardState {
  $lines = New-Object System.Collections.Generic.List[string]
  $dumps = Get-Key (Resolve-Key 'HKLM' "SOFTWARE\Microsoft\Windows\Windows Error Reporting\LocalDumps")
  if ($null -eq $dumps) { $lines.Add('wer_machine_localdumps=absent') } else { $lines.Add('wer_machine_localdumps=present') }
  $aeDebug = Resolve-Key 'HKLM' 'SOFTWARE\Microsoft\Windows NT\CurrentVersion\AeDebug'
  $lines.Add("aedebug_debugger=$(Read-Value $aeDebug 'Debugger')")
  $lines.Add("aedebug_auto=$(Read-Value $aeDebug 'Auto')")
  $places = @(
    @('machine', (Resolve-Key 'HKLM' "SOFTWARE\Microsoft\Windows\Windows Error Reporting")),
    @('user', (Resolve-Key 'HKCU' $script:WerKey)),
    @('policy_machine', (Resolve-Key 'HKLM' 'SOFTWARE\Policies\Microsoft\Windows\Windows Error Reporting')),
    @('policy_user', (Resolve-Key 'HKCU' 'Software\Policies\Microsoft\Windows\Windows Error Reporting'))
  )
  foreach ($place in $places) {
    foreach ($name in @('Disabled', 'DontShowUI')) {
      $lines.Add("wer_$($place[0])_$($name.ToLowerInvariant())=$(Read-Value $place[1] $name)")
    }
  }
  $lines.Add("wer_machine_defaultconsent=$(Read-Value (Resolve-Key 'HKLM' "SOFTWARE\Microsoft\Windows\Windows Error Reporting\Consent") 'DefaultConsent')")
  $lines.Add("wer_user_defaultconsent=$(Read-Value (Resolve-Key 'HKCU' "$script:WerKey\Consent") 'DefaultConsent')")
  $lines.Add("crash_dump_enabled=$(Read-Value (Resolve-Key 'HKLM' 'SYSTEM\CurrentControlSet\Control\CrashControl') 'CrashDumpEnabled')")
  $service = Get-WerService
  $lines.Add("wersvc_start_type=$($service[0])")
  $lines.Add("wersvc_status=$($service[1])")
  $lines.ToArray()
}

# The WerSvc service's start type and status. Under the testing registry
# root they are stand-in values of <root>\HKLM\SYSTEM\CurrentControlSet\
# Services\WerSvc: `Start` (the service's own DWORD, 4 = disabled) and a
# test-only `Status` string. A service that cannot be read refuses, or with
# -After reads `unknown`.
function Get-WerService([switch]$After) {
  if ($script:RegistryRoot) {
    $key = Resolve-Key 'HKLM' 'SYSTEM\CurrentControlSet\Services\WerSvc'
    $start = Read-Value $key 'Start'
    $names = @{ '2' = 'Automatic'; '3' = 'Manual'; '4' = 'Disabled' }
    if ($names.ContainsKey($start)) { $start = $names[$start] }
    return @($start, (Read-Value $key 'Status'))
  }
  try {
    $service = Get-Service -Name WerSvc -ErrorAction Stop
    @("$($service.StartType)", "$($service.Status)")
  } catch {
    if ($After) { return @('unknown', 'unknown') }
    Refuse "cannot read the WerSvc service: $($_.Exception.Message)"
  }
}

function Get-StateValue([string[]]$State, [string]$Key) {
  foreach ($line in $State) { if ($line.StartsWith("$Key=")) { return $line.Substring($Key.Length + 1) } }
  $null
}

# $null when the guard passes, else the reason.
function Test-Guard([string[]]$State) {
  if ((Get-StateValue $State 'wer_machine_disabled') -ne '1' -and (Get-StateValue $State 'wer_policy_machine_disabled') -ne '1') {
    return ('Windows Error Reporting is not switched off for the machine: HKLM\SOFTWARE\Microsoft\Windows\' +
      'Windows Error Reporting\Disabled (or the policy value) must be 1; the runner does not change it')
  }
  $start = Get-StateValue $State 'wersvc_start_type'
  $status = Get-StateValue $State 'wersvc_status'
  if ($start -ne 'Disabled' -or $status -ne 'Stopped') {
    return "the Windows Error Reporting service (WerSvc) must be disabled and stopped, not start type $start and status $status; the runner does not change it"
  }
  if ((Get-StateValue $State 'wer_machine_localdumps') -ne 'absent') {
    return 'a LocalDumps key exists under HKLM: local dumps are configured'
  }
  $debugger = Get-StateValue $State 'aedebug_debugger'
  if ((Get-StateValue $State 'aedebug_auto') -eq '1' -and $debugger -ne 'absent' -and $debugger.Trim()) {
    return "AeDebug starts a debugger automatically: $debugger"
  }
  $dumps = Get-StateValue $State 'crash_dump_enabled'
  if ($dumps -ne '0') {
    return "kernel crash dumps are on (CrashControl\CrashDumpEnabled=$dumps); it must be 0, the runner does not change it"
  }
  $null
}

# Refuses while a kernel dump from an earlier crash exists: MEMORY.DMP, or
# any file under Minidump or LiveKernelReports. A place that cannot be
# listed refuses too.
function Assert-NoKernelDumps {
  $system = Get-TraceBase 'SystemRoot'
  if (-not $system) { Refuse 'cannot find %SystemRoot% to look for kernel dumps' }
  $memory = Join-Path $system 'MEMORY.DMP'
  if (Test-Path -LiteralPath $memory) { Refuse "a kernel dump exists: $memory" }
  foreach ($name in @('Minidump', 'LiveKernelReports')) {
    $dir = Join-Path $system $name
    if (-not (Test-Path -LiteralPath $dir)) { continue }
    $files = $null
    try { $files = @(Get-ChildItem -LiteralPath $dir -Recurse -Force -File -ErrorAction Stop) }
    catch { Refuse "cannot list $dir for kernel dumps: $($_.Exception.Message)" }
    if ($files.Count -gt 0) { Refuse "a kernel dump exists: $($files[0].FullName) ($($files.Count) file(s) under $dir)" }
  }
  Say 'kernel_dumps=none'
}

function Invoke-Guard {
  foreach ($line in @(Get-TestingVariables)) { Say "override=$line" }
  if ($script:RegistryRoot) { Say "registry_root=$script:RegistryRoot (testing)" }
  $state = @(Get-GuardState)
  foreach ($line in $state) { Say $line }
  $reason = Test-Guard $state
  if ($reason) { Refuse $reason }
  Assert-NoKernelDumps
  $state
}

# The system's version line for the marker; a build that cannot be read
# refuses. `DisplayVersion` is printed as found (`absent` on some releases).
function Get-WindowsVersion {
  $key = Resolve-Key 'HKLM' 'SOFTWARE\Microsoft\Windows NT\CurrentVersion'
  $build = Read-Value $key 'CurrentBuild'
  $update = Read-Value $key 'UBR'
  $version = "$([Environment]::OSVersion.Version)"
  if ($build -notmatch '^[0-9]+$' -or $update -notmatch '^[0-9]+$' -or $version -notmatch '^[0-9.]+$') {
    Refuse "cannot read the Windows version and build (version=$version CurrentBuild=$build UBR=$update)"
  }
  "windows_version=$version build=$build.$update display=$(Read-Value $key 'DisplayVersion')"
}

# --- the marker -------------------------------------------------------------

function Get-Sha256([string]$Path) { (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash }

function Format-Marker([string[]]$State, [string]$Windows, [string]$ExampleHash, [string]$PythonHash) {
  $lines = $State + @($Windows, "sha256_example=$ExampleHash", "sha256_python=$PythonHash")
  ($lines -join "`n") + "`n"
}

function Get-ExpectedMarker([string]$Python, [string[]]$State) {
  Format-Marker $State (Get-WindowsVersion) (Get-Sha256 $script:Example) (Get-Sha256 $Python)
}

# $null when the marker holds exactly this text, else the reason.
function Test-Marker([string]$Path, [string]$Expected) {
  if (-not (Test-Path -LiteralPath $Path)) { return "no ${Path}, run abort-check first" }
  $stored = [IO.File]::ReadAllText($Path, $script:Utf8)
  if ($stored -eq $Expected) { return $null }
  $old = @($stored -split "`n" | Where-Object { $_ })
  $new = @($Expected -split "`n" | Where-Object { $_ })
  $changed = @($old | Where-Object { $new -notcontains $_ } | ForEach-Object { "marker:$_" }) +
    @($new | Where-Object { $old -notcontains $_ } | ForEach-Object { "now:$_" })
  "the guard state, the system or a binary differs from the passed abort-check ($($changed -join '; ')); run abort-check again"
}

# --- Python ---------------------------------------------------------------

# The interpreter's real executable, never the `py` launcher or a Store alias.
function Resolve-Python {
  $override = [Environment]::GetEnvironmentVariable('SPIKE_S3_PYTHON')
  if ($override) { return [IO.Path]::GetFullPath($override) }
  $found = Get-Command python.exe -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
  if ($null -eq $found) { Refuse 'python.exe is not on PATH' }
  if ($found.Source -like '*\WindowsApps\*') { Refuse "python.exe on PATH is a Store alias: $($found.Source)" }
  $run = Invoke-Limited 'python-image' $found.Source @('-E', '-c', 'import sys; print(sys._base_executable)')
  $lines = @(Read-Lines (Join-Path $script:WorkDir 'python-image.out'))
  if ($run.Status -ne 0 -or $lines.Count -ne 1 -or -not (Test-Path -LiteralPath $lines[0] -PathType Leaf)) {
    Refuse "cannot read the interpreter's executable from $($found.Source)"
  }
  $lines[0].Trim()
}

# `pid=` of a Python script's output must be the started process; `image=`
# is printed.
function Assert-PythonIdentity([string]$Name, [int]$ExpectedPid) {
  $lines = @(Read-Lines (Join-Path $script:WorkDir "$Name.out"))
  $reportedPid = @($lines | Where-Object { $_ -like 'pid=*' } | Select-Object -First 1)
  $image = @($lines | Where-Object { $_ -like 'image=*' } | Select-Object -First 1)
  if ($reportedPid.Count -eq 0 -or $image.Count -eq 0) { Refuse "$Name printed no pid= or image= line" }
  $reportedPid = $reportedPid[0].Substring(4)
  Say "${Name}_reported_pid=$reportedPid ${Name}_reported_image=$($image[0].Substring(6))"
  if ($reportedPid -ne "$ExpectedPid") { Refuse "$Name reports pid $reportedPid, but the started process is $ExpectedPid" }
}

# --- crash traces ---------------------------------------------------------

# A base folder, or its stand-in under the testing trace root.
function Get-TraceBase([string]$Variable) {
  if ($script:TraceRoot) { return (Join-Path $script:TraceRoot $Variable) }
  [Environment]::GetEnvironmentVariable($Variable)
}

# The places a watcher follows: report queues, archives and WER\Temp.
function Get-WatchedPlaces {
  $wer = 'Microsoft\Windows\WER'
  foreach ($pair in @(@('ProgramData', "$wer\ReportQueue"), @('ProgramData', "$wer\ReportArchive"),
      @('ProgramData', "$wer\Temp"), @('LOCALAPPDATA', "$wer\ReportQueue"),
      @('LOCALAPPDATA', "$wer\ReportArchive"), @('LOCALAPPDATA', "$wer\Temp"))) {
    $base = Get-TraceBase $pair[0]
    if ($base) { Join-Path $base $pair[1] } else { "unknown=%$($pair[0])%\$($pair[1])" }
  }
}

# Every listed place; `unknown=` when its variable is not set.
function Get-TracePlaces {
  $local = Get-TraceBase 'LOCALAPPDATA'
  if ($local) { Join-Path $local 'CrashDumps' } else { 'unknown=%LOCALAPPDATA%\CrashDumps' }
  Get-WatchedPlaces
  $system = Get-TraceBase 'SystemRoot'
  foreach ($name in @('MEMORY.DMP', 'Minidump', 'LiveKernelReports')) {
    if ($system) { Join-Path $system $name } else { "unknown=%SystemRoot%\$name" }
  }
}

# An empty listing arrives as $null, which a pipeline would still pass once.
function Format-Files($Items) {
  @($Items | Where-Object { $null -ne $_ } | ForEach-Object { "trace=$($_.FullName) size=$($_.Length)" })
}

# One line per file, `unknown=<place>` for a place that cannot be listed.
function Get-Traces {
  $lines = New-Object System.Collections.Generic.List[string]
  foreach ($place in @(Get-TracePlaces)) {
    if ($place -like 'unknown=*') { $lines.Add($place); continue }
    if (-not (Test-Path -LiteralPath $place)) { continue }
    try { foreach ($l in Format-Files (Get-ChildItem -LiteralPath $place -Recurse -Force -File -ErrorAction Stop)) { $lines.Add($l) } }
    catch { $lines.Add("unknown=$place") }
  }
  $temp = Get-TraceBase 'TEMP'
  if (-not $temp) { $lines.Add('unknown=%TEMP%\WER*') }
  elseif (Test-Path -LiteralPath $temp) {
    try {
      foreach ($item in @(Get-ChildItem -LiteralPath $temp -Filter 'WER*' -Force -ErrorAction Stop)) {
        if ($item.PSIsContainer) {
          foreach ($l in Format-Files (Get-ChildItem -LiteralPath $item.FullName -Recurse -Force -File -ErrorAction Stop)) { $lines.Add($l) }
        } else { $lines.Add((Format-Files @($item))[0]) }
      }
    } catch { $lines.Add("unknown=$temp\WER*") }
  }
  try { foreach ($l in Format-Files (Get-ChildItem -LiteralPath $script:WorkDir -Filter '*.dmp' -Recurse -Force -File -ErrorAction Stop)) { $lines.Add($l) } }
  catch { $lines.Add("unknown=$script:WorkDir\*.dmp") }
  $lines.ToArray()
}

# $true once no WerFault or wermgr process runs, within 60 s.
function Wait-ForWer {
  $deadline = (Get-NowMs) + 60000
  while ($true) {
    $running = @(Get-Process -Name WerFault, WerFaultSecure, wermgr -ErrorAction SilentlyContinue)
    if ($running.Count -eq 0) { return $true }
    if ((Get-NowMs) -ge $deadline) { Say 'wer_still_running=1'; return $false }
    Start-Sleep -Milliseconds 500
  }
}

# The nearest existing folder at or above $Path.
function Get-ExistingAncestor([string]$Path) {
  $dir = $Path
  while ($dir -and -not (Test-Path -LiteralPath $dir -PathType Container)) { $dir = Split-Path -Parent $dir }
  $dir
}

# Starts one recursive watcher per existing folder that holds a watched
# place (the place itself, or the folder it would be created in), so a
# place that appears during the run is seen too.
function Start-TraceWatch {
  $places = @(Get-WatchedPlaces)
  $state = New-Object PSObject -Property @{ Places = $places; Watchers = @(); Ids = @(); Clean = $true }
  foreach ($place in $places) {
    if ($place -like 'unknown=*') { Say "watch_$place"; $state.Clean = $false }
  }
  $folders = @($places | Where-Object { $_ -notlike 'unknown=*' } | ForEach-Object { Get-ExistingAncestor $_ } |
    Where-Object { $_ } | Sort-Object -Unique)
  $n = 0
  foreach ($folder in $folders) {
    $n++
    $watcher = New-Object IO.FileSystemWatcher($folder)
    $watcher.IncludeSubdirectories = $true
    $watcher.InternalBufferSize = 65536
    $watcher.NotifyFilter = [IO.NotifyFilters]'FileName, DirectoryName, LastWrite, Size, CreationTime'
    foreach ($kind in @('Created', 'Changed', 'Deleted', 'Renamed', 'Error')) {
      $id = "spike-s3-watch-$n-$kind"
      $null = Register-ObjectEvent -InputObject $watcher -EventName $kind -SourceIdentifier $id
      $state.Ids += $id
    }
    $watcher.EnableRaisingEvents = $true
    $state.Watchers += $watcher
    Say "watch=$folder"
  }
  foreach ($place in $places) { Say "watch_place=$place" }
  Say 'watch_started=1'
  $script:Watch = $state
  $state
}

function Test-UnderPlace([string]$Path, [string[]]$Places) {
  foreach ($place in $Places) {
    if ($place -like 'unknown=*') { continue }
    if ([string]::Equals($Path, $place, [StringComparison]::OrdinalIgnoreCase) -or
      $Path.StartsWith("$place\", [StringComparison]::OrdinalIgnoreCase)) { return $true }
  }
  $false
}

# Prints every file event under a watched place; $true when there was none.
function Stop-TraceWatch($State) {
  if ($null -eq $State) { return $true }
  $clean = $State.Clean
  $seen = 0
  foreach ($id in $State.Ids) {
    foreach ($queued in @(Get-Event -SourceIdentifier $id -ErrorAction SilentlyContinue)) {
      $change = $queued.SourceEventArgs
      if ($id -like '*-Error') {
        Say "watch_error=$($change.GetException().Message)"
        $clean = $false
      } elseif (Test-UnderPlace $change.FullPath $State.Places) {
        $seen++
        Say "watch_seen=$($change.ChangeType) $($change.FullPath) time=$($queued.TimeGenerated.ToString('o'))"
        $clean = $false
      }
      Remove-Event -EventIdentifier $queued.EventIdentifier
    }
    Unregister-Event -SourceIdentifier $id -ErrorAction SilentlyContinue
  }
  foreach ($watcher in $State.Watchers) { $watcher.EnableRaisingEvents = $false; $watcher.Dispose() }
  $script:Watch = $null
  Say "watch_seen_count=$seen"
  $clean
}

# Application-log events 1000 and 1001 since the run began; $true when none
# is a report (1001) and the log could be read.
function Write-ErrorEvents {
  $filter = @{
    LogName = 'Application'; ProviderName = @('Application Error', 'Windows Error Reporting')
    Id = @(1000, 1001); StartTime = $script:RunStart
  }
  $events = @()
  try { $events = @(Get-WinEvent -FilterHashtable $filter -ErrorAction Stop) }
  catch {
    if ($_.FullyQualifiedErrorId -notlike 'NoMatchingEventsFound*') {
      Say "events=unknown ($($_.Exception.Message))"
      return $false
    }
  }
  $reports = 0
  foreach ($e in $events) {
    $first = (("$($e.Message)" -split "`r?`n") | Select-Object -First 1)
    Say "event id=$($e.Id) time=$($e.TimeCreated.ToString('o')) provider=$($e.ProviderName) first_line=$first"
    if ($e.Id -eq 1001) { $reports++ }
  }
  Say "events_since_run_start=$($script:RunStart.ToString('o')) count=$($events.Count) reports_1001=$reports"
  $reports -eq 0
}

# Settles, lists the places again and prints what is new since $Before;
# $true when nothing is new or unknown.
function Complete-TraceScan([string[]]$Before) {
  Say "settle_seconds=$script:Settle"
  Start-Sleep -Seconds $script:Settle
  $settled = Wait-ForWer
  $after = @(Get-Traces)
  $clean = $settled
  foreach ($line in $after) {
    if ($line -like 'unknown=*') { Say "trace_place_$line"; $clean = $false }
    elseif ($Before -notcontains $line) { Say "new_$line"; $clean = $false }
  }
  foreach ($line in $Before) { if ($line -like 'unknown=*') { Say "trace_place_before_$line"; $clean = $false } }
  Say "new_traces=$([int](-not $clean))"
  $clean
}

# The whole trace check after a run: listing, watcher, events.
function Complete-CrashWatch([string[]]$Before, $Watch) {
  $listed = Complete-TraceScan $Before
  $watched = Stop-TraceWatch $Watch
  $logged = Write-ErrorEvents
  # A service that started during the run counts as a trace.
  $status = (Get-WerService -After)[1]
  Say "wersvc_status_after=$status"
  $listed -and $watched -and $logged -and $status -eq 'Stopped'
}

# --- probe readings -------------------------------------------------------

function ConvertFrom-ProbeLine([string]$Line) {
  $fields = @{}
  foreach ($pair in $Line -split "`t") {
    $at = $pair.IndexOf('=')
    if ($at -gt 0) { $fields[$pair.Substring(0, $at)] = $pair.Substring($at + 1) }
  }
  $fields
}

function Get-ProbeReadings([string[]]$Lines) {
  $Lines | Where-Object { $_ -like 'wall_ms=*' } | ForEach-Object { ConvertFrom-ProbeLine $_ }
}

# A field as a number, or $null when it is missing or not digits.
function Get-Ms($Reading, [string]$Key) {
  $value = $Reading[$Key]
  if ($value -match '^[0-9]+$') { return [long]$value }
  $null
}

function Format-Reading($Reading) {
  "example=$($Reading['example']) streaming=$($Reading['streaming']) process=$($Reading['process']) others=$($Reading['others']) reports=$($Reading['reports'])"
}

# The last reading that ended before $At, or `unknown`.
function Get-ReadingBefore($Readings, [long]$At) {
  $found = 'unknown'
  foreach ($r in $Readings) {
    $end = Get-Ms $r 'end_ms'
    if ($null -ne $end -and $null -ne (Get-Ms $r 'wall_ms') -and $end -lt $At) { $found = Format-Reading $r }
  }
  $found
}

# 1 if a reading that began in [From, To] listed the example, else 0 if one
# did not, else unknown.
function Get-SeenBetween($Readings, [long]$From, [long]$To) {
  $seen = 'unknown'
  foreach ($r in $Readings) {
    $wall = Get-Ms $r 'wall_ms'
    if ($null -eq $wall -or $null -eq (Get-Ms $r 'end_ms') -or $wall -lt $From -or $wall -gt $To) { continue }
    if ($r['example'] -eq '1') { return '1' }
    if ($r['example'] -eq '0') { $seen = '0' }
  }
  $seen
}

# The release rule: the first reading that began at or after event + 1 s,
# counted only if it ended within 1.5 s of the event and a report arrived
# at or after the event.
function Get-ReadingAfter($Readings, [long]$EventMs) {
  foreach ($r in $Readings) {
    $wall = Get-Ms $r 'wall_ms'
    if ($null -eq $wall -or $wall -lt $EventMs + 1000) { continue }
    $end = Get-Ms $r 'end_ms'
    if ($null -eq $end) { return 'unknown (the first reading after the event has no end_ms)' }
    $delay = $end - $EventMs
    if ($delay -gt 1500) { return "unknown (the probe's reading came $delay ms after the event)" }
    $last = Get-Ms $r 'last_report_ms'
    if ($null -eq $last -or $last -lt $EventMs) {
      return "unknown (no sensor activity report since the event; process=$($r['process']) after_ms=$delay)"
    }
    if ($r['example'] -eq '0') { return "free per the sensor activity report process=$($r['process']) after_ms=$delay" }
    if ($r['example'] -eq '1') { return "held streaming=$($r['streaming']) process=$($r['process']) after_ms=$delay" }
    return "unknown (example=$($r['example']) after_ms=$delay)"
  }
  'unknown (no reading after the event)'
}

# wall_ms of the first `<key> ... wall_ms=` line, or $null.
function Get-EventMs([string[]]$Lines, [string]$Key) {
  foreach ($line in $Lines) {
    if ($line.StartsWith("$Key ") -and $line -match 'wall_ms=([0-9]+)') { return [long]$Matches[1] }
  }
  $null
}

# $BeforeMs: the time the "before open" reading must have ended by.
# $Releases: arrays of (label, event key, needs the example seen).
function Write-Readings($Readings, [string[]]$Out, $Run, [long]$BeforeMs, [string]$FromKey, [string]$ToKey, $Releases) {
  Say "probe_before_open=$(Get-ReadingBefore $Readings $BeforeMs)"
  $from = Get-EventMs $Out $FromKey
  $to = Get-EventMs $Out $ToKey
  if ($null -eq $to) { $to = $Run.ExitMs }
  if ($null -ne $from) { $seen = Get-SeenBetween $Readings $from $to } else { $seen = 'not reached' }
  Say "probe_example_while_streaming=$seen"
  $never = 'unknown (the probe never saw the example listed while it streamed)'
  foreach ($release in $Releases) {
    $at = Get-EventMs $Out $release[1]
    if ($release[2] -and $seen -ne '1') { $value = $never }
    elseif ($null -eq $at) { $value = 'not reached' }
    else { $value = Get-ReadingAfter $Readings $at }
    Say "$($release[0])=$value"
  }
  if ($seen -eq '1') { $value = Get-ReadingAfter $Readings $Run.ExitMs } else { $value = $never }
  if ($Run.Killed) { Say "probe_after_kill_plus_1s=$value" } else { Say "probe_exit_plus_1s=$value" }
  $idle = @($Readings | Where-Object { $_['example'] -eq '1' -and $_['streaming'] -eq '0' })
  Say "probe_example_listed_without_streaming=$([int]($idle.Count -gt 0))"
  if ($idle.Count -eq 0) {
    Say 'probe_note=a held-but-not-streaming device was not shown to be visible to the sensor activity report'
  }
}

# The example's lines for `open` (crates/garim-capture/examples/spike_s3.rs):
# start=open, done=open, start=first_frame, done=first_frame, start=frames,
# done=frames, start=close, done=close. "Before open" is read at the run's
# start, because with `max` the example reads the formats first, which
# activates the device and prints no line (scripts/run_spike_s3_linux.sh's
# `print_readings` reads there too, for its listing). Streaming is from the
# first frame to the start of close, as in that runner.
function Write-CaseReadings($Readings, [string[]]$Out, $Run) {
  # The leading comma keeps the one release an element, not three.
  Write-Readings $Readings $Out $Run $Run.StartMs 'done=first_frame' 'start=close' @(
    , @('probe_close_plus_1s', 'done=close', $true))
}

# The rate tool's lines: before open at `start=open` (at the exit when it
# never printed one), streaming from `done=open` to `start=release`.
function Write-SystemRateReadings($Readings, [string[]]$Out, $Run) {
  $opened = Get-EventMs $Out 'start=open'
  if ($null -eq $opened) { $opened = $Run.ExitMs }
  # The leading comma keeps the one release an element, not three.
  Write-Readings $Readings $Out $Run $opened 'done=open' 'start=release' @(
    , @('probe_release_plus_1s', 'done=release', $true))
}

# --- one run with the probe beside it -------------------------------------

# Starts the probe on <scratch>\<Name>.pid, waits up to 5 s for its first
# reading, runs the target, lets the probe read 3 s longer, stops it.
function Invoke-ProbedRun([string]$Name, [string]$Exe, [string[]]$Arguments, [string]$Python, [string]$ProbeScript) {
  $pidFile = Join-Path $script:WorkDir "$Name.pid"
  foreach ($stale in @($pidFile, "$pidFile.new")) {
    if (Test-Path -LiteralPath $stale) { Remove-Item -LiteralPath $stale -Force }
  }
  $probe = Start-Captured 'probe' $Python @('-E', '-X', 'utf8', $ProbeScript, '--poll', '100', '--pid', $pidFile)
  try {
    $deadline = (Get-NowMs) + 5000
    while (@(Get-ProbeReadings @(Read-Lines (Join-Path $script:WorkDir 'probe.out'))).Count -eq 0) {
      if ($probe.HasExited -or (Get-NowMs) -ge $deadline) {
        $err = (Read-Lines (Join-Path $script:WorkDir 'probe.err')) -join ' '
        Refuse "the probe is not reading, so $Name is not started: $err"
      }
      Start-Sleep -Milliseconds 100
    }
    Assert-PythonIdentity 'probe' $probe.Id
    $run = Invoke-Limited $Name $Exe $Arguments
    Start-Sleep -Seconds 3
  } finally {
    Stop-Tree $probe 'probe'
  }
  $run
}

function Write-GuestNote {
  Say 'guest_note=figures from a virtual machine with USB passthrough; compare the example with OpenCV here, do not carry absolute figures over'
}

# The rate tool's `comparison=` line as the runner's verdict on it.
function Get-RateComparison([string[]]$Out) {
  $line = @($Out | Where-Object { $_ -like 'comparison=*' } | Select-Object -First 1)
  if ($line.Count -eq 0) { return 'unknown (the rate tool printed no comparison= line); its rate is not a comparison' }
  $value = $line[0].Substring(11)
  if ($value -eq 'valid') { return 'valid' }
  "$value; OpenCV's rate is not a comparison for this request"
}

# What the example's own exit status means (its header in
# crates/garim-capture/examples/spike_s3.rs), or '' for any other: 1 stays
# unnamed, because a run ended by `taskkill /F` exits 1 too.
function Get-ExampleExitMeaning([int]$Status) {
  switch ($Status) {
    2 { 'usage, or open without the switch' }
    3 { 'no camera permission after 30 s of retries' }
    5 { 'a capture error (see error_step= and error=)' }
    6 { 'the device is excluded or not listed, or max was asked of a size no format has' }
    7 { 'no capture backend on this system' }
    default { '' }
  }
}

# Whether the session refused the camera: the example's status 3 (no
# permission after its retries), or an `error=Permission` line, which `max`
# gives with status 5 when reading the formats is refused. The example
# always prints ` recovery=` after the kind, so the space keeps a kind that
# only begins with "Permission" out.
function Test-CameraRefused($Status, [string[]]$Err) {
  if ($Status -eq 3) { return $true }
  @($Err | Where-Object { $_.StartsWith('error=Permission ', [StringComparison]::Ordinal) }).Count -gt 0
}

# A failed trace check ends the run with status 4.
function Complete-CaptureRun([bool]$Clean) {
  Write-GuestNote
  if ($Clean) { Say 'crash_trace_result=clean'; return }
  Say 'crash_trace_result=failed'
  Refuse 'crash_trace_result=failed (a crash trace or report appeared; see above)' 4
}

# --- modes ----------------------------------------------------------------

function Get-DeviceLines([string[]]$Lines) {
  @($Lines | Where-Object { $_ -match "^index=[^\t]*\tunique_id=[^\t]*\tdescription=[^\t]*\tname=" })
}

# The unique id of the single device that is not Garim Camera.
function Select-Device([string[]]$Lines) {
  $candidates = @(Get-DeviceLines $Lines | Where-Object { ($_ -split "`tname=", 2)[1] -ne 'Garim Camera' })
  if ($candidates.Count -ne 1) { Refuse "expected one camera other than Garim Camera in list, found $($candidates.Count)" }
  $id = (($candidates[0] -split "`tunique_id=", 2)[1] -split "`t", 2)[0]
  if (-not $id) { Refuse 'the camera has an empty unique_id' }
  $id
}

function Invoke-List {
  if (-not (Test-Path -LiteralPath $script:Example -PathType Leaf)) { Refuse "build the example first: $script:Example" }
  $run = Invoke-Limited 'list' $script:Example @('list')
  $lines = @(Read-Lines (Join-Path $script:WorkDir 'list.out'))
  foreach ($line in $lines) { Say $line }
  if ($run.Status -ne 0) {
    foreach ($line in Read-Lines (Join-Path $script:WorkDir 'list.err')) { Say "list_stderr=$line" }
    Refuse "list failed" 1
  }
  $lines
}

function Mode-List([string[]]$Words) {
  if ($Words.Count -ne 0) { Show-Usage }
  $null = Invoke-List
}

function Assert-CaptureAllowed {
  $testing = @(Get-TestingVariables)
  if ($testing.Count -gt 0) { Refuse "no capture mode runs while a testing variable is set: $($testing -join ', ')" }
  if (-not (Test-Path -LiteralPath $script:Example -PathType Leaf)) { Refuse "build the example first: $script:Example" }
  Assert-NoRunningSpike
}

# engineering.md, "Checks on a real camera": a mode that opens the camera to
# stream refuses unless the developer's switch holds its exact value, the one
# `CONSENT_VALUE` of crates/garim-capture/examples/spike_s3.rs. The example
# refuses `open` by itself; this also covers `system-rate`, where OpenCV
# opens the device. It is the first line of both modes, so that neither
# another letter case of the mode word nor calling the function after
# dot-sourcing passes it by. The comparison is ordinal (`-ceq` compares by
# culture, which ignores characters such as U+00AD). The value is not in the
# message: a pasted error line must not be a working command.
function Assert-RealCameraAllowed {
  if (-not [string]::Equals([Environment]::GetEnvironmentVariable('GARIM_OPEN_REAL_CAMERA'), 'the-developer-is-present', [StringComparison]::Ordinal)) {
    Refuse 'GARIM_OPEN_REAL_CAMERA is not set as .claude/rules/engineering.md asks: this mode opens the camera'
  }
  Say 'real_camera_gate=set'
}

function Mode-AbortCheck([string[]]$Words) {
  if ($Words.Count -ne 0) { Show-Usage }
  if (-not (Test-Path -LiteralPath $script:Example -PathType Leaf)) { Refuse "build the example first: $script:Example" }
  $python = Resolve-Python
  $rustc = Get-Command rustc.exe -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
  if ($null -eq $rustc) { Refuse 'rustc is not on PATH' }
  $state = @(Invoke-Guard)
  $windows = Get-WindowsVersion
  Say $windows
  $dir = Join-Path $script:WorkDir 'abort'
  $null = New-Item -ItemType Directory -Force -Path $dir
  $source = Join-Path $dir 'main.rs'
  $exe = Join-Path $dir 'spike_s3.exe'
  Write-Utf8 $source @'
// Stand-in for spike S3's abort check: only aborts (a fast fail on Windows).
fn main() {
    std::process::abort()
}
'@
  $build = Invoke-Limited 'abort-build' $rustc.Source @('-o', $exe, $source)
  if ($build.Status -ne 0) {
    foreach ($line in Read-Lines (Join-Path $script:WorkDir 'abort-build.err')) { Say "abort_build_stderr=$line" }
    Say 'abort_check=failed'
    Refuse 'abort_check=failed (the stand-in did not build)'
  }
  $settled = Wait-ForWer
  $before = @(Get-Traces)
  $watch = Start-TraceWatch
  try {
    $rust = Invoke-Limited 'abort' $exe @()
    $py = Invoke-Limited 'python-abort' $python @('-E', '-c', 'import os; os.abort()')
    foreach ($line in Read-Lines (Join-Path $script:WorkDir 'python-abort.out')) { Say "python_abort_stdout=$line" }
    Say "rust_abort_status=$($rust.Status) python_abort_status=$($py.Status)"
    $clean = Complete-CrashWatch $before $watch
  } finally {
    if ($null -ne $script:Watch) { $null = Stop-TraceWatch $script:Watch }
  }
  $ok = $settled -and $clean -and $rust.Status -eq $script:AbortStatus -and $py.Status -eq $script:AbortStatus
  if (-not $ok) { Say 'abort_check=failed'; Refuse 'abort_check=failed' }
  $testing = @(Get-TestingVariables)
  if ($testing.Count -gt 0) {
    Say "abort_check=passed marker=not_written (testing variable set: $($testing -join ', '))"
    return
  }
  Write-Utf8 (Join-Path $script:WorkDir 'abort-check.passed') (Format-Marker $state $windows (Get-Sha256 $script:Example) (Get-Sha256 $python))
  Say "abort_check=passed marker=$(Join-Path $script:WorkDir 'abort-check.passed')"
}

# Guard and marker for a capture mode.
function Invoke-CaptureGuard([string]$Python) {
  $state = @(Invoke-Guard)
  $reason = Test-Marker (Join-Path $script:WorkDir 'abort-check.passed') (Get-ExpectedMarker $Python $state)
  if ($reason) { Refuse $reason }
  Say 'abort_check_marker=matches'
}

# `<width>x<height> <fps|max>`, as scripts/run_spike_s3_linux.sh checks them.
function Assert-CaseWords([string[]]$Words) {
  if ($Words.Count -eq 2 -and $Words[0] -cmatch '^[1-9][0-9]*x[1-9][0-9]*\z' -and
    $Words[1] -cmatch '^([1-9][0-9]*|max)\z') { return }
  Show-Usage
}

function Mode-Case([string[]]$Words) {
  Assert-RealCameraAllowed
  Assert-CaseWords $Words
  Assert-CaptureAllowed
  $python = Resolve-Python
  Invoke-CaptureGuard $python
  $id = Select-Device @(Invoke-List)
  Say "device_unique_id=$id"
  $null = Wait-ForWer
  $before = @(Get-Traces)
  $watch = Start-TraceWatch
  try {
    # An empty `pending=` without a `case=` line means the run stopped in the
    # device listing or in reading the formats, which print no `start=` line.
    $run = Invoke-ProbedRun 'example' $script:Example (@('open', $id) + $Words) $python $script:ProbeScript
    $meaning = Get-ExampleExitMeaning $run.Status
    if ($meaning) { Say "example_exit_meaning=$meaning" }
    $err = @(Read-Lines (Join-Path $script:WorkDir 'example.err'))
    if (Test-CameraRefused $run.Status $err) { Say 'failure_kind=environment (no camera permission in this session)' }
    $out = @(Read-Lines (Join-Path $script:WorkDir 'example.out'))
    Say '--- example stdout'; foreach ($line in $out) { Say $line }
    Say '--- example stderr'; foreach ($line in $err) { Say $line }
    Say '--- probe'
    $readings = @(Get-ProbeReadings @(Read-Lines (Join-Path $script:WorkDir 'probe.out')))
    Write-CaseReadings $readings $out $run
    Say '--- crash traces'
    $clean = Complete-CrashWatch $before $watch
  } finally {
    if ($null -ne $script:Watch) { $null = Stop-TraceWatch $script:Watch }
  }
  Complete-CaptureRun $clean
}

function Mode-SystemRate([string[]]$Words) {
  Assert-RealCameraAllowed
  if ($Words.Count -ne 3 -or $Words[0] -notmatch '^[1-9][0-9]*x[1-9][0-9]*$' -or $Words[1] -notmatch '^[1-9][0-9]*$' -or
    -not ($Words[2] -ceq 'YUY2' -or $Words[2] -ceq 'MJPG')) { Show-Usage }
  Assert-CaptureAllowed
  $python = Resolve-Python
  Invoke-CaptureGuard $python
  $devices = @(Get-DeviceLines (Invoke-List))
  if ($devices.Count -ne 1) { Refuse "OpenCV opens by index, so exactly one camera must be listed, found $($devices.Count)" }
  $null = Wait-ForWer
  $before = @(Get-Traces)
  $watch = Start-TraceWatch
  try {
    $run = Invoke-ProbedRun 'rate' $python (@('-E', '-X', 'utf8', $script:RateTool, '--expect-single') + $Words) $python $script:ProbeScript
    Assert-PythonIdentity 'rate' $run.Pid
    $out = @(Read-Lines (Join-Path $script:WorkDir 'rate.out'))
    Say '--- camera_rate_windows.py stdout'; foreach ($line in $out) { Say $line }
    Say '--- camera_rate_windows.py stderr'; foreach ($line in Read-Lines (Join-Path $script:WorkDir 'rate.err')) { Say $line }
    Say "system_rate_comparison=$(Get-RateComparison $out)"
    Say "run_elapsed_ms=$($run.ExitMs - $run.StartMs)"
    Say '--- probe'
    $readings = @(Get-ProbeReadings @(Read-Lines (Join-Path $script:WorkDir 'probe.out')))
    Write-SystemRateReadings $readings $out $run
    Say '--- crash traces'
    $clean = Complete-CrashWatch $before $watch
  } finally {
    if ($null -ne $script:Watch) { $null = Stop-TraceWatch $script:Watch }
  }
  Complete-CaptureRun $clean
}

function Invoke-Main([string]$ScratchDir, [string[]]$Words) {
  if ($null -eq $Words) { $Words = @() }
  if ($Words.Count -lt 1) { Show-Usage }
  $mode = $Words[0]
  $rest = @($Words | Select-Object -Skip 1)
  if (@('list', 'abort-check', 'case', 'system-rate') -notcontains $mode) { Show-Usage }
  Initialize-Settings ''
  Assert-Platform
  Initialize-Scratch $ScratchDir
  switch ($mode) {
    'list' { Mode-List $rest }
    'abort-check' { Mode-AbortCheck $rest }
    'case' { Mode-Case $rest }
    'system-rate' { Mode-SystemRate $rest }
  }
}

# Dot-sourcing (as the checks do) defines the functions and runs nothing.
if ($MyInvocation.InvocationName -ne '.') {
  try {
    Invoke-Main $Scratch $Rest
    exit 0
  } catch {
    if ($null -ne $script:Refusal) {
      [Console]::Error.WriteLine("run_spike_s3_windows.ps1: $script:Refusal")
      exit $script:RefusalCode
    }
    [Console]::Error.WriteLine("run_spike_s3_windows.ps1: unexpected error: $($_.Exception.Message) at $($_.InvocationInfo.PositionMessage)")
    exit 1
  }
}
