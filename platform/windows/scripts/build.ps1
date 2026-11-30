# SPDX-License-Identifier: GPL-3.0-or-later
#
# Configures and builds the trees under build/<arch>, from platform/windows:
#   scripts/build.ps1 [-Arch x64,x86,arm64,arm64x] [-Config Release]
# arm64x builds the arm64 tree first (its link writes the response file the
# ARM64EC link reads), then build/arm64ec, whose only output is
# garim-camera-arm64x.dll.
#
# The generator follows the newest installed Visual Studio (vswhere): its
# major version (17, 18, ...) picks the "Visual Studio <major> <year>"
# generator that CMake itself lists in `cmake --help`, so no year is
# guessed here. CMake is the one inside that Visual Studio when it lists the
# generator, else the one on PATH. Both choices are printed, so a CI log
# shows them.
param(
    [string[]]$Arch = @('x64', 'x86', 'arm64', 'arm64x'),
    [string]$Config = 'Release'
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot

$vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
if (-not (Test-Path $vswhere)) { throw "vswhere not found at ${vswhere}; is Visual Studio installed?" }
$vsPath = @(& $vswhere -latest -products * -property installationPath)[0]
$vsVersion = @(& $vswhere -latest -products * -property installationVersion)[0]
if (-not $vsPath -or -not $vsVersion) { throw 'vswhere found no Visual Studio installation' }
$vsMajor = ($vsVersion -split '\.')[0]

# The "Visual Studio <major> <year>" generator this CMake lists, or null.
function Get-VsGenerator([string]$CMake) {
    foreach ($line in (& $CMake --help)) {
        if ($line -match "^\*?\s*(Visual Studio $vsMajor \d{4})\s*(=|$)") { return $Matches[1] }
    }
    return $null
}

$candidates = @(
    (Join-Path $vsPath 'Common7\IDE\CommonExtensions\Microsoft\CMake\CMake\bin\cmake.exe'),
    (Get-Command cmake -ErrorAction SilentlyContinue | ForEach-Object Source)
) | Where-Object { $_ -and (Test-Path $_) } | Select-Object -Unique
$cmake = $null
$generator = $null
foreach ($candidate in $candidates) {
    $generator = Get-VsGenerator $candidate
    if ($generator) { $cmake = $candidate; break }
}
if (-not $cmake) {
    throw "No CMake found lists a generator for Visual Studio $vsMajor ($vsVersion at $vsPath); tried: $($candidates -join ', ')"
}
Write-Output "Visual Studio: $vsPath ($vsVersion)"
Write-Output "CMake: $cmake ($((& $cmake --version)[0]))"
Write-Output "Generator: $generator"

function Invoke-Tree([string]$Dir, [string]$Platform, [string[]]$Extra) {
    $build = Join-Path $root "build\$Dir"
    # CMAKE_GENERATOR_INSTANCE pins the installation vswhere chose, in case
    # several of the same major version are installed.
    & $cmake -S $root -B $build -G $generator -A $Platform "-DCMAKE_GENERATOR_INSTANCE=$vsPath" @Extra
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
