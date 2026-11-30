# SPDX-License-Identifier: GPL-3.0-or-later
#
# What this machine's Visual C++ can build for Garim Camera, before trying:
# finds Visual Studio with vswhere, prints the cl, link and CMake versions
# (runner images cannot pin Visual Studio, so the versions are recorded),
# compiles an empty file for ARM64 and with /arm64EC, and links the two into
# an Arm64X DLL with /machine:arm64x (Microsoft's forwarder recipe, used only
# as a probe: https://learn.microsoft.com/en-us/windows/arm/arm64x-build).
# The Arm64X build also needs /LINKREPROFULLPATHRSP, so the linker must be
# 14.41 (Visual Studio 17.11) or later.
#
# Prints and, under GitHub Actions, writes to GITHUB_OUTPUT:
#   arm64=true|false    ARM64 code compiles
#   arm64x=true|false   ARM64EC compiles, the Arm64X link works, linker >= 14.41
# Exit 1 only when no Visual C++ is found.
$ErrorActionPreference = 'Stop'

$vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
if (-not (Test-Path $vswhere)) { Write-Output 'vswhere not found'; exit 1 }
$vs = & $vswhere -latest -products * -property installationPath
$versionFile = Join-Path $vs 'VC\Auxiliary\Build\Microsoft.VCToolsVersion.default.txt'
if (-not $vs -or -not (Test-Path $versionFile)) { Write-Output 'Visual C++ not found'; exit 1 }
$tools = (Get-Content $versionFile).Trim()
$hostDir = if ($env:PROCESSOR_ARCHITECTURE -eq 'ARM64' -and
               (Test-Path "$vs\VC\Tools\MSVC\$tools\bin\Hostarm64")) { 'Hostarm64' } else { 'Hostx64' }
$bin = "$vs\VC\Tools\MSVC\$tools\bin\$hostDir"
$cmake = & $vswhere -latest -products * -find 'Common7\IDE\CommonExtensions\Microsoft\CMake\CMake\bin\cmake.exe'

Write-Output "Visual Studio: $vs ($(& $vswhere -latest -products * -property installationVersion))"
Write-Output "MSVC tools: $tools, host $hostDir"
if ($cmake) { Write-Output "CMake: $((& $cmake --version)[0])" } else { Write-Output 'CMake: not in Visual Studio' }

$arm64 = $false
$arm64ec = $false
$merged = $false
$linkVersion = [version]'0.0'
if (Test-Path "$bin\arm64\link.exe") {
    $linkBanner = (& "$bin\arm64\link.exe" 2>&1 | Select-Object -First 1) -as [string]
    Write-Output "link: $linkBanner"
    if ($linkBanner -match 'Version (\d+\.\d+)') { $linkVersion = [version]$Matches[1] }
} else {
    Write-Output "link: no ARM64 tools under $bin"
}

# Runs one tool; prints its result with Write-Host so that the function's
# only output is the boolean.
function Invoke-Tool([string]$Label, [string]$Exe, [string[]]$Arguments) {
    if (-not (Test-Path $Exe)) { Write-Host "${Label}: $Exe missing"; return $false }
    $out = & $Exe @Arguments 2>&1
    $ok = $LASTEXITCODE -eq 0
    Write-Host "${Label}: $(if ($ok) { 'ok' } else { "failed ($LASTEXITCODE)" })"
    if (-not $ok) { $out | ForEach-Object { Write-Host "    $_" } }
    return $ok
}

$work = Join-Path ([IO.Path]::GetTempPath()) "garim-toolchain-$PID"
New-Item -ItemType Directory -Force $work | Out-Null
Push-Location $work
try {
    Set-Content -Path 'empty.c' -Value ''
    # /Zl and /nodefaultlib: no library is needed, so no LIB path either.
    $arm64 = Invoke-Tool 'cl ARM64' "$bin\arm64\cl.exe" @('/nologo', '/c', '/Zl', 'empty.c', '/Foempty_arm64.obj')
    $arm64ec = Invoke-Tool 'cl /arm64EC' "$bin\arm64\cl.exe" @('/nologo', '/c', '/Zl', '/arm64EC', 'empty.c', '/Foempty_arm64ec.obj')
    if ($arm64 -and $arm64ec) {
        $merged = Invoke-Tool 'link /machine:arm64x' "$bin\arm64\link.exe" @('/nologo', '/dll', '/noentry', '/nodefaultlib', '/machine:arm64x', 'empty_arm64.obj', 'empty_arm64ec.obj', '/out:probe_arm64x.dll')
    }
} finally {
    Pop-Location
    Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
}
$recent = $linkVersion -ge [version]'14.41'
Write-Output "link 14.41 or later: $recent"
$arm64x = $merged -and $recent
$lines = @("arm64=$($arm64.ToString().ToLower())", "arm64x=$($arm64x.ToString().ToLower())")
$lines | ForEach-Object { Write-Output $_ }
if ($env:GITHUB_OUTPUT) { $lines | Add-Content -Path $env:GITHUB_OUTPUT }
exit 0
