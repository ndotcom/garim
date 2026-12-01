# SPDX-License-Identifier: GPL-3.0-or-later
#
# Configures and builds the trees under build/<arch>, from platform/windows:
#   scripts/build.ps1 [-Arch x64,x86,arm64,arm64x] [-Config Release]
# arm64x builds the arm64 tree first (its link writes the response file the
# ARM64EC link reads), then build/arm64ec, whose only output is
# garim-camera-arm64x.dll.
#
# Spike part 2 (branch spike/vcam-win-part2 only):
#   -Variant <0-3>  the identity row of src/identity.h; trees get "-v<n>"
#   -SpikeStart     the filter starts the measurement stubs; trees get
#                   "-start" (arm64, arm64x and x86 only). The ARM64 stub is
#                   copied beside the Arm64X DLL.
#   -Arch forwarder the Arm64X pure forwarder build/forwarder/
#                   garim-camera-fwd.dll, with the variant-3 ARM64 and x64
#                   DLLs copied beside it (build them first:
#                   -Variant 3 -Arch arm64,x64).
#
# The generator follows the newest installed Visual Studio (vswhere): its
# major version (17, 18, ...) picks the "Visual Studio <major> <year>"
# generator that CMake itself lists in `cmake --help`, so no year is
# guessed here. CMake is the one inside that Visual Studio when it lists the
# generator, else the one on PATH. Both choices are printed, so a CI log
# shows them.
param(
    [string[]]$Arch = @('x64', 'x86', 'arm64', 'arm64x'),
    [string]$Config = 'Release',
    [ValidateRange(0, 3)][int]$Variant = 0,
    [switch]$SpikeStart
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

$suffix = ''
if ($Variant -ne 0) { $suffix += "-v$Variant" }
if ($SpikeStart) { $suffix += '-start' }
$spikeArgs = @("-DGARIM_VARIANT=$Variant", "-DGARIM_SPIKE_START=$(if ($SpikeStart) { 'ON' } else { 'OFF' })")

# The Arm64X pure forwarder, by Microsoft's steps ("Building an Arm64X pure
# forwarder DLL", https://learn.microsoft.com/en-us/windows/arm/arm64x-build),
# run "from the Arm64 developer command prompt" (here vcvarsall arm64,
# imported into this process): two empty objects; the page's import
# libraries, "link /lib /machine:x64 /def:foo_x64.def /out:foo_x64.lib" and
# "link /lib /machine:arm64 /def:foo_arm64.def /out:foo_arm64.lib", plus
# /name: (this spike's own: its .def files are not named after the
# targets); and the page's link line, which lists both libraries and does
# not pass /nodefaultlib. Measured with check_toolchain.ps1's /Zl and
# /nodefaultlib: without the import libraries the link fails with LNK2001 on
# every forwarded name; with them, on __os_arm64x_dispatch_icall and
# __icall_helper_arm64ec (EC symbols).
function Build-Forwarder {
    $out = Join-Path $root 'build\forwarder'
    $src = Join-Path $root 'forwarder'
    $targets = @((Join-Path $root 'build\arm64-v3\Release\garim-camera-arm64.dll'),
                 (Join-Path $root 'build\x64-v3\Release\garim-camera-x64.dll'))
    foreach ($t in $targets) { if (-not (Test-Path $t)) { throw "$t is missing: build -Variant 3 -Arch arm64,x64 first" } }
    $vcvars = Join-Path $vsPath 'VC\Auxiliary\Build\vcvarsall.bat'
    foreach ($line in (& cmd.exe /d /c "`"$vcvars`" arm64 >nul && set")) {
        if ($line -match '^([^=]+)=(.*)$') { Set-Item -Path "env:$($Matches[1])" -Value $Matches[2] }
    }
    New-Item -ItemType Directory -Force $out | Out-Null
    $steps = @(
        @('cl', '/nologo', '/c', "$src\empty.cpp", "/Fo$out\empty_arm64.obj"),
        @('cl', '/nologo', '/c', '/arm64EC', "$src\empty.cpp", "/Fo$out\empty_x64.obj"),
        @('link', '/lib', '/nologo', '/machine:arm64', "/def:$src\arm64.def", '/name:garim-camera-arm64.dll', "/out:$out\garim-camera-arm64.lib"),
        @('link', '/lib', '/nologo', '/machine:x64', "/def:$src\x64.def", '/name:garim-camera-x64.dll', "/out:$out\garim-camera-x64.lib"),
        @('link', '/nologo', '/dll', '/noentry', '/machine:arm64x', "/defArm64Native:$src\arm64.def", "/def:$src\x64.def",
          "$out\empty_arm64.obj", "$out\empty_x64.obj", "/out:$out\garim-camera-fwd.dll", "$out\garim-camera-arm64.lib", "$out\garim-camera-x64.lib")
    )
    foreach ($step in $steps) {
        & $step[0] $step[1..($step.Count - 1)]
        if ($LASTEXITCODE -ne 0) { throw "$($step[0]) failed ($LASTEXITCODE): $($step -join ' ')" }
    }
    Copy-Item $targets $out
    Write-Output "forwarder: $out\garim-camera-fwd.dll, targets copied beside it"
}

$wanted = [System.Collections.Generic.List[string]]::new()
foreach ($a in $Arch) { foreach ($part in ($a -split ',')) { $wanted.Add($part.Trim().ToLower()) } }
if ($wanted.Contains('arm64x') -and -not $wanted.Contains('arm64')) { $wanted.Insert(0, 'arm64') }
# The x64 -start DLL is not built: on Windows on ARM the Arm64X -start DLL,
# with the ARM64 stub beside it, serves emulated x64 readers too.
if ($SpikeStart -and $wanted.Contains('x64')) { throw '-SpikeStart builds arm64, arm64x and x86 only' }

foreach ($a in @('x64', 'x86', 'arm64', 'arm64x', 'forwarder')) {
    if (-not $wanted.Contains($a)) { continue }
    switch ($a) {
        'x64' { Invoke-Tree "x64$suffix" 'x64' $spikeArgs }
        'x86' { Invoke-Tree "x86$suffix" 'Win32' $spikeArgs }
        'arm64' { Invoke-Tree "arm64$suffix" 'ARM64' (@('-DBUILD_AS_ARM64X=ARM64') + $spikeArgs) }
        'arm64x' {
            $repros = (Join-Path $root "build\arm64$suffix\repros") -replace '\\', '/'
            Invoke-Tree "arm64ec$suffix" 'ARM64EC' (@('-DBUILD_AS_ARM64X=ARM64EC', "-DGARIM_ARM64_REPRO_DIR=$repros") + $spikeArgs)
            if ($SpikeStart) {
                Copy-Item (Join-Path $root "build\arm64$suffix\$Config\garim-spike-stub.exe") (Join-Path $root "build\arm64ec$suffix\$Config")
            }
        }
        'forwarder' { Build-Forwarder }
    }
}
