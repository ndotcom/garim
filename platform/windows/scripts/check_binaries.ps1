# SPDX-License-Identifier: GPL-3.0-or-later
#
# Checks the built DLLs with dumpbin, from platform/windows:
#   scripts/check_binaries.ps1
# For each garim-camera-*.dll under build/: the four COM exports, and no
# dependency on a separately installed C runtime (VCRUNTIME, MSVCP,
# api-ms-win-crt), since the DLL loads into other applications' processes.
# The Arm64X image must say ARM64X in its headers; every DLL must carry
# control-flow guard, dynamic base and NX, and the x64 DLL CET
# compatibility. Exit 1 on any failure,
# 2 when no DLL was found.
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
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
    if ($problems) {
        $failed = $true
        $problems | ForEach-Object { Write-Output "  FAILED: $_" }
    } else {
        Write-Output '  ok'
    }
}
if ($failed) { exit 1 }
exit 0
