# SPDX-License-Identifier: GPL-3.0-or-later
#
# Checks the built DLLs with dumpbin, from platform/windows:
#   scripts/check_binaries.ps1
# For each garim-camera-*.dll under build/: the four COM exports, and no
# dependency on a separately installed C runtime (VCRUNTIME, MSVCP,
# api-ms-win-crt), since the DLL loads into other applications' processes.
# The Arm64X image must say ARM64X in its headers; every DLL must carry
# control-flow guard, dynamic base and NX, and the x64 DLL CET
# compatibility. Every DLL that ships (x86, x64, Arm64X) must state
# Garim's identity and version in its version resource; the ARM64 tree's
# DLL, only the native half of the Arm64X image, states none. No DLL may
# import a function that starts a process (Get-FilterImportProblems in
# package.ps1: the filter does not start the host), and each must list at
# least one kernel32.dll function. The control: every start_job_helper.exe
# under build/*/Release, which links the same objects and calls the start
# step, must list a function beginning with CreateProcess, and at least one
# must exist; the first one's kernel32.dll functions are printed as read,
# so the log shows the reader at work. Exit 1 on any failure, 2 when no DLL
# was found.
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
# package.ps1's functions, in a module of their own so that its parameters
# and variables stay out of this script; Get-WorkspaceVersion,
# Get-ImportedFunctions and Get-FilterImportProblems are used.
Import-Module (New-Module -Name GarimPackage -ScriptBlock { param($Path) . $Path; Export-ModuleMember -Function * } -ArgumentList (Join-Path $PSScriptRoot 'package.ps1')) -Force
$workspace = Get-WorkspaceVersion ([IO.Path]::GetFullPath((Join-Path $root '..\..\Cargo.toml')))
# The sign is built from its code point: this file is ASCII.
$copyright = 'Copyright ' + [char]0x00A9 + ' 2026 Netwalk Studio. GPL-3.0-or-later.'

# What is wrong with $Dll's version resource, one line each. The ARM64
# half ships nowhere and is given no resource. The Arm64X image takes one
# resource, the ARM64EC tree's: its link shows that (a second would fail
# it), and the strings checked here show that it is the right one.
function Get-VersionProblems([IO.FileInfo]$Dll) {
    $info = [Diagnostics.FileVersionInfo]::GetVersionInfo($Dll.FullName)
    if ($Dll.Name -eq 'garim-camera-arm64.dll') {
        if ([string]$info.FileDescription -cne '') { "the ARM64 half describes itself as '$($info.FileDescription)'" }
        return
    }
    $expected = [ordered]@{
        CompanyName = 'Netwalk Studio'; FileDescription = 'Garim Camera'; ProductName = 'Garim'
        InternalName = $Dll.BaseName; OriginalFilename = $Dll.Name; LegalCopyright = $copyright
        FileVersion = $workspace; ProductVersion = $workspace
    }
    foreach ($name in $expected.Keys) {
        $value = [string]$info.$name
        if ($value -cne $expected[$name]) { "$name is '$value', not '$($expected[$name])'" }
    }
    $file = @($info.FileMajorPart, $info.FileMinorPart, $info.FileBuildPart, $info.FilePrivatePart) -join '.'
    if ($file -cne "$workspace.0") { "the file version is $file, not $workspace.0" }
    $product = @($info.ProductMajorPart, $info.ProductMinorPart, $info.ProductBuildPart, $info.ProductPrivatePart) -join '.'
    if ($product -cne "$workspace.0") { "the product version is $product, not $workspace.0" }
}

$vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
$dumpbin = @(& $vswhere -latest -products * -find 'VC\Tools\MSVC\**\bin\Hostx64\x64\dumpbin.exe')[0]
if (-not $dumpbin) { throw 'dumpbin not found' }

$dlls = Get-ChildItem -Path (Join-Path $root 'build') -Recurse -Filter 'garim-camera-*.dll' -ErrorAction SilentlyContinue |
    Where-Object { $_.Directory.Name -eq 'Release' }
if (-not $dlls) { Write-Output 'no garim-camera DLL under build/'; exit 2 }

