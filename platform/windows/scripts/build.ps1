# SPDX-License-Identifier: GPL-3.0-or-later
#
# Configures and builds the trees under build/<arch>, from platform/windows:
#   scripts/build.ps1 [-Arch x64,x86,arm64,arm64x] [-Config Release]
# arm64x builds the arm64 tree first (its link writes the response file the
# ARM64EC link reads), then build/arm64ec, whose only output is
# garim-camera-arm64x.dll. Finds CMake on PATH or in Visual Studio.
param(
    [string[]]$Arch = @('x64', 'x86', 'arm64', 'arm64x'),
    [string]$Config = 'Release'
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot

function Find-CMake {
    $onPath = Get-Command cmake -ErrorAction SilentlyContinue
    if ($onPath) { return $onPath.Source }
    $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
    if (Test-Path $vswhere) {
        $found = & $vswhere -latest -products * -find 'Common7\IDE\CommonExtensions\Microsoft\CMake\CMake\bin\cmake.exe'
        if ($found) { return @($found)[0] }
    }
    throw 'CMake not found: not on PATH and not in a Visual Studio installation'
}

$cmake = Find-CMake

function Invoke-Tree([string]$Dir, [string]$Platform, [string[]]$Extra) {
    $build = Join-Path $root "build\$Dir"
    & $cmake -S $root -B $build -G 'Visual Studio 17 2022' -A $Platform @Extra
    if ($LASTEXITCODE -ne 0) { throw "configure $Dir failed ($LASTEXITCODE)" }
    & $cmake --build $build --config $Config
    if ($LASTEXITCODE -ne 0) { throw "build $Dir failed ($LASTEXITCODE)" }
}

$wanted = [System.Collections.Generic.List[string]]::new()
foreach ($a in $Arch) { foreach ($part in ($a -split ',')) { $wanted.Add($part.Trim().ToLower()) } }
if ($wanted.Contains('arm64x') -and -not $wanted.Contains('arm64')) { $wanted.Insert(0, 'arm64') }

foreach ($a in @('x64', 'x86', 'arm64', 'arm64x')) {
    if (-not $wanted.Contains($a)) { continue }
    switch ($a) {
        'x64' { Invoke-Tree 'x64' 'x64' @() }
        'x86' { Invoke-Tree 'x86' 'Win32' @() }
        'arm64' { Invoke-Tree 'arm64' 'ARM64' @('-DBUILD_AS_ARM64X=ARM64') }
        'arm64x' {
            $repros = (Join-Path $root 'build\arm64\repros') -replace '\\', '/'
            Invoke-Tree 'arm64ec' 'ARM64EC' @('-DBUILD_AS_ARM64X=ARM64EC', "-DGARIM_ARM64_REPRO_DIR=$repros")
        }
    }
}
