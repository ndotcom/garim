# SPDX-License-Identifier: GPL-3.0-or-later
#
# Checks the parts of scripts/run_spike_s3_windows.ps1 that read the
# `spike_s3` example's `open` and the probe's readings, and the `case`
# words: `Write-CaseReadings`, `Write-SystemRateReadings`, `Write-Readings`,
# `Assert-CaseWords`, `Get-ExampleExitMeaning` and `Test-CameraRefused`.
# Each check dot-sources the runner (which then runs nothing) in a child
# Windows PowerShell, calls one function on made-up input and compares the
# child's stdout line by line, ordinally. The example's lines are written
# from the format of `step` in crates/garim-capture/examples/spike_s3.rs,
# the probe's from the tab-separated reading of
# scripts/camera_in_use_windows.py; nothing is copied from the runner.
#
# This test opens no camera, starts no example, no Python and no probe, and
# needs no built example: it runs nothing but the runner's functions.
#
# Windows PowerShell 5.1 only (`powershell.exe`), not `pwsh`:
#
#   powershell.exe -NoProfile -File scripts\test_run_spike_s3_windows_case.ps1
#
# One line per check; exit status 0 only if every check passed.

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$runner = Join-Path (Split-Path -Parent $PSScriptRoot) 'scripts\run_spike_s3_windows.ps1'
$powershell = Join-Path $PSHOME 'powershell.exe'
$script:Failures = 0

function Say([string]$Line) { [Console]::Out.WriteLine($Line) }
function Check([string]$Label, [bool]$Ok, [string]$Why) {
  if ($Ok) { Say "PASS: $Label"; return }
  $script:Failures++
  Say "FAIL: ${Label}: $Why"
}
function Test-Same([string]$A, [string]$B) { [string]::Equals($A, $B, [StringComparison]::Ordinal) }
function Test-HasLine([string[]]$Lines, [string]$Line) { @($Lines | Where-Object { Test-Same $_ $Line }).Count -gt 0 }
function Show-Lines($Child) { "stdout: $($Child.Out -join ' | '); stderr: $($Child.Err -join ' | ')" }

# Defined in the child: `P` builds one probe reading (its scan 50 ms long),
# `New-Run` what `Invoke-Limited` returns, and `$caseOut` the example's
# lines for one `open` of 1280x720 at 30 fps.
$prelude = @'
function P([long]$Wall, [string]$Example, [string]$Streaming, [int]$Reports, [long]$LastReport) {
  @("wall_ms=$Wall", 'pid_in_file=4242', "example=$Example", "streaming=$Streaming", 'process=alive',
    'others=', 'devices=1', "reports=$Reports", "last_report_ms=$LastReport", 'callback_errors=0',
    'registry_in_use=none', "end_ms=$($Wall + 50)") -join "`t"
}
function New-Run([long]$StartMs, [long]$ExitMs) {
  New-Object PSObject -Property @{ Name = 'example'; Pid = 4242; Status = 0; Killed = $false; StartMs = $StartMs; ExitMs = $ExitMs }
}
$caseOut = @(
  'case=1280x720 fps=30',
  'start=open wall_ms=2000', 'done=open micros=100000 wall_ms=2100',
  'start=first_frame wall_ms=2100', 'done=first_frame micros=100000 wall_ms=2200',
  'start=frames wall_ms=2200', 'done=frames micros=10000000 wall_ms=12200',
  'frames=300', 'generation_changes=0',
  'start=close wall_ms=12300', 'done=close micros=100000 wall_ms=12400')
'@

# Runs $Body in a child after dot-sourcing the runner, without the real-camera
# switch or any testing variable; returns Status, Out and Err lines.
function Invoke-Child([string]$Body) {
  $text = ". '$($runner -replace "'", "''")'`n$prelude`n$Body"
  $encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($text))
  $info = New-Object Diagnostics.ProcessStartInfo($powershell, "-NoProfile -EncodedCommand $encoded")
  $info.UseShellExecute = $false
  $info.RedirectStandardOutput = $true
  $info.RedirectStandardError = $true
  foreach ($key in @($info.EnvironmentVariables.Keys)) {
    if ($key -like 'SPIKE_S3_*' -or $key -eq 'GARIM_OPEN_REAL_CAMERA') { $info.EnvironmentVariables.Remove($key) }
  }
  $process = [Diagnostics.Process]::Start($info)
  $out = $process.StandardOutput.ReadToEndAsync()
  $err = $process.StandardError.ReadToEndAsync()
  $process.WaitForExit()
  New-Object PSObject -Property @{
    Status = $process.ExitCode
    Out = @($out.Result -split "`r?`n" | Where-Object { $_ })
    Err = @($err.Result -split "`r?`n" | Where-Object { $_ })
  }
}

