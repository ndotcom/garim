# SPDX-License-Identifier: GPL-3.0-or-later
#
# Tests scripts/check_no_vc_runtime.ps1's matcher on dumpbin /dependents
# output, without dumpbin: the script is dot-sourced, which defines its
# functions and runs nothing. The fixtures below are hand-written in
# dumpbin's format (indented names under "Image has the following
# dependencies:"), not recorded. PowerShell 7:
#
#   pwsh scripts/test_check_no_vc_runtime.ps1
#
# One line per check; exit status 0 only if every check passed.

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

. (Join-Path $PSScriptRoot 'check_no_vc_runtime.ps1')
$script:Failures = 0

function Check([string]$Label, [bool]$Ok) {
    if ($Ok) { Write-Output "ok: $Label" } else { Write-Output "FAILED: $Label"; $script:Failures++ }
}

function Dump([string]$Name, [string[]]$Dlls) {
    @('', "Dump of file $Name", '', 'File Type: EXECUTABLE IMAGE', '', '  Image has the following dependencies:', '') +
    @($Dlls | ForEach-Object { "    $_" }) +
    @('', '  Summary', '', '        1000 .data', '        1000 .text')
}

$dynamicHost = Dump 'garim-app.exe' @('KERNEL32.dll', 'USER32.dll', 'VCRUNTIME140.dll', 'api-ms-win-crt-runtime-l1-1-0.dll', 'ntdll.dll')
$staticHost = Dump 'garim-app.exe' @('KERNEL32.dll', 'USER32.dll', 'ntdll.dll', 'bcryptprimitives.dll')
$onnxRuntime = Dump 'onnxruntime.dll' @('KERNEL32.dll', 'ADVAPI32.dll', 'MSVCP140.dll', 'VCRUNTIME140.dll', 'VCRUNTIME140_1.dll', 'api-ms-win-crt-heap-l1-1-0.dll')
$lowerCase = Dump 'garim-app.exe' @('kernel32.dll', 'vcruntime140.dll')
$lowerCaseStatic = Dump 'garim-app.exe' @('kernel32.dll', 'user32.dll')
$noKernel32 = Dump 'garim-app.exe' @('USER32.dll', 'ntdll.dll')
$cannotOpen = @('', 'LINK : fatal error LNK1181: cannot open input file ''target\debug\garim-app.exe''')

Check 'a host importing VCRUNTIME140.dll fails' (@(HostProblems $dynamicHost 0).Count -gt 0)
Check 'its runtime import is named' ((@(RuntimeImports $dynamicHost) -join ',') -eq 'VCRUNTIME140.dll')
Check 'a static host with only system DLLs passes' (@(HostProblems $staticHost 0).Count -eq 0)
Check 'onnxruntime.dll satisfies the control' (@(ControlProblems $onnxRuntime 0).Count -eq 0)
Check 'a static host does not satisfy the control' (@(ControlProblems $staticHost 0).Count -gt 0)
Check 'lower-case runtime names are found' (@(HostProblems $lowerCase 0).Count -gt 0)
Check 'a lower-case kernel32.dll counts' (@(HostProblems $lowerCaseStatic 0).Count -eq 0)
Check 'an empty output fails' (@(HostProblems @() 0).Count -gt 0)
Check 'an empty output does not satisfy the control' (@(ControlProblems @() 0).Count -gt 0)
Check 'dumpbin''s "cannot open file" output fails' (@(HostProblems $cannotOpen 1181).Count -gt 0)
Check 'a non-zero exit fails a clean list' (@(HostProblems $staticHost 1).Count -gt 0)
Check 'a dependents list without KERNEL32.dll fails' (@(HostProblems $noKernel32 0).Count -gt 0)

if ($script:Failures -gt 0) { exit 1 }
exit 0
