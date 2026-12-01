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
#
# Spike part 2 (branch spike/vcam-win-part2 only): every DLL of a "-start"
# tree must import CreateProcessW in each view, and every other DLL in none,
# so a -start build cannot pass as a default one.
#   -Start      only that rule.
#   -Forwarder  build/forwarder/garim-camera-fwd.dll is ARM64X, its four COM
#               exports forward to garim-camera-arm64.<name> in the native
#               view and to garim-camera-x64.<name> in the x64 view, and
#               neither view imports a garim-camera-* module (a pure
#               forwarder imports none); its imports are printed.
# An Arm64X image's x64 view differs from its native one by the ARM64X
# dynamic relocations (Microsoft, "Arm64X PE files",
# https://learn.microsoft.com/en-us/windows/arm/arm64x-pe); dumpbin prints
# them with /loadconfig /otherarchmetadata:all, and the export and import
# directories of each view are read from the file here.
param([switch]$Forwarder, [switch]$Start)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
$dumpbin = @(& $vswhere -latest -products * -find 'VC\Tools\MSVC\**\bin\Hostx64\x64\dumpbin.exe')[0]
if (-not $dumpbin) { throw 'dumpbin not found' }

# Sections and, per view, the export and import directories (RVA, size).
# X64Failure is set when the image has ARM64X relocations but none of them
# patches these directories: the x64 view could not be read.
function Get-PeViews([string]$Path) {
    $b = [IO.File]::ReadAllBytes($Path)
    $pe = [BitConverter]::ToInt32($b, 0x3C)
    $opt = $pe + 24
    $wide = [BitConverter]::ToUInt16($b, $opt) -eq 0x20B
    $dirs = $opt + $(if ($wide) { 112 } else { 96 })
    $table = $opt + [BitConverter]::ToUInt16($b, $pe + 20)
    $sectionCount = [BitConverter]::ToUInt16($b, $pe + 6)
    $sections = for ($i = 0; $i -lt $sectionCount; $i++) {
        $at = $table + 40 * $i
        [pscustomobject]@{
            Va = [BitConverter]::ToUInt32($b, $at + 12)
            Size = [Math]::Max([BitConverter]::ToUInt32($b, $at + 8), [BitConverter]::ToUInt32($b, $at + 16))
            Raw = [BitConverter]::ToUInt32($b, $at + 20)
        }
    }
    $native = [uint32[]]@(0..3 | ForEach-Object { [BitConverter]::ToUInt32($b, $dirs + 4 * $_) })
    $views = [ordered]@{ native = $native }
    $failure = $null
    if ([BitConverter]::ToUInt16($b, $pe + 4) -eq 0xAA64) {
        $x64 = $native.Clone()
        $patched = 0
        $fixups = & $dumpbin /nologo /loadconfig /otherarchmetadata:all $Path
        foreach ($line in $fixups) {
            if ($line -match 'rva ([0-9A-F]+), 4 bytes, target value ([0-9A-F]+)') {
                $slot = ([Convert]::ToInt32($Matches[1], 16) - $dirs) / 4
                if ($slot -ge 0 -and $slot -lt 4 -and $slot -eq [Math]::Floor($slot)) {
                    $x64[$slot] = [Convert]::ToUInt32($Matches[2], 16)
                    $patched++
                }
            }
        }
        if ($fixups -match 'IMAGE_DYNAMIC_RELOCATION_ARM64X') {
            if ($patched -eq 0) { $failure = 'x64 view not read' } else { $views['x64'] = $x64 }
        }
    }
    [pscustomobject]@{ Bytes = $b; Sections = $sections; Wide = $wide; Views = $views; X64Failure = $failure }
}

function Get-Offset($Pe, [uint32]$Rva) {
    foreach ($s in $Pe.Sections) { if ($Rva -ge $s.Va -and $Rva -lt $s.Va + $s.Size) { return $Rva - $s.Va + $s.Raw } }
    return $Rva # inside the headers
}

function Get-String($Pe, [uint32]$Rva) {
    $at = Get-Offset $Pe $Rva
    $end = [Array]::IndexOf($Pe.Bytes, [byte]0, $at)
    [Text.Encoding]::ASCII.GetString($Pe.Bytes, $at, $end - $at)
}

# "name" or "name -> module.name" for a forwarded export.
function Get-Exports($Pe, [uint32[]]$Dirs) {
    if ($Dirs[0] -eq 0) { return @() }
    $at = Get-Offset $Pe $Dirs[0]
    $b = $Pe.Bytes
    $count = [BitConverter]::ToUInt32($b, $at + 0x18)
    $functions = Get-Offset $Pe ([BitConverter]::ToUInt32($b, $at + 0x1C))
    $names = Get-Offset $Pe ([BitConverter]::ToUInt32($b, $at + 0x20))
    $ordinals = Get-Offset $Pe ([BitConverter]::ToUInt32($b, $at + 0x24))
    for ($i = 0; $i -lt $count; $i++) {
        $name = Get-String $Pe ([BitConverter]::ToUInt32($b, $names + 4 * $i))
        $rva = [BitConverter]::ToUInt32($b, $functions + 4 * [BitConverter]::ToUInt16($b, $ordinals + 2 * $i))
        if ($rva -ge $Dirs[0] -and $rva -lt $Dirs[0] + $Dirs[1]) { "$name -> $(Get-String $Pe $rva)" } else { $name }
    }
}

