# SPDX-License-Identifier: GPL-3.0-or-later
#
# Tests the real-camera gate of scripts/run_spike_s3_windows.ps1
# (.claude/rules/engineering.md, "Checks on a real camera"): `case` and
# `system-rate` refuse with exit 3 before anything else runs unless
# GARIM_OPEN_REAL_CAMERA holds, byte for byte, the value the `spike_s3`
# example checks (`CONSENT_VARIABLE` and `CONSENT_VALUE` in
# crates/garim-capture/examples/spike_s3.rs); `list` and `abort-check` are
# not gated.
#
# This test opens no camera, and no run reaches a device. The variable is
# set only in the child processes of tests 3 and 4; test 3 (`case bogus`)
# stops at the usage check, and test 4 (the valid words `case 1280x720 30`
# and a `system-rate`) runs only while no example is built, so it stops at
# "build the example first". Test 5 runs `list` and `abort-check` without
# the variable and only while no example is built: once with nothing at the
# example's path (both refuse "build the example first") and `list` once
# more with an empty placeholder there (starting it fails, exit 1). Every
# other run ends at the gate's refusal. With a real built example, only the
# gate's refusals run; tests 4 and 5 are skipped. No camera, no Python and
# no built example are needed.
#
# Windows PowerShell 5.1 only (`powershell.exe`), not `pwsh`:
#
#   powershell.exe -NoProfile -File scripts\test_run_spike_s3_windows_gate.ps1
#
# One line per check; exit status 0 only if every check passed.

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$root = Split-Path -Parent $PSScriptRoot
$runner = Join-Path $root 'scripts\run_spike_s3_windows.ps1'
$exampleSource = Join-Path $root 'crates\garim-capture\examples\spike_s3.rs'
$example = Join-Path $root 'target\release\examples\spike_s3.exe'
$powershell = Join-Path $PSHOME 'powershell.exe'
$script:Failures = 0

function Say([string]$Line) { [Console]::Out.WriteLine($Line) }
function Check([string]$Label, [bool]$Ok, [string]$Why) {
  if ($Ok) { Say "PASS: $Label"; return }
  $script:Failures++
  Say "FAIL: ${Label}: $Why"
}
function Test-Same([string]$A, [string]$B) { [string]::Equals($A, $B, [StringComparison]::Ordinal) }
function Test-Starts([string]$Line, [string]$Prefix) { $Line.StartsWith($Prefix, [StringComparison]::Ordinal) }

# The one capture group of the one match of $Pattern in $Path, or $null.
function Get-OneMatch([string]$Path, [string]$Pattern) {
  $found = [regex]::Matches([IO.File]::ReadAllText($Path), $Pattern, 'Multiline')
  if ($found.Count -ne 1) { return $null }
  $found[0].Groups[1].Value
}

# --- (a) the one definition of the name and the value ----------------------

$name = Get-OneMatch $exampleSource '^const CONSENT_VARIABLE: &str = "([^"]+)";\r?$'
$value = Get-OneMatch $exampleSource '^const CONSENT_VALUE: &str = "([^"]+)";\r?$'
if (-not $name -or -not $value) {
  Say 'FAIL: cannot read CONSENT_VARIABLE and CONSENT_VALUE from spike_s3.rs; nothing else is tested'
  exit 1
}
# Anchored to the gate's own `if` line, so a comment cannot satisfy it.
$comparison = [regex]::Matches([IO.File]::ReadAllText($runner),
  "(?m)^\s*if \(-not \[string\]::Equals\(\[Environment\]::GetEnvironmentVariable\('([^']+)'\), '([^']+)', \[StringComparison\]::Ordinal\)\)")
Check 'literal: the script compares ordinally, once' ($comparison.Count -eq 1) "found $($comparison.Count) ordinal comparisons"
if ($comparison.Count -eq 1) {
  $groups = $comparison[0].Groups
  Check 'literal: the variable name is CONSENT_VARIABLE' (Test-Same $groups[1].Value $name) "'$($groups[1].Value)'"
  Check 'literal: the value is CONSENT_VALUE' (Test-Same $groups[2].Value $value) 'the script and the example differ'
}

# --- running the script -------------------------------------------------------