$failed = $false
foreach ($dll in $dlls) {
    $headers = & $dumpbin /nologo /headers $dll.FullName
    $machine = ($headers | Select-String 'machine \(' | Select-Object -First 1).Line.Trim()
    $dependents = & $dumpbin /nologo /dependents $dll.FullName | Where-Object { $_ -match '^\s+\S+\.dll\s*$' } | ForEach-Object { $_.Trim() }
    $exports = & $dumpbin /nologo /exports $dll.FullName | Where-Object { $_ -match '\bDll\w+$' } | ForEach-Object { ($_ -split '\s+')[-1] }
    Write-Output "$($dll.Name): $machine"
    Write-Output "  dependents: $($dependents -join ', ')"
    Write-Output "  exports: $($exports -join ', ')"
    $problems = @()
    if ($dll.Name -like '*arm64x*' -and $machine -notmatch 'ARM64X') { $problems += 'not an ARM64X image' }
    # Hardening the design asks for: control-flow guard, dynamic base and NX
    # on every DLL; CET compatibility on x64 only (the only architecture
    # /CETCOMPAT applies to).
    $characteristics = $headers | ForEach-Object { $_.Trim() }
    foreach ($flag in 'Control Flow Guard', 'Dynamic base', 'NX compatible') {
        if ($characteristics -notcontains $flag) { $problems += "no '$flag' in the headers" }
    }
    $cet = $characteristics -contains 'CET compatible'
    if ($dll.Name -like '*-x64.dll' -and -not $cet) { $problems += "no 'CET compatible' in the headers" }
    Write-Output "  hardening: $(@('Control Flow Guard', 'Dynamic base', 'NX compatible') | Where-Object { $characteristics -contains $_ }) $(if ($cet) { 'CET compatible' })"
    if ($dependents -match '^(vcruntime|msvcp|api-ms-win-crt)') { $problems += 'depends on a separately installed C runtime' }
    foreach ($name in 'DllCanUnloadNow', 'DllGetClassObject', 'DllRegisterServer', 'DllUnregisterServer') {
        if ($exports -notcontains $name) { $problems += "missing export $name" }
    }
    $info = [Diagnostics.FileVersionInfo]::GetVersionInfo($dll.FullName)
    Write-Output "  version: '$($info.FileDescription)' $($info.FileVersion) ($($info.FileMajorPart).$($info.FileMinorPart).$($info.FileBuildPart).$($info.FilePrivatePart))"
    $problems += @(Get-VersionProblems $dll)
    $functions = @(Get-ImportedFunctions $dumpbin $dll.FullName)
    $importProblems = @(Get-FilterImportProblems $functions)
    if ($importProblems.Count -eq 0) { Write-Output "  imports: $($functions.Count) functions, none that starts a process" }
    $problems += $importProblems
    if ($problems) {
        $failed = $true
        $problems | ForEach-Object { Write-Output "  FAILED: $_" }
    } else {
        Write-Output '  ok'
    }
}
# The control: a reader that cannot see a process start in the helper would
# not see one in a filter either. build/arm64ec has no helper (that tree
# builds no tests); its image is checked by the rule above alone.
$helpers = @(Get-ChildItem -Path (Join-Path $root 'build') -Recurse -Filter 'start_job_helper.exe' -ErrorAction SilentlyContinue |
        Where-Object { $_.Directory.Name -eq 'Release' })
if ($helpers.Count -eq 0) {
    $failed = $true
    Write-Output 'control: no start_job_helper.exe under build/*/Release'
    Write-Output '  FAILED: the import rule has no control'
}
$first = $true
foreach ($helper in $helpers) {
    $functions = @(Get-ImportedFunctions $dumpbin $helper.FullName)
    Write-Output "control $($helper.Directory.Parent.Name)\$($helper.Name): $($functions.Count) functions"
    if ($first) {
        Write-Output "  kernel32.dll functions as read: $(@($functions | Where-Object { $_.StartsWith('kernel32.dll!', [StringComparison]::Ordinal) }) -join ', ')"
        $first = $false
    }
    $starts = @($functions | Where-Object { $_.Substring($_.IndexOf('!') + 1).StartsWith('CreateProcess', [StringComparison]::Ordinal) })
    if ($starts.Count -eq 0) {
        $failed = $true
        Write-Output '  FAILED: no function beginning with CreateProcess listed'
    } else {
        Write-Output "  ok: $($starts -join ', ')"
    }
}
if ($failed) { exit 1 }
exit 0