# --- 1: the case's readings follow the example's present lines ------------

# The example is listed only while it opens and waits for its first frame;
# a streaming window that started before `done=first_frame` would read 1.
$child = Invoke-Child @'
$readings = @(Get-ProbeReadings @(
  (P 500 '0' '0' 4 500), (P 2150 '1' '1' 5 2150), (P 5000 '0' '0' 6 5000), (P 13450 '0' '0' 7 13420)))
Write-CaseReadings $readings $caseOut (New-Run 1000 12500)
'@
$notListed = Test-HasLine $child.Out 'probe_example_while_streaming=0'
$child2 = Invoke-Child @'
$readings = @(Get-ProbeReadings @(
  (P 500 '0' '0' 4 500), (P 2150 '0' '0' 5 2150), (P 5000 '1' '1' 6 5000), (P 13450 '0' '0' 7 13420)))
Write-CaseReadings $readings $caseOut (New-Run 1000 12500)
'@
$listed = (Test-HasLine $child2.Out 'probe_example_while_streaming=1') -and
  (Test-HasLine $child2.Out 'probe_close_plus_1s=free per the sensor activity report process=alive after_ms=1100')
Check 'the_case_readings_follow_the_examples_lines' ($notListed -and $listed) `
  "listed before the first frame only: $(Show-Lines $child); listed while streaming: $(Show-Lines $child2)"

# --- 2: "before open" is read at the run's start ---------------------------

$child = Invoke-Child @'
$readings = @(Get-ProbeReadings @((P 400 '0' '0' 4 400), (P 1200 '0' '0' 5 1200)))
Write-CaseReadings $readings $caseOut (New-Run 1000 12500)
'@
Check 'before_open_is_read_at_the_runs_start' `
  (Test-HasLine $child.Out 'probe_before_open=example=0 streaming=0 process=alive others= reports=4') (Show-Lines $child)

# --- 3: the one release keeps its whole label -------------------------------

$child = Invoke-Child @'
Write-CaseReadings @() $caseOut (New-Run 1000 12500)
'@
$labelled = @($child.Out | Where-Object { $_.StartsWith('probe_close_plus_1s=', [StringComparison]::Ordinal) }).Count -eq 1
Check 'the_release_label_is_whole' $labelled (Show-Lines $child)

# --- 4: system-rate's readings are what they were ---------------------------

$rateBody = @'
$readings = @(Get-ProbeReadings @((P 1500 '0' '0' 4 1500), (P 1940 '0' '0' 5 1940), (P 4000 '1' '1' 6 4000),
  (P 9150 '0' '0' 7 9120), (P 9400 '0' '0' 8 9400)))
$rateOut = @('pid=4242', 'image=C:\Python\python.exe', 'start=open wall_ms=2000', 'done=open wall_ms=2500',
  'start=release wall_ms=8000', 'done=release wall_ms=8100')
'@
$rateTail = @(
  'probe_example_while_streaming=1',
  'probe_release_plus_1s=free per the sensor activity report process=alive after_ms=1100',
  'probe_exit_plus_1s=free per the sensor activity report process=alive after_ms=1150',
  'probe_example_listed_without_streaming=0',
  'probe_note=a held-but-not-streaming device was not shown to be visible to the sensor activity report')
$child = Invoke-Child ($rateBody + "`nWrite-SystemRateReadings `$readings `$rateOut (New-Run 1000 8300)")
$withOpen = Test-Same ($child.Out -join "`n") ((@('probe_before_open=example=0 streaming=0 process=alive others= reports=5') + $rateTail) -join "`n")
# Without `start=open` the reading before the exit time stands for it.
$child2 = Invoke-Child ($rateBody + "`n`$rateOut = @(`$rateOut | Where-Object { -not `$_.StartsWith('start=open ') })" +
  "`nWrite-SystemRateReadings `$readings `$rateOut (New-Run 1000 8300)")