# "module!function" for every function imported by name, "module!#" for one
# imported by ordinal.
function Get-Imports($Pe, [uint32[]]$Dirs) {
    if ($Dirs[2] -eq 0) { return @() }
    $b = $Pe.Bytes
    $step = if ($Pe.Wide) { 8 } else { 4 }
    for ($at = Get-Offset $Pe $Dirs[2]; [BitConverter]::ToUInt32($b, $at + 12) -ne 0; $at += 20) {
        $module = Get-String $Pe ([BitConverter]::ToUInt32($b, $at + 12))
        $thunks = [BitConverter]::ToUInt32($b, $at)
        if ($thunks -eq 0) { $thunks = [BitConverter]::ToUInt32($b, $at + 16) }
        for ($t = Get-Offset $Pe $thunks; ; $t += $step) {
            $entry = if ($Pe.Wide) { [BitConverter]::ToUInt64($b, $t) } else { [uint64][BitConverter]::ToUInt32($b, $t) }
            if ($entry -eq 0) { break }
            # The top bit marks an import by ordinal (a shift: PowerShell
            # reads 0x8000000000000000 as a negative Int64).
            $byOrdinal = ($entry -shr $(if ($Pe.Wide) { 63 } else { 31 })) -ne 0
            if ($byOrdinal) { "$module!#" } else { "$module!$(Get-String $Pe ([uint32]($entry + 2)))" }
        }
    }
}

if ($Forwarder) {
    $path = Join-Path $root 'build\forwarder\garim-camera-fwd.dll'
    if (-not (Test-Path $path)) { Write-Output 'no build/forwarder/garim-camera-fwd.dll'; exit 2 }
    $failed = $false
    $machine = (& $dumpbin /nologo /headers $path | Select-String 'machine \(' | Select-Object -First 1).Line.Trim()
    Write-Output "garim-camera-fwd.dll: $machine"
    if ($machine -notmatch 'ARM64X') { Write-Output '  FAILED: not an ARM64X image'; $failed = $true }
    $pe = Get-PeViews $path
    if ($pe.X64Failure) { Write-Output "  FAILED: $($pe.X64Failure)"; $failed = $true }
    foreach ($view in @{ native = 'garim-camera-arm64'; x64 = 'garim-camera-x64' }.GetEnumerator()) {
        $dirs = $pe.Views[$view.Key]
        $exports = if ($dirs) { @(Get-Exports $pe $dirs) } else { @() }
        $imports = if ($dirs) { @(Get-Imports $pe $dirs) } else { @() }
        Write-Output "  $($view.Key) view exports: $($exports -join ', ')"
        Write-Output "  $($view.Key) view imports: $(if ($imports) { $imports -join ', ' } else { 'none' })"
        if ($imports -like 'garim-camera-*') { Write-Output "  FAILED: $($view.Key) view imports a garim-camera module"; $failed = $true }
        foreach ($name in 'DllCanUnloadNow', 'DllGetClassObject', 'DllRegisterServer', 'DllUnregisterServer') {
            if ($exports -notcontains "$name -> $($view.Value).$name") { Write-Output "  FAILED: $($view.Key) view does not forward $name to $($view.Value)"; $failed = $true }
        }
    }
    if ($failed) { exit 1 }
    Write-Output '  ok'
    exit 0
}

$dlls = Get-ChildItem -Path (Join-Path $root 'build') -Recurse -Filter 'garim-camera-*.dll' -ErrorAction SilentlyContinue |
    Where-Object { $_.Directory.Name -eq 'Release' }
if (-not $dlls) { Write-Output 'no garim-camera DLL under build/'; exit 2 }

$failed = $false
foreach ($dll in $dlls) {
    $problems = @()
    $isStart = $dll.Directory.Parent.Name -like '*-start'
    $pe = Get-PeViews $dll.FullName
    if ($pe.X64Failure) { $problems += $pe.X64Failure }
    Write-Output "$($dll.Directory.Parent.Name)/$($dll.Name):"
    foreach ($view in $pe.Views.GetEnumerator()) {
        $starts = @(Get-Imports $pe $view.Value) -like '*!CreateProcessW'
        $starts = [bool]$starts
        Write-Output "  $($view.Key) view imports CreateProcessW: $starts"
        if ($starts -ne $isStart) { $problems += "$($view.Key) view: CreateProcessW imported $starts in a $(if ($isStart) { '-start' } else { 'default' }) tree" }
    }
    if ($Start) {
        if ($problems) { $failed = $true; $problems | ForEach-Object { Write-Output "  FAILED: $_" } } else { Write-Output '  ok' }
        continue
    }
    $headers = & $dumpbin /nologo /headers $dll.FullName
    $machine = ($headers | Select-String 'machine \(' | Select-Object -First 1).Line.Trim()
    $dependents = & $dumpbin /nologo /dependents $dll.FullName | Where-Object { $_ -match '^\s+\S+\.dll\s*$' } | ForEach-Object { $_.Trim() }
    $exports = & $dumpbin /nologo /exports $dll.FullName | Where-Object { $_ -match '\bDll\w+$' } | ForEach-Object { ($_ -split '\s+')[-1] }
    Write-Output "  machine: $machine"
    Write-Output "  dependents: $($dependents -join ', ')"
    Write-Output "  exports: $($exports -join ', ')"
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
