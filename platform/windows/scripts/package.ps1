# SPDX-License-Identifier: GPL-3.0-or-later
#
# Stages Garim's Windows installation from files that already exist, checks
# it, and compiles the installer with Inno Setup. Builds nothing.
#
#   scripts/package.ps1 -Arch x64|arm64 -Version <x.y.z> -HostExe <garim-app.exe>
#       -OnnxRuntime <dir> -Filters <dir> -OutDir <dir> [-TestHooks] [-NoCompile]
#
# -OnnxRuntime is the directory scripts/fetch_onnxruntime.py extracts
# (onnxruntime.dll, LICENSE, ThirdPartyNotices.txt). -Filters holds the built
# garim-camera-x86.dll and the native one (garim-camera-x64.dll, or
# garim-camera-arm64x.dll for arm64). THIRD_PARTY_LICENSES.html must have been
# generated at the repository's root (cargo about) first.
#
# Steps, each a function below:
# 1. the list of what is installed, read from the repository and the inputs
#    (Get-StageList); a missing file is an error naming it;
# 2. the Microsoft C++ runtime DLLs, app-local, from the newest Visual
#    Studio's redistributable directory (Get-RuntimeFiles);
# 3. every DLL the host, onnxruntime.dll and the filters import is staged or
#    Windows' own, and the filters import no C++ runtime (Assert-Imports);
# 4. the runtime is not older than the toolset that linked onnxruntime.dll
#    (Assert-RuntimeNotOlder);
# 5. copy into <OutDir>\stage\Garim, write the list of installed files beside
#    the installer's name (<name>.files.txt), turn the fluent sentences into
#    <OutDir>\stage\messages.iss.inc, and compile installer\garim.iss with
#    ISCC.exe. -NoCompile stops before the compile.
#
# -TestHooks builds the test variant: its version ends in -test and its name
# in -setup-testhooks, so it can never be taken for a release. The defines
# passed to ISCC are printed, so a log shows which variant was compiled.
param(
    [ValidateSet('x64', 'arm64')][string]$Arch,
    [string]$Version,
    [string]$HostExe,
    [string]$OnnxRuntime,
    [string]$Filters,
    [string]$OutDir,
    [switch]$TestHooks,
    [switch]$NoCompile
)
$ErrorActionPreference = 'Stop'

# DLLs that are part of Windows and may be imported without being staged,
# plus the api-ms-win-* API sets by pattern. This is exactly the set
# measured with dumpbin on both Windows runners for the release host
# (direct and delay-loaded imports) and ONNX Runtime 1.31.0, and the
# filters are held to the same list. It is kept tight on purpose: it is
# also a tripwire, so that an import Garim must not have (networking,
# above all: no IP networking outside the updater) fails the build instead
# of slipping in. A new name is added only after someone has looked at
# what the import is for.
$WindowsDlls = @(
    # The host.
    'kernel32.dll', 'shell32.dll', 'ole32.dll', 'user32.dll', 'advapi32.dll', 'gdi32.dll',
    'msimg32.dll', 'uiautomationcore.dll', 'oleaut32.dll', 'combase.dll', 'wtsapi32.dll',
    'comctl32.dll', 'dwmapi.dll', 'bcryptprimitives.dll', 'opengl32.dll', 'imm32.dll',
    'uxtheme.dll', 'ntdll.dll',
    # The host's delay-loaded imports.
    'mfreadwrite.dll', 'mfplat.dll', 'mf.dll',
    # onnxruntime.dll, beyond the host's.
    'dbghelp.dll', 'setupapi.dll', 'dxgi.dll'
)

# The asset licences scripts/package_asset_licences.sh requires by name, so
# that a rename cannot empty the set silently. Kept equal to that script's
# list by a test.
$RequiredAssetLicences = @(
    'assets/fonts/pretendard/OFL.txt', 'assets/covers/emoji/LICENSE',
    'assets/covers/emoji/LICENSE-2.0.txt', 'assets/covers/health-mask/LICENSE',
    'assets/covers/health-mask/LICENSE-2.0.txt'
)

function New-StageEntry([string]$Source, [string]$Destination) {
    if (-not (Test-Path -LiteralPath $Source -PathType Leaf)) { throw "missing: $Source (for $Destination)" }
    return [pscustomobject]@{ Source = $Source; Destination = $Destination }
}