$withoutOpen = Test-Same ($child2.Out -join "`n") ((@('probe_before_open=example=1 streaming=1 process=alive others= reports=6') + $rateTail) -join "`n")
# `Write-Readings` has no fallback of its own: no time is no reading.
$child3 = Invoke-Child ($rateBody + "`nWrite-Readings `$readings `$rateOut (New-Run 1000 8300) `$null 'done=open' 'start=release' @(, @('probe_release_plus_1s', 'done=release', `$true))")
$noFallback = @($child3.Out | Select-Object -First 1) -ceq 'probe_before_open=unknown'
Check 'system_rate_readings_are_unchanged' ($withOpen -and $withoutOpen -and $noFallback) `
  "with start=open: $(Show-Lines $child); without: $(Show-Lines $child2); Write-Readings without a time: $(Show-Lines $child3)"

# --- 5: `case` takes exactly a size and a rate, case-sensitively ------------

$child = Invoke-Child @'
function Try-Words([string]$Label, [string[]]$Words) {
  $script:Refusal = $null; $script:RefusalCode = 0
  try { Assert-CaseWords $Words; "$Label|ACCEPTED" }
  catch { "$Label|REFUSAL=$script:Refusal|CODE=$script:RefusalCode" }
}
Try-Words 'fps' @('1280x720', '30')
Try-Words 'max' @('1280x720', 'max')
Try-Words 'MAX' @('1280x720', 'MAX')
Try-Words 'X' @('1280X720', '30')
Try-Words 'old' @('closest', '1280x720', 'YUYV')
Try-Words 'none' @('none')
Try-Words 'one' @('1280x720')
Try-Words 'three' @('1280x720', '30', '30')
Try-Words 'zero' @()
Try-Words 'newline' @('1280x720', "30`n")
'@
$why = @()
foreach ($label in @('fps', 'max')) {
  if (-not (Test-HasLine $child.Out "$label|ACCEPTED")) { $why += "$label not accepted" }
}
foreach ($label in @('MAX', 'X', 'old', 'none', 'one', 'three', 'zero', 'newline')) {
  $line = @($child.Out | Where-Object { $_.StartsWith("$label|", [StringComparison]::Ordinal) })
  if ($line.Count -ne 1 -or -not $line[0].StartsWith("$label|REFUSAL=usage:", [StringComparison]::Ordinal) -or
    -not $line[0].EndsWith('|CODE=2', [StringComparison]::Ordinal)) { $why += "$label not refused with usage" }
}
Check 'the_case_words_are_two_and_case_sensitive' ($why.Count -eq 0) "$($why -join ', '); $(Show-Lines $child)"

# --- 6: the example's own statuses are named --------------------------------

$child = Invoke-Child @'
foreach ($status in @(0, 1, 2, 3, 5, 6, 7, 101)) { "$status=[$(Get-ExampleExitMeaning $status)]" }
'@
$why = @()
foreach ($status in @(2, 3, 5, 6, 7)) {
  $line = @($child.Out | Where-Object { $_.StartsWith("$status=[", [StringComparison]::Ordinal) })
  if ($line.Count -ne 1 -or (Test-Same $line[0] "$status=[]")) { $why += "$status unnamed" }
}
foreach ($status in @(0, 1, 101)) { if (-not (Test-HasLine $child.Out "$status=[]")) { $why += "$status named" } }
if (@($child.Out | Where-Object { $_.StartsWith('3=[', [StringComparison]::Ordinal) -and $_.Contains('permission') }).Count -ne 1) {
  $why += '3 does not name the permission'
}
Check 'the_examples_statuses_are_named' ($why.Count -eq 0) "$($why -join ', '); $(Show-Lines $child)"

# --- 7: a refused camera is recognised by its status or its error line ------

$child = Invoke-Child @'
"status3=$(Test-CameraRefused 3 @())"
"formats=$(Test-CameraRefused 5 @('error_step=formats', 'error=Permission recovery=AskUser'))"
"busy=$(Test-CameraRefused 5 @('error_step=open', 'error=Busy recovery=WaitForDevice'))"
"inside=$(Test-CameraRefused 5 @('spike_s3: error=Permission'))"
"longer=$(Test-CameraRefused 5 @('error_step=open', 'error=PermissionPending recovery=Retry'))"
"done=$(Test-CameraRefused 0 @())"
"killed=$(Test-CameraRefused $null @())"
'@
$expected = @('status3=True', 'formats=True', 'busy=False', 'inside=False', 'longer=False', 'done=False', 'killed=False')
Check 'a_refused_camera_is_recognised_two_ways' (Test-Same ($child.Out -join "`n") ($expected -join "`n")) (Show-Lines $child)

if ($script:Failures -gt 0) {
  Say "$script:Failures check(s) failed"
  exit 1
}
Say 'all case checks passed'
exit 0
