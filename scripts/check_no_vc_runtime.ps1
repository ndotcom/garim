# SPDX-License-Identifier: GPL-3.0-or-later
#
# Checks with dumpbin that a binary imports no Visual C++ runtime DLL
# (VCRUNTIME*, MSVCP*, CONCRT*, VCOMP*): the Windows host links the C
# runtime statically (.cargo/config.toml), so the installer ships no
# redistributable for it. PowerShell 7:
#
#   pwsh scripts/check_no_vc_runtime.ps1 <binary> [-MustImport <binary>]
#
# With -MustImport, that other binary (onnxruntime.dll in CI) must import a
# runtime DLL by the same matcher, so a matcher that matches nothing fails.
# The checked binary's dependents must include KERNEL32.dll, so a dumpbin
# that read nothing fails too. Prints the dependents it saw; exit 0 when
# every check passed, 1 otherwise. dumpbin is found as
# platform/windows/scripts/check_binaries.ps1 finds it.
#
# Dot-sourced (scripts/test_check_no_vc_runtime.ps1), it only defines the
# functions, which work on dumpbin's text.
param([string]$Binary, [string]$MustImport)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

# The DLL names of dumpbin's /dependents output: its indented lines that
# name a .dll, trimmed.
function Dependents([string[]]$Lines) {
    @($Lines | Where-Object { $_ -match '^\s+\S+\.dll\s*$' } | ForEach-Object { $_.Trim() })
}

# The Visual C++ runtime DLLs among them, compared without case.
function RuntimeImports([string[]]$Lines) {
    @(Dependents $Lines | Where-Object { $_ -match '^(vcruntime|msvcp|concrt|vcomp)\d' })
}

# What is wrong with a binary whose /dependents output is $Lines and whose
# dumpbin exit code is $Exit; empty when nothing is.
function HostProblems([string[]]$Lines, [int]$Exit) {
    $problems = @()
    if ($Exit -ne 0) { $problems += "dumpbin failed: exit $Exit" }
    if (-not (@(Dependents $Lines) -contains 'KERNEL32.dll')) { $problems += 'no KERNEL32.dll among the dependents: dumpbin saw no imports' }
    $runtime = @(RuntimeImports $Lines)
    if ($runtime.Count -gt 0) { $problems += "imports a Visual C++ runtime: $($runtime -join ', ')" }
    @($problems)
}

# What is wrong with the control: it must import a runtime DLL.
function ControlProblems([string[]]$Lines, [int]$Exit) {
    $problems = @()
    if ($Exit -ne 0) { $problems += "dumpbin failed on the control: exit $Exit" }
    if (@(RuntimeImports $Lines).Count -eq 0) { $problems += 'the control imports no Visual C++ runtime: this check can no longer see one' }
    @($problems)
}

if ($MyInvocation.InvocationName -eq '.') { return }

if (-not $Binary) { Write-Output 'usage: check_no_vc_runtime.ps1 <binary> [-MustImport <binary>]'; exit 1 }
$vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
$dumpbin = @(& $vswhere -latest -products * -find 'VC\Tools\MSVC\**\bin\Hostx64\x64\dumpbin.exe')[0]
if (-not $dumpbin) { Write-Output 'FAILED: dumpbin not found'; exit 1 }

$lines = @(& $dumpbin /nologo /dependents $Binary)
$exit = $LASTEXITCODE
Write-Output "${Binary}: dependents: $(@(Dependents $lines) -join ', ')"
$problems = @(HostProblems $lines $exit)
if ($MustImport) {
    $controlLines = @(& $dumpbin /nologo /dependents $MustImport)
    $controlExit = $LASTEXITCODE
    Write-Output "${MustImport} (control): dependents: $(@(Dependents $controlLines) -join ', ')"
    $problems += @(ControlProblems $controlLines $controlExit)
}
if ($problems.Count -gt 0) {
    $lines | ForEach-Object { Write-Output "  | $_" }
    $problems | ForEach-Object { Write-Output "FAILED: $_" }
    exit 1
}
Write-Output 'ok: no Visual C++ runtime imported'
exit 0