# Every file under $Root as (full path, path relative to $Root with
# backslashes). The base is the directory's own FullName, the same spelling
# its children's FullName starts with (a short 8.3 temporary path included).
function Get-RelativeFiles([string]$Root) {
    $full = (Get-Item -LiteralPath $Root -Force).FullName.TrimEnd('\', '/')
    foreach ($file in @(Get-ChildItem -LiteralPath $full -Recurse -File -Force)) {
        $relative = $file.FullName.Substring($full.Length).TrimStart('\', '/') -replace '/', '\'
        [pscustomobject]@{ FullName = $file.FullName; Relative = $relative; Attributes = $file.Attributes }
    }
}

# Step 1. What is installed, as (Source, Destination relative to the
# installation directory). Models are copied as release.yml copies them
# (all of models\ but cache\ and optional\, which are local downloads);
# licence texts lie under licenses\ at their repository paths, as in the
# macOS bundle's Resources/licenses. $InnoSetupLicence is empty when no
# installer is compiled (its notice travels with the Setup program only).
function Get-StageList([string]$Repository, [string]$Arch, [string]$HostExe, [string]$OnnxRuntimeDir,
    [string]$FiltersDir, [string]$InnoSetupLicence) {
    $native = if ($Arch -eq 'arm64') { 'garim-camera-arm64x.dll' } else { 'garim-camera-x64.dll' }
    $list = New-Object Collections.Generic.List[object]
    $list.Add((New-StageEntry $HostExe 'garim-app.exe'))
    $list.Add((New-StageEntry (Join-Path $OnnxRuntimeDir 'onnxruntime.dll') 'onnxruntime.dll'))
    $list.Add((New-StageEntry (Join-Path $FiltersDir 'garim-camera-x86.dll') 'filters\garim-camera-x86.dll'))
    $list.Add((New-StageEntry (Join-Path $FiltersDir $native) "filters\$native"))

    $models = Join-Path $Repository 'models'
    foreach ($file in @(Get-RelativeFiles $models)) {
        $top = ($file.Relative -split '\\')[0]
        if ($top -eq 'cache' -or $top -eq 'optional') { continue }
        $list.Add((New-StageEntry $file.FullName "models\$($file.Relative)"))
    }

    foreach ($name in 'LICENSE', 'THIRD_PARTY.md', 'THIRD_PARTY_LICENSES.html') {
        $list.Add((New-StageEntry (Join-Path $Repository $name) "licenses\$name"))
    }
    foreach ($entry in @(Get-AssetLicences $Repository)) { $list.Add($entry) }
    foreach ($model in @(Get-ChildItem -LiteralPath $models -Directory -Force)) {
        if ($model.Name -eq 'cache' -or $model.Name -eq 'optional') { continue }
        foreach ($name in 'LICENSE', 'NOTICE', 'MODEL_CARD.md') {
            $source = Join-Path $model.FullName $name
            if ($name -eq 'NOTICE' -and -not (Test-Path -LiteralPath $source)) { continue }
            $list.Add((New-StageEntry $source "licenses\models\$($model.Name)\$name"))
        }
    }
    foreach ($name in 'LICENSE', 'ThirdPartyNotices.txt') {
        $list.Add((New-StageEntry (Join-Path $OnnxRuntimeDir $name) "licenses\onnxruntime\$name"))
    }
    if ($InnoSetupLicence) { $list.Add((New-StageEntry $InnoSetupLicence 'licenses\inno-setup\license.txt')) }

    $seen = @{}
    foreach ($entry in $list) {
        $key = $entry.Destination.ToLowerInvariant()
        if ($seen.ContainsKey($key)) { throw "two files for $($entry.Destination)" }
        $seen[$key] = $true
    }
    return , $list.ToArray()
}

# The licence and notice files of the bundled assets, as
# scripts/package_asset_licences.sh selects them: every file under assets\
# named, ignoring case, LICEN[CS]E*, COPYING*, OFL* or NOTICE*, at
# licenses\<its repository path>. A link with such a name, or a required
# file that is missing, is an error.
function Get-AssetLicences([string]$Repository) {
    $found = @{}
    foreach ($file in @(Get-RelativeFiles (Join-Path $Repository 'assets'))) {
        $name = Split-Path -Leaf $file.Relative
        $isLicence = $name -like 'LICEN[CS]E*' -or $name -like 'COPYING*' -or $name -like 'OFL*' -or $name -like 'NOTICE*'
        if (-not $isLicence) { continue }
        if (($file.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
            throw "licence files must be regular files, not links: $($file.FullName)"
        }
        $found[("assets\$($file.Relative)").ToLowerInvariant()] = $true
        New-StageEntry $file.FullName "licenses\assets\$($file.Relative)"
    }
    foreach ($required in $RequiredAssetLicences) {
        if (-not $found.ContainsKey(($required -replace '/', '\').ToLowerInvariant())) {
            throw "missing: required licence file $required"
        }
    }
}

# The version and output name: the test variant's version ends in -test and
# its name in -setup-testhooks.
function Get-SetupNames([string]$Version, [string]$Arch, [bool]$TestHooks) {
    if ($Version -notmatch '^\d+\.\d+\.\d+$') { throw "version '$Version' is not of the form x.y.z" }
    if ($TestHooks) {
        $Version = "$Version-test"
        return [pscustomobject]@{ Version = $Version; OutputBaseName = "garim-$Version-windows-$Arch-setup-testhooks" }
    }
    return [pscustomobject]@{ Version = $Version; OutputBaseName = "garim-$Version-windows-$Arch-setup" }
}

# Garim Camera's CLSID from the lines of platform/windows/src/garim_transport.h,
# by the pattern register.ps1 uses, so there is no second copy to drift.
function Get-TransportClsid([string[]]$Lines) {
    foreach ($line in $Lines) {
        if ($line.TrimEnd("`r") -match '^#define GARIM_CAMERA_CLSID_TEXT L"(\{[0-9A-F-]{36}\})"$') { return $Matches[1] }
    }
    throw 'GARIM_CAMERA_CLSID_TEXT not found in the transport header'
}

# Step 3's rule for one binary: the imported DLLs that are neither staged
# beside the program nor Windows' own. A filter loads into other programs'
# processes, so for it nothing is "staged", and a C++ runtime import is
# refused (its runtime is linked statically).
function Get-ImportOffenders([string[]]$Imports, [string[]]$Staged, [bool]$IsFilter) {
    $stagedNames = @($Staged | ForEach-Object { $_.ToLowerInvariant() })
    $windows = @($WindowsDlls | ForEach-Object { $_.ToLowerInvariant() })
    $offenders = New-Object Collections.Generic.List[string]
    foreach ($import in $Imports) {
        $name = $import.Trim().ToLowerInvariant()
        if ($IsFilter) {
            if ($name -like 'vcruntime*' -or $name -like 'msvcp*' -or $name -like 'api-ms-win-crt-*') {
                $offenders.Add($import.Trim()); continue
            }
        } elseif ($stagedNames -contains $name) { continue }
        if ($windows -contains $name -or $name -like 'api-ms-win-*') { continue }
        $offenders.Add($import.Trim())
    }
    return , $offenders.ToArray()
}

# Step 4's rule: the runtime files whose file version's major.minor is below
# the linker version that built onnxruntime.dll. $RuntimeVersions maps a
# file name to its file version (a.b.c.d).
function Get-OlderRuntimeFiles($RuntimeVersions, [int]$LinkerMajor, [int]$LinkerMinor) {
    $older = New-Object Collections.Generic.List[string]
    foreach ($name in @($RuntimeVersions.Keys)) {
        $parts = ([string]$RuntimeVersions[$name]) -split '\.'
        $major = [int]$parts[0]
        $minor = [int]$parts[1]
        if ($major -lt $LinkerMajor -or ($major -eq $LinkerMajor -and $minor -lt $LinkerMinor)) {
            $older.Add("$name $($RuntimeVersions[$name]) is older than the linker $LinkerMajor.$LinkerMinor that built onnxruntime.dll (major.minor compared only)")
        }
    }
    return , $older.ToArray()
}

# The linker version in a PE file's optional header (bytes 2 and 3).
function Get-PeLinkerVersion([string]$Path) {
    $stream = [IO.File]::OpenRead($Path)
    try {
        $reader = New-Object IO.BinaryReader($stream)
        $stream.Position = 0x3C
        $stream.Position = $reader.ReadInt32() + 24 + 2
        return [pscustomobject]@{ Major = [int]$reader.ReadByte(); Minor = [int]$reader.ReadByte() }
    } finally {
        $stream.Dispose()
    }
}

function Get-VsWhere {
    $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
    if (-not (Test-Path -LiteralPath $vswhere)) { throw "vswhere not found at ${vswhere}; is Visual Studio installed?" }
    return $vswhere
}

# Step 2. The C++ runtime DLLs of the newest Visual Studio's newest
# redistributable, as (Source, Destination, Version).
function Get-RuntimeFiles([string]$Arch) {
    $vsPath = @(& (Get-VsWhere) -latest -products * -property installationPath)[0]
    if (-not $vsPath) { throw 'vswhere found no Visual Studio installation' }
    $redist = Join-Path $vsPath 'VC\Redist\MSVC'
    $newest = @(Get-ChildItem -LiteralPath $redist -Directory | Where-Object { $_.Name -match '^\d+\.\d+\.\d+$' } |
            Sort-Object { [version]$_.Name } -Descending)[0]
    if (-not $newest) { throw "no versioned redistributable directory under $redist" }
    $crt = @(Get-ChildItem -LiteralPath (Join-Path $newest.FullName $Arch) -Directory -Filter 'Microsoft.VC14*.CRT')[0]
    if (-not $crt) { throw "no Microsoft.VC14*.CRT directory under $($newest.FullName)\$Arch" }
    $names = @('vcruntime140.dll', 'msvcp140.dll', 'msvcp140_1.dll')
    if ($Arch -eq 'x64') { $names += 'vcruntime140_1.dll' }
    Write-Host "runtime: $($crt.FullName)"
    foreach ($name in $names) {
        $entry = New-StageEntry (Join-Path $crt.FullName $name) $name
        $info = (Get-Item -LiteralPath $entry.Source).VersionInfo
        $fileVersion = "$($info.FileMajorPart).$($info.FileMinorPart).$($info.FileBuildPart).$($info.FilePrivatePart)"
        Write-Host "runtime: $name $fileVersion"
        [pscustomobject]@{ Source = $entry.Source; Destination = $name; Version = $fileVersion }
    }
}

# The DLL names a binary imports, directly or delay-loaded, by dumpbin.
function Get-Imports([string]$Dumpbin, [string]$Path) {
    $output = & $Dumpbin /nologo /dependents $Path
    if ($LASTEXITCODE -ne 0) { throw "dumpbin failed ($LASTEXITCODE) on $Path" }
    return , @($output | Where-Object { $_ -match '^\s+\S+\.dll\s*$' } | ForEach-Object { $_.Trim() })
}

# Any dumpbin.exe of the newest Visual Studio: every host and target
# directory's copy reads every image, and which ones exist differs by runner
# image (the ARM runner had only Hostx86\x86 when it was looked at). The
# first by an ordinal sort is taken, so the choice is the same on every run.
function Find-Dumpbin {
    [string[]]$found = @(& (Get-VsWhere) -latest -products * -find 'VC\Tools\MSVC\**\dumpbin.exe')
    if ($found.Count -eq 0) { throw 'no dumpbin.exe under the newest Visual Studio''s VC\Tools\MSVC' }
    [Array]::Sort($found, [StringComparer]::OrdinalIgnoreCase)
    Write-Host "dumpbin: $($found[0])"
    return $found[0]
}

# Step 3.
function Assert-Imports($StageList, $RuntimeFiles) {
    $dumpbin = Find-Dumpbin
    $besideHost = @($StageList | Where-Object { $_.Destination -notmatch '\\' -and $_.Destination -like '*.dll' } |
            ForEach-Object { $_.Destination }) + @($RuntimeFiles | ForEach-Object { $_.Destination })
    $failed = @()
    foreach ($entry in @($StageList | Where-Object { $_.Destination -eq 'garim-app.exe' -or $_.Destination -like '*.dll' })) {
        $imports = Get-Imports $dumpbin $entry.Source
        $offenders = Get-ImportOffenders $imports $besideHost ($entry.Destination -like 'filters\*')
        Write-Output "imports of $($entry.Destination): $($imports -join ', ')"
        if ($offenders.Count -gt 0) { $failed += "$($entry.Destination) imports $($offenders -join ', ')" }
    }
    if ($failed.Count -gt 0) { throw "imports outside the installation and Windows: $($failed -join '; ')" }
}

# Step 4.
function Assert-RuntimeNotOlder([string]$OnnxRuntimeDll, $RuntimeFiles) {
    $linker = Get-PeLinkerVersion $OnnxRuntimeDll
    $versions = @{}
    foreach ($file in $RuntimeFiles) { $versions[$file.Destination] = $file.Version }
    $older = Get-OlderRuntimeFiles $versions $linker.Major $linker.Minor
    if ($older.Count -gt 0) { throw ($older -join '; ') }
    Write-Output "runtime: not older than linker $($linker.Major).$($linker.Minor) of onnxruntime.dll (major.minor compared only)"
}

# Step 5's copy. The stage directory must not exist yet: nothing is removed.
function Copy-Stage([string]$StageDir, $StageList, $RuntimeFiles) {
    if (Test-Path -LiteralPath $StageDir) { throw "$StageDir exists; remove it or choose another -OutDir" }
    foreach ($entry in @($StageList) + @($RuntimeFiles)) {
        $target = Join-Path $StageDir $entry.Destination
        New-Item -ItemType Directory -Force -Path (Split-Path -Parent $target) | Out-Null
        Copy-Item -LiteralPath $entry.Source -Destination $target
    }
    $record = @('The Microsoft C++ runtime installed beside garim-app.exe, as copied when this installer was built:')
    $record += @($RuntimeFiles | ForEach-Object { "$($_.Destination) $($_.Version) from $($_.Source)" })
    [IO.File]::WriteAllText((Join-Path $StageDir 'licenses\RUNTIME.txt'), (($record -join "`r`n") + "`r`n"),
        (New-Object Text.UTF8Encoding($false)))
}

function Find-Iscc {
    $candidate = Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 6\ISCC.exe'
    if (Test-Path -LiteralPath $candidate) { return $candidate }
    $onPath = Get-Command ISCC.exe -ErrorAction SilentlyContinue
    if ($onPath) { return $onPath.Source }
    throw "ISCC.exe not found under $candidate or on PATH; install Inno Setup 6, or pass -NoCompile"
}

function Invoke-Package {
    if (-not $Arch -or -not $Version -or -not $HostExe -or -not $OnnxRuntime -or -not $Filters -or -not $OutDir) {
        throw 'usage: package.ps1 -Arch x64|arm64 -Version <x.y.z> -HostExe <file> -OnnxRuntime <dir> -Filters <dir> -OutDir <dir> [-TestHooks] [-NoCompile]'
    }
    $repository = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..\..'))
    $iss = Join-Path $repository 'platform\windows\installer\garim.iss'
    if (-not $NoCompile -and -not (Test-Path -LiteralPath $iss)) {
        throw "the installer script $iss does not exist; pass -NoCompile to stage without compiling"
    }
    $names = Get-SetupNames $Version $Arch $TestHooks.IsPresent
    $header = Join-Path $repository 'platform\windows\src\garim_transport.h'
    $clsid = Get-TransportClsid ([IO.File]::ReadAllLines($header))
    $iscc = $null
    $innoLicence = ''
    if (-not $NoCompile) {
        $iscc = Find-Iscc
        $innoLicence = Join-Path (Split-Path -Parent $iscc) 'license.txt'
        Write-Output "ISCC: $iscc ($((Get-Item -LiteralPath $iscc).VersionInfo.FileVersion))"
    }

    $stageList = Get-StageList $repository $Arch $HostExe $OnnxRuntime $Filters $innoLicence
    $runtimeFiles = @(Get-RuntimeFiles $Arch)
    Assert-Imports $stageList $runtimeFiles
    Assert-RuntimeNotOlder (Join-Path $OnnxRuntime 'onnxruntime.dll') $runtimeFiles

    New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
    $out = [IO.Path]::GetFullPath($OutDir)
    $stage = Join-Path (Join-Path $out 'stage') 'Garim'
    Copy-Stage $stage $stageList $runtimeFiles
    $installed = @(Get-RelativeFiles $stage | ForEach-Object { $_.Relative } | Sort-Object)
    $manifest = Join-Path $out "$($names.OutputBaseName).files.txt"
    [IO.File]::WriteAllText($manifest, (($installed -join "`r`n") + "`r`n"), (New-Object Text.UTF8Encoding($false)))
    Write-Output "staged $($installed.Count) files in $stage; list in $manifest"

    $messages = Join-Path (Join-Path $out 'stage') 'messages.iss.inc'
    & (Join-Path $PSScriptRoot 'installer_messages.ps1') -I18nDir (Join-Path $repository 'i18n') -Out $messages
    if ($NoCompile) { return }

    $defines = @("/DAppVersion=$($names.Version)", "/DArch=$Arch", "/DStageDir=$stage", "/DClsid=$clsid",
        "/DMessagesFile=$messages")
    if ($TestHooks) { $defines += '/DTestHooks=1' }
    Write-Output "ISCC defines: $($defines -join ' ')"
    & $iscc @defines "/O$out" "/F$($names.OutputBaseName)" $iss
    if ($LASTEXITCODE -ne 0) { throw "ISCC failed ($LASTEXITCODE)" }
    $setup = Join-Path $out "$($names.OutputBaseName).exe"
    $hash = (Get-FileHash -LiteralPath $setup -Algorithm SHA256).Hash
    Write-Output "installer: $setup, $((Get-Item -LiteralPath $setup).Length) bytes, SHA-256 $hash"
}

# Dot-sourced (by the tests): define the functions only.
if ($MyInvocation.InvocationName -eq '.') { return }
Invoke-Package