$gate = "$name is not set as .claude/rules/engineering.md asks: this mode opens the camera"
$refusalLine = "run_spike_s3_windows.ps1: $gate"
$buildFirst = 'run_spike_s3_windows.ps1: build the example first'
$guardPrefixes = @('wer_machine_localdumps=', 'override=', 'registry_root=', 'abort_check_marker=', 'run=python-image', 'run=list')
$runs = 0

# Runs powershell.exe with $Arguments and only $Consent (when not $null) of
# the gate's and the runner's variables; returns Status, Out and Err lines.
function Invoke-Child([string]$Arguments, $Consent) {
  $info = New-Object Diagnostics.ProcessStartInfo($powershell, "-NoProfile $Arguments")
  $info.UseShellExecute = $false
  $info.RedirectStandardOutput = $true
  $info.RedirectStandardError = $true
  foreach ($key in @($info.EnvironmentVariables.Keys)) {
    if ($key -like 'SPIKE_S3_*' -or $key -eq $name) { $info.EnvironmentVariables.Remove($key) }
  }
  if ($null -ne $Consent) { $info.EnvironmentVariables[$name] = $Consent }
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

# Runs the script on a fresh scratch directory (not yet created, under %TEMP%).
function Invoke-Runner([string]$Words, $Consent) {
  $script:runs++
  Invoke-Child "-File `"$runner`" -Scratch `"$work\run$script:runs`" $Words" $Consent
}

function Get-LastErr($Run) { if ($Run.Err.Count -gt 0) { $Run.Err[-1] } else { '' } }

function Assert-GateRefusal([string]$Label, $Run) {
  $why = @()
  if ($Run.Status -ne 3) { $why += "exit $($Run.Status)" }
  if (-not (Test-Same (Get-LastErr $Run) $refusalLine)) { $why += "stderr: $($Run.Err -join ' | ')" }
  $others = @($Run.Err | Select-Object -SkipLast 1 | Where-Object { -not (Test-Starts $_ 'fatal: not a git repository') })
  if ($others.Count -gt 0) { $why += "other stderr: $($others -join ' | ')" }
  $ran = @($Run.Out | Where-Object { $line = $_; @($guardPrefixes | Where-Object { Test-Starts $line $_ }).Count -gt 0 })
  if ($ran.Count -gt 0) { $why += "stdout: $($ran -join ' | ')" }
  Check $Label ($why.Count -eq 0) ($why -join '; ')
}

# Test 5's check: no line of the gate, and the exit status and the start of
# the last stderr line (with -AnyLine: of some stderr line) this state gives
# without a gate.
function Assert-NotGated([string]$Label, $Run, [int]$Status, [string]$ErrStart, [switch]$AnyLine) {
  $why = @()
  $seen = @($Run.Out + $Run.Err | Where-Object { $_.Contains($gate) -or (Test-Starts $_ 'real_camera_gate=') })
  if ($seen.Count -gt 0) { $why += "gate lines: $($seen -join ' | ')" }
  if ($Run.Status -ne $Status) { $why += "exit $($Run.Status), not $Status" }
  if ($AnyLine) { $found = @($Run.Err | Where-Object { Test-Starts $_ $ErrStart }).Count -gt 0 }
  else { $found = Test-Starts (Get-LastErr $Run) $ErrStart }
  if (-not $found) { $why += "stderr: $($Run.Err -join ' | ')" }
  Check "list_and_abort_check_are_not_gated: $Label" ($why.Count -eq 0) ($why -join '; ')
}

$negatives = [ordered]@{
  'unset' = $null; 'capitalised' = 'The-Developer-Is-Present'; 'trailing space' = "$value "
  'leading space' = " $value"; 'soft hyphen' = "$value$([char]0xAD)"
}
$caseWords = @('case 1280x720 30', 'CASE 1280x720 30', 'system-rate 640x480 30 YUY2')

# Test 1 for one state of the example's path.
function Test-Refusals([string]$Example) {
  foreach ($words in $caseWords) {
    foreach ($negative in $negatives.GetEnumerator()) {
      $run = Invoke-Runner $words $negative.Value
      Assert-GateRefusal "the_gate_refuses_without_the_switch: $words, $($negative.Key), example $Example" $run
    }
  }
}

# Test 5 with the placeholder in place. Starting the empty file fails, so
# `list` ends in the runner's "unexpected error", exit 1, followed on stderr
# by PowerShell's position lines (measured in the test guest). `abort-check` is not run here: on a machine with Python,
# rustc and the crash guard in place it would start the real abort check
# (a build, two aborts, a settle wait and a marker).
function Test-NotGatedWithPlaceholder {
  $run = Invoke-Runner 'list' $null
  Assert-NotGated 'list, example present (placeholder)' $run 1 'run_spike_s3_windows.ps1: unexpected error' -AnyLine
}

# Creates the placeholder and runs $Body; afterwards removes the file and
# then each directory the test created, deepest first, only while empty.
function Invoke-WithPlaceholder([scriptblock]$Body) {
  $created = @()
  $dir = Split-Path -Parent $example
  while (-not (Test-Path -LiteralPath $dir)) { $created += $dir; $dir = Split-Path -Parent $dir }
  $null = New-Item -ItemType File -Force -Path $example
  try { & $Body }
  finally {
    Remove-Item -LiteralPath $example -Force
    foreach ($dir in $created) {
      if (@(Get-ChildItem -LiteralPath $dir -Force).Count -eq 0) { Remove-Item -LiteralPath $dir -Force }
      else { Say "NOTE: left $dir, which holds files the test did not create" }
    }
  }
}

$work = Join-Path $env:TEMP "garim-gate-test-$([guid]::NewGuid().ToString('N'))"
$null = New-Item -ItemType Directory -Path $work
try {
  # --- test 1 ---------------------------------------------------------------
  $realExample = Test-Path -LiteralPath $example
  if ($realExample) {
    Say "NOTE: a built example exists at $example; only the 'example present' half of test 1 runs"
    Test-Refusals 'present'
  } else {
    Invoke-WithPlaceholder { Test-Refusals 'present (placeholder)'; Test-NotGatedWithPlaceholder }
    Test-Refusals 'absent'
  }

  # --- test 2 ---------------------------------------------------------------
  Assert-GateRefusal 'bad_arguments_without_the_switch_are_refused_not_usage' (Invoke-Runner 'case bogus' $null)

  # --- test 3 ---------------------------------------------------------------
  $run = Invoke-Runner 'case bogus' $value
  Check 'bad_arguments_with_the_switch_are_usage' ($run.Status -eq 2) "exit $($run.Status): $($run.Err -join ' | ')"

  # --- tests 4 and 5: only while no example exists, so no run reaches a device
  if ($realExample -or (Test-Path -LiteralPath $example)) {
    Say 'SKIP: the_switch_lets_the_run_go_on: a built example exists, and with the switch set this run could reach a camera'
    Say 'SKIP: list_and_abort_check_are_not_gated: a built example exists, and `list` and `abort-check` would run it'
  } else {
    foreach ($words in @('case 1280x720 30', 'system-rate 640x480 30 YUY2')) {
      $run = Invoke-Runner $words $value
      $gateSet = @($run.Out | Where-Object { Test-Same $_ 'real_camera_gate=set' }).Count -eq 1
      $ok = $run.Status -eq 3 -and $gateSet -and (Test-Starts (Get-LastErr $run) $buildFirst)
      Check "the_switch_lets_the_run_go_on: $words" $ok `
        "exit $($run.Status), stdout: $($run.Out -join ' | '), stderr: $($run.Err -join ' | ')"
    }
    foreach ($words in @('list', 'abort-check')) {
      Assert-NotGated "$words, example absent" (Invoke-Runner $words $null) 3 $buildFirst
    }
  }

  # --- test 6 ---------------------------------------------------------------
  $quoted = $runner -replace "'", "''"
  $dotSourced = @"
. '$quoted'
try { Mode-SystemRate @('640x480', '30', 'YUY2'); 'NO_THROW' }
catch { "MESSAGE=`$(`$_.Exception.Message)"; "REFUSAL=`$script:Refusal"; "CODE=`$script:RefusalCode" }
"@
  $encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($dotSourced))
  $run = Invoke-Child "-EncodedCommand $encoded" $null
  $expected = @("MESSAGE=$refusalLine", "REFUSAL=$gate", 'CODE=3')
  Check 'the_function_refuses_when_called_after_dot_sourcing' `
    (Test-Same ($run.Out -join "`n") ($expected -join "`n")) "stdout: $($run.Out -join ' | '); stderr: $($run.Err -join ' | ')"
} finally {
  Remove-Item -LiteralPath $work -Recurse -Force
}

if ($script:Failures -gt 0) {
  Say "$script:Failures check(s) failed"
  exit 1
}
Say 'all gate checks passed'
exit 0
