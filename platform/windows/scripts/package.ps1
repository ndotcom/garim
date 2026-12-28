# SPDX-License-Identifier: GPL-3.0-or-later
#
# Stages Garim's Windows installation from files that already exist, checks
# it, and compiles the installer with Inno Setup. Builds nothing.
#
#   scripts/package.ps1 -Arch x64|arm64 -Version <x.y.z> -HostExe <garim-app.exe>
#       -OnnxRuntime <dir> -Filters <dir> -OutDir <dir> -SourceUrl <https://...>
#       [-TestHooks [-ReplaceNative <file>]] [-NoCompile]
#
# -OnnxRuntime is the directory scripts/fetch_onnxruntime.py extracts
# (onnxruntime.dll, LICENSE, ThirdPartyNotices.txt). -Filters holds the built
# garim-camera-x86.dll and the native one (garim-camera-x64.dll, or
# garim-camera-arm64x.dll for arm64). THIRD_PARTY_LICENSES.html must have been
# generated at the repository's root (cargo about) first. -SourceUrl is the
# public repository whose tag v<version> holds this version's source; it is
# written to licenses\SOURCE.txt (GPL-3.0 section 6) and has no default,
# because the repository states its address nowhere a script could read.
# Relative paths are taken from PowerShell's current location.
#
# Steps, each a function below:
# 1. the list of what is installed, read from the repository and the inputs
#    (Get-StageList); a missing file is an error naming it;
# 2. the repository's scripts\check_no_vc_runtime.ps1 (PowerShell 7) proves
#    that the host imports no Visual C++ runtime, with onnxruntime.dll as the
#    control that does (Assert-HostRuntimeStatic); the host's,
#    onnxruntime.dll's and the filters' static and delay-loaded imports are
#    staged beside the host or on a list of Windows' own; only
#    onnxruntime.dll may import the Microsoft C++ runtime, which is not
#    staged: the installer requires it to be installed; no filter imports a
#    function that starts a process (Assert-Imports);
# 3. the runtime version the installer requires: the linker version of
#    onnxruntime.dll (Get-RuntimeMin), passed to ISCC as RuntimeMinMajor and
#    RuntimeMinMinor; a version that is not 14.40 or later stops packaging;
# 4. turn the fluent sentences and the installed Inno Setup's language files
#    into <OutDir>\stage\messages.iss.inc (installer_messages.ps1; with
#    -NoCompile, which needs no Inno Setup, the sentences are only checked
#    and no include is written); copy into <OutDir>\stage\Garim; write the
#    list of installed files beside the installer's name (<name>.files.txt);
#    compile installer\garim.iss with ISCC.exe. -NoCompile stops before the
#    compile.
#
# -TestHooks builds the test variant: its version ends in -test and its name
# in -setup-testhooks, so it can never be taken for a release. The defines
# passed to ISCC are printed, so a log shows which variant was compiled.
# -ReplaceNative, allowed only with -TestHooks, puts the given file in the
# stage in place of the native filter after every check has run: the
# installer's tests use it to make registration fail.
param(
    [ValidateSet('x64', 'arm64')][string]$Arch,
    [string]$Version,
    [string]$HostExe,
    [string]$OnnxRuntime,
    [string]$Filters,
    [string]$OutDir,
    [string]$SourceUrl,
    [switch]$TestHooks,
    [string]$ReplaceNative,
    [switch]$NoCompile
)
$ErrorActionPreference = 'Stop'

# Modules that are part of Windows and may be imported without being
# staged: exactly the set measured with dumpbin on both Windows runners for
# the release host (static and delay-loaded imports) and ONNX Runtime
# 1.31.0, API sets by name; the filters are held to the same list. Kept
# tight on purpose, as a tripwire: an import Garim should not have fails the
# build instead of slipping in. For networking it catches any import by
# onnxruntime.dll or a filter, and by the host any beyond the three of
# $HostNetworkDlls below. That no code outside the updater uses the network
# is checked, as far as a lint and a text test reach, by clippy.toml's
# disallowed std::net socket types and the ureq calls that build an agent
# or make a GET request, and by garim-core's source-text tests that no file
# of garim-app but the update check's fetch names its HTTP client or TLS
# and that no workspace member's manifest but garim-app's names the
# updater's crates (the fuzz crate may name minisign-verify) (ADR-0026); a
# name lookup through ToSocketAddrs, another client crate or a direct
# Winsock call is left to review and to the ADR a new dependency needs.
# It sees static and delay-loaded imports only; a
# library loaded at run time or reached through COM is not seen, so this is
# not the guarantee, which stays with the workspace's lint and dependency
# checks. A new name is added only after someone has looked at what the
# import is for. The api-ms-win-crt-* entries were measured for
# onnxruntime.dll and for a host that linked the C runtime dynamically; a
# host linked with the static runtime should use none of them. Assert-Imports
# prints which names of this list each binary used, so the list can be
# narrowed from a real run's output.
$WindowsDlls = @(
    # The host.
    'kernel32.dll', 'shell32.dll', 'ole32.dll', 'user32.dll', 'advapi32.dll', 'gdi32.dll',
    'msimg32.dll', 'uiautomationcore.dll', 'oleaut32.dll', 'combase.dll', 'wtsapi32.dll',
    'comctl32.dll', 'dwmapi.dll', 'bcryptprimitives.dll', 'opengl32.dll', 'imm32.dll',
    'uxtheme.dll', 'ntdll.dll',
    # The host's delay-loaded imports.
    'mfreadwrite.dll', 'mfplat.dll', 'mf.dll',
    # onnxruntime.dll, beyond the host's.
    'dbghelp.dll', 'setupapi.dll', 'dxgi.dll',
    # API sets.
    'api-ms-win-core-synch-l1-2-0.dll', 'api-ms-win-core-path-l1-1-0.dll',
    'api-ms-win-crt-math-l1-1-0.dll', 'api-ms-win-crt-string-l1-1-0.dll',
    'api-ms-win-crt-runtime-l1-1-0.dll', 'api-ms-win-crt-stdio-l1-1-0.dll',
    'api-ms-win-crt-locale-l1-1-0.dll', 'api-ms-win-crt-heap-l1-1-0.dll',
    'api-ms-win-crt-convert-l1-1-0.dll', 'api-ms-win-crt-time-l1-1-0.dll',
    'api-ms-win-crt-filesystem-l1-1-0.dll'
)

# Windows modules the host alone may import, for the update check
# (ADR-0026), whose HTTP client and TLS the host links: crypt32.dll for the
# platform certificate verifier, bcrypt.dll for ring's randomness and
# ws2_32.dll for the standard library's TCP: exactly what dumpbin reported
# for the host on both Windows runners (x64 and Arm64) in the first build
# that linked the updater. Neither onnxruntime.dll nor a filter may import
# them. This does not weaken the DLL search: those of them that are not
# known DLLs are resolved like the names above that are not, from an
# install directory only administrators write.
$HostNetworkDlls = @('crypt32.dll', 'bcrypt.dll', 'ws2_32.dll')

# The installed Microsoft C++ runtime: the only runtime files onnxruntime.dll
# may import (it is built against the shared runtime). No runtime file is
# staged; the installer requires this runtime to be present. The host and
# the filters link the C runtime statically and import none of it.
$InstalledRuntimeDlls = @('vcruntime140.dll', 'vcruntime140_1.dll', 'msvcp140.dll', 'msvcp140_1.dll')

# The asset licences scripts/package_asset_licences.sh requires by name, so
# that a rename cannot empty the set silently. Kept equal to that script's
# list by a test.
$RequiredAssetLicences = @(
    'assets/fonts/pretendard/OFL.txt', 'assets/covers/emoji/LICENSE',
    'assets/covers/emoji/LICENSE-2.0.txt', 'assets/covers/health-mask/LICENSE',
    'assets/covers/health-mask/LICENSE-2.0.txt', 'assets/icons/LICENSE'
)

# The LGPL-2.1 text for the three functions the filter adapts from
# libdshowcapture (THIRD_PARTY.md), upstream's COPYING byte for byte: where
# it lies in the repository, where it is installed, and its SHA-256. The
# two source files name the repository path; a test holds all of it.
$LgplText = 'platform/windows/LICENSES/LGPL-2.1-or-later.txt'
$LgplTextInstalled = 'licenses\LGPL-2.1-or-later.txt'
$LgplTextSha256 = 'dc626520dcd53a22f727af3ee42c770e56c97a64fe3adb063799d8ab032fe551'

# The LGPL-3.0 text, of the version under which Garim takes that adapted
# code (as "any later version" allows): gnulib's doc/COPYING.LESSERv3, the
# FSF's text byte for byte. Where it lies, where it is installed, and its
# SHA-256; the two source files name the repository path; a test holds all
# of it.
$Lgpl3Text = 'platform/windows/LICENSES/LGPL-3.0-or-later.txt'
$Lgpl3TextInstalled = 'licenses\LGPL-3.0-or-later.txt'
$Lgpl3TextSha256 = 'e3a994d82e644b03a792a930f574002658412f62407f5fee083f2555c5f23118'

$Utf8NoBom = New-Object Text.UTF8Encoding($false)

# A file's lines, the same whether it was checked out with LF or CRLF.
function Read-TextLines([string]$Path) {
    return , @([IO.File]::ReadAllText($Path, $Utf8NoBom) -split '\r?\n')
}

# Garim's version: `version` in the [workspace.package] table of the
# repository's Cargo.toml ($CargoToml). The scripts' one reader; the build
# reads it with cmake\version.cmake, and the tests hold the two to the
# same value.
function Get-WorkspaceVersion([string]$CargoToml) {
    $inPackage = $false
    foreach ($line in [IO.File]::ReadAllLines($CargoToml)) {
        if ($line -cmatch '^\[') { $inPackage = $line.Trim() -ceq '[workspace.package]'; continue }
        if ($inPackage -and $line -cmatch '^version\s*=\s*"([^"]+)"') { return $Matches[1] }
    }
    throw "no version in [workspace.package] of $CargoToml"
}

# A path as given on the command line, made absolute against PowerShell's
# current location (which [IO.File] does not follow), so that cmdlets and
# .NET calls mean the same file.
function Resolve-ArgumentPath([string]$Path) {
    return $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Path)
}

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

# The [[model]] entries of models/MANIFEST.toml's lines, as (Name, File).
# Only `name` and `file` are read, each a one-line `key = "value"`; both are
# single path components.
function Read-ModelManifest([string[]]$Lines) {
    $models = New-Object Collections.Generic.List[object]
    $current = $null
    for ($i = 0; $i -lt $Lines.Count; $i++) {
        $line = $Lines[$i].Trim()
        if ($line -eq '[[model]]') {
            $current = [pscustomobject]@{ Name = $null; File = $null; Line = $i + 1 }
            $models.Add($current)
        } elseif ($line.StartsWith('[')) {
            $current = $null
        } elseif ($null -ne $current -and $line -cmatch '^(name|file)\s*=\s*"([^"]*)"$') {
            # Both groups are taken before the next -match replaces $Matches.
            $key = $Matches[1]
            $value = $Matches[2]
            if ($value -notmatch '^[A-Za-z0-9_.-]+$' -or $value -eq '.' -or $value -eq '..') {
                throw "MANIFEST.toml:$($i + 1): '$value' is not a plain file or directory name"
            }
            if ($key -eq 'name') { $current.Name = $value } else { $current.File = $value }
        }
    }
    foreach ($model in $models) {
        if (-not $model.Name -or -not $model.File) { throw "MANIFEST.toml:$($model.Line): a [[model]] without name or file" }
    }
    return , $models.ToArray()
}

# The file name of the filter native processes load on $Arch: the Arm64X
# image on arm64, which also serves emulated x64 processes.
function Get-NativeFilterName([string]$Arch) {
    if ($Arch -eq 'arm64') { return 'garim-camera-arm64x.dll' }
    return 'garim-camera-x64.dll'
}

# Step 1. What is installed, as (Source, Destination relative to the
# installation directory). Of models\ only what MANIFEST.toml names is
# installed: the manifest, each model's file, LICENSE, NOTICE (if any) and
# MODEL_CARD.md. Licence texts lie under licenses\: the root's LICENSE,
# THIRD_PARTY.md and THIRD_PARTY_LICENSES.html, the assets' and the models'
# at their repository paths, as in the macOS bundle's Resources/licenses;
# the LGPL texts, ONNX Runtime's and Inno Setup's at the places named below.
# $InnoSetupLicence is empty when no installer is compiled (its notice
# travels with the Setup program only).
function Get-StageList([string]$Repository, [string]$Arch, [string]$HostExe, [string]$OnnxRuntimeDir,
    [string]$FiltersDir, [string]$InnoSetupLicence) {
    $native = Get-NativeFilterName $Arch
    $list = New-Object Collections.Generic.List[object]
    $list.Add((New-StageEntry $HostExe 'garim-app.exe'))
    $list.Add((New-StageEntry (Join-Path $OnnxRuntimeDir 'onnxruntime.dll') 'onnxruntime.dll'))
    $list.Add((New-StageEntry (Join-Path $FiltersDir 'garim-camera-x86.dll') 'filters\garim-camera-x86.dll'))
    $list.Add((New-StageEntry (Join-Path $FiltersDir $native) "filters\$native"))

    $models = Join-Path $Repository 'models'
    $manifest = Join-Path $models 'MANIFEST.toml'
    $list.Add((New-StageEntry $manifest 'models\MANIFEST.toml'))
    # Assigned first: the function returns its array as one object, which
    # @(...) would wrap into a one-element array.
    $entries = Read-ModelManifest (Read-TextLines $manifest)
    foreach ($model in $entries) {
        $directory = Join-Path $models $model.Name
        $list.Add((New-StageEntry (Join-Path $directory $model.File) "models\$($model.Name)\$($model.File)"))
        foreach ($name in 'LICENSE', 'NOTICE', 'MODEL_CARD.md') {
            $source = Join-Path $directory $name
            if ($name -eq 'NOTICE' -and -not (Test-Path -LiteralPath $source)) { continue }
            $list.Add((New-StageEntry $source "models\$($model.Name)\$name"))
            $list.Add((New-StageEntry $source "licenses\models\$($model.Name)\$name"))
        }
    }

    foreach ($name in 'LICENSE', 'THIRD_PARTY.md', 'THIRD_PARTY_LICENSES.html') {
        $list.Add((New-StageEntry (Join-Path $Repository $name) "licenses\$name"))
    }
    $list.Add((New-StageEntry (Join-Path $Repository $LgplText) $LgplTextInstalled))
    $list.Add((New-StageEntry (Join-Path $Repository $Lgpl3Text) $Lgpl3TextInstalled))
    foreach ($entry in @(Get-AssetLicences $Repository)) { $list.Add($entry) }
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

# The version, the source tag and the output name: the test variant's
# version ends in -test and its name in -setup-testhooks; its tag is the
# release tag of the version it was built from.
function Get-SetupNames([string]$Version, [string]$Arch, [bool]$TestHooks) {
    if ($Version -notmatch '^\d+\.\d+\.\d+$') { throw "version '$Version' is not of the form x.y.z" }
    if ($TestHooks) {
        return [pscustomobject]@{ Version = "$Version-test"; Tag = "v$Version"
            OutputBaseName = "garim-$Version-test-windows-$Arch-setup-testhooks" }
    }
    return [pscustomobject]@{ Version = $Version; Tag = "v$Version"; OutputBaseName = "garim-$Version-windows-$Arch-setup" }
}

# The text of licenses\SOURCE.txt: where the Corresponding Source of this
# version is (GPL-3.0 section 6). Its first line is exactly
# `<repository URL> <tag>`, the same form on every system; a test build
# names the tag of the version it was built from and says on a second
# line that it is a test build.
function Get-SourceNotice([string]$SourceUrl, [string]$Tag, [bool]$TestHooks) {
    $text = "$SourceUrl $Tag`r`n"
    if ($TestHooks) { $text += "This is a test build of Garim, not a release.`r`n" }
    return $text
}

# Garim Camera's CLSID from the lines of platform/windows/src/garim_transport.h,
# by the pattern register.ps1 uses. installer\garim.iss holds a copy, which
# the tests hold equal to the header's text with this reader.
function Get-TransportClsid([string[]]$Lines) {
    foreach ($line in $Lines) {
        if ($line.TrimEnd("`r") -match '^#define GARIM_CAMERA_CLSID_TEXT L"(\{[0-9A-F-]{36}\})"$') { return $Matches[1] }
    }
    throw 'GARIM_CAMERA_CLSID_TEXT not found in the transport header'
}

# The module names in the text of `dumpbin /dependents`: the indented
# one-token lines of the blocks "Image has the following dependencies:" and
# "Image has the following delay load dependencies:", each ending at the
# blank line after its names (or at "Summary"). Every extension counts
# (winspool.drv, an .exe).
function Get-DependentNames([string[]]$Lines) {
    $names = New-Object Collections.Generic.List[string]
    $inBlock = $false
    $started = $false
    foreach ($raw in $Lines) {
        $line = $raw.TrimEnd("`r")
        $trimmed = $line.Trim()
        if ($trimmed -eq 'Image has the following dependencies:' -or
            $trimmed -eq 'Image has the following delay load dependencies:') {
            $inBlock = $true; $started = $false; continue
        }
        if (-not $inBlock) { continue }
        if ($trimmed -eq '') {
            if ($started) { $inBlock = $false }
            continue
        }
        if ($trimmed -eq 'Summary' -or $line -notmatch '^\s+(\S+)$') { $inBlock = $false; continue }
        $names.Add($Matches[1])
        $started = $true
    }
    return , $names.ToArray()
}

# The functions $Lines (the output of `dumpbin /imports`) lists, as
# "<dll>!<function>": the DLL's name lower-cased, the function's as written,
# "#<n>" for one imported by ordinal. A module starts on a line indented by
# four spaces that holds only its name, after "Section contains the
# following imports:" or "... delay load imports:". Its header rows (the
# tables, the time stamp, the forwarder index; in a delay-load section also
# Characteristics and the HMODULE address) run to the first blank line and
# are skipped; then each line up to the next blank line is one function,
# named by its last field ("<hint> <name>", "<address> <hint> <name>", or
# "Ordinal <n>"), unless it is a module's line, which starts the next
# module (two modules with no blank line between them). "Summary" ends the
# listing. The names are written to the pipeline one by one: callers take
# them with @(...). No image of Garim's delay-loads a module today, so the
# delay-load section's layout is held by the test's listing alone.
function Get-ImportedFunctionNames([string[]]$Lines) {
    $names = New-Object Collections.Generic.List[string]
    $state = 'outside'
    $module = ''
    foreach ($raw in @($Lines)) {
        $line = ([string]$raw).TrimEnd("`r")
        $trimmed = $line.Trim()
        if ($trimmed -eq 'Summary') { break }
        if ($trimmed -eq 'Section contains the following imports:' -or
            $trimmed -eq 'Section contains the following delay load imports:') {
            $state = 'between'; continue
        }
        $isModule = $line -match '^\s{4}(\S+\.(dll|drv|exe))$'
        if (($state -eq 'between' -or $state -eq 'names') -and $isModule) {
            $module = $Matches[1].ToLowerInvariant(); $state = 'header'
        } elseif ($state -eq 'header') {
            if ($trimmed -eq '') { $state = 'names' }
        } elseif ($state -eq 'names') {
            if ($trimmed -eq '') { $state = 'between'; continue }
            $fields = @($trimmed -split '\s+')
            if ($fields.Count -ge 2 -and $fields[-2] -ceq 'Ordinal') { $names.Add("$module!#$($fields[-1])") }
            else { $names.Add("$module!$($fields[-1])") }
        }
    }
    return $names.ToArray()
}

# The functions a binary imports, statically or delay-loaded, as
# Get-ImportedFunctionNames gives them, one by one on the pipeline.
function Get-ImportedFunctions([string]$Dumpbin, [string]$Path) {
    $output = @(& $Dumpbin /nologo /imports $Path)
    if ($LASTEXITCODE -ne 0) { throw "dumpbin /imports failed ($LASTEXITCODE) on $Path" }
    return Get-ImportedFunctionNames ([string[]]$output)
}

# The names among $Names ("<dll>!<function>") whose function starts a
# process: one beginning with CreateProcess or ShellExecute, WinExec, or
# one beginning with ntdll's lower-level NtCreateProcess, ZwCreateProcess,
# NtCreateUserProcess, ZwCreateUserProcess or RtlCreateUserProcess (so
# their Ex forms too), whatever the module (an API set can carry
# CreateProcessW), compared case-sensitively. One by one on the pipeline.
function Get-ProcessStartImports([string[]]$Names) {
    $prefixes = @('CreateProcess', 'ShellExecute', 'NtCreateProcess', 'ZwCreateProcess',
        'NtCreateUserProcess', 'ZwCreateUserProcess', 'RtlCreateUserProcess')
    foreach ($name in @($Names | Where-Object { $_ })) {
        $function = $name.Substring($name.IndexOf('!') + 1)
        $starts = $function -ceq 'WinExec'
        foreach ($prefix in $prefixes) {
            if ($function.StartsWith($prefix, [StringComparison]::Ordinal)) { $starts = $true }
        }
        if ($starts) { $name }
    }
}

# What is wrong with a filter's imported functions, one line each on the
# pipeline: nothing listed or no kernel32.dll function (a reader that sees
# nothing must not pass), or a function that starts a process
# (Get-ProcessStartImports). The filter does not start the host
# (src/host_start.h says why); the step that would is compiled into the
# same library and only an unreferenced function keeps its import out. So
# this rests on the linker dropping unreferenced functions: the filter's
# link says /OPT:REF (CMakeLists.txt), which takes effect in a Release
# build (/O2 gives /Gy), the one built, checked and packaged; a Debug
# filter keeps the step's code and fails this rule.
function Get-FilterImportProblems([string[]]$Names) {
    $all = @($Names | Where-Object { $_ })
    if ($all.Count -eq 0) { 'no imported function listed' }
    elseif (-not @($all | Where-Object { $_.StartsWith('kernel32.dll!', [StringComparison]::Ordinal) })) {
        'no kernel32.dll function listed'
    }
    foreach ($name in @(Get-ProcessStartImports $all)) { "$name starts a process" }
}

# The names a program finds beside the host: the stage list's top-level
# DLLs. Never filters\*: those are loaded into other programs' processes,
# not the host's.
function Get-NamesBesideHost($StageList) {
    $names = @($StageList | Where-Object { $_.Destination -notmatch '\\' -and $_.Destination -like '*.dll' } |
            ForEach-Object { $_.Destination })
    return , $names
}

# Which rule an installed binary's imports follow: 'host' for garim-app.exe,
# 'onnxruntime' for onnxruntime.dll, 'filter' for filters\*.
function Get-ImportRule([string]$Destination) {
    if ($Destination -eq 'garim-app.exe') { return 'host' }
    if ($Destination -eq 'onnxruntime.dll') { return 'onnxruntime' }
    if ($Destination -like 'filters\*') { return 'filter' }
    throw "no import rule for $Destination"
}

# Step 2's rule for one binary: the imported modules that are neither
# staged beside the program nor on the list of Windows' own, by $Rule:
# - 'host': the names of $HostNetworkDlls are allowed too; a runtime DLL
#   is neither staged nor on the list, so it is an offender like any other
#   name (why the host must not import one is
#   scripts\check_no_vc_runtime.ps1's check, run before this);
# - 'onnxruntime': the installed Microsoft C++ runtime's four DLLs are
#   allowed, and no other runtime name;
# - 'filter': loaded into other programs' processes, so nothing is
#   "staged" for it, and no C++ runtime or api-ms-win-crt-* (its runtime is
#   linked statically).
function Get-ImportOffenders([string[]]$Imports, [string[]]$Staged, [string]$Rule) {
    if ($Rule -ne 'host' -and $Rule -ne 'onnxruntime' -and $Rule -ne 'filter') { throw "unknown import rule '$Rule'" }
    $stagedNames = @($Staged | ForEach-Object { $_.ToLowerInvariant() })
    $windows = @($WindowsDlls | ForEach-Object { $_.ToLowerInvariant() })
    $offenders = New-Object Collections.Generic.List[string]
    foreach ($import in $Imports) {
        $shown = $import.Trim()
        $name = $shown.ToLowerInvariant()
        $isRuntime = $name -like 'vcruntime*' -or $name -like 'msvcp*'
        if ($Rule -eq 'filter') {
            if ($isRuntime -or $name -like 'api-ms-win-crt-*') { $offenders.Add($shown); continue }
        } elseif ($Rule -eq 'onnxruntime' -and $isRuntime) {
            if ($InstalledRuntimeDlls -contains $name) { continue }
            $offenders.Add($shown); continue
        } elseif ($stagedNames -contains $name) { continue }
        if ($windows -contains $name) { continue }
        if ($Rule -eq 'host' -and $HostNetworkDlls -contains $name) { continue }
        $offenders.Add($shown)
    }
    return , $offenders.ToArray()
}

# The linker version in a PE file's optional header (its bytes 2 and 3),
# after checking the MZ and PE signatures.
function Get-PeLinkerVersion([string]$Path) {
    $bytes = [IO.File]::ReadAllBytes($Path)
    if ($bytes.Length -lt 0x40 -or $bytes[0] -ne 0x4D -or $bytes[1] -ne 0x5A) { throw "$Path is not a PE file (no MZ header)" }
    $peOffset = [BitConverter]::ToInt32($bytes, 0x3C)
    $linkerOffset = $peOffset + 4 + 20 + 2
    if ($peOffset -lt 0x40 -or $linkerOffset + 2 -gt $bytes.Length -or $bytes[$peOffset] -ne 0x50 -or
        $bytes[$peOffset + 1] -ne 0x45 -or $bytes[$peOffset + 2] -ne 0 -or $bytes[$peOffset + 3] -ne 0) {
        throw "$Path is not a PE file (no PE signature at the offset its header names)"
    }
    return [pscustomobject]@{ Name = (Split-Path -Leaf $Path); Major = [int]$bytes[$linkerOffset]; Minor = [int]$bytes[$linkerOffset + 1] }
}

# Step 3. The runtime version the installer requires, as two integers
# (Major, Minor): the linker version that built onnxruntime.dll, the one
# installed file that needs the Microsoft C++ runtime. Microsoft, "Latest
# supported Visual C++ Redistributable downloads": "The version of the
# Redistributable installed on the machine must be the same or later than
# the version of the MSVC Build Tools used to create your application."
# The header is trusted only from 14.40 on: those are the first build tools
# whose standard library has the constexpr mutex constructor, which crashes
# on an older msvcp140.dll (microsoft/STL's changelog, VS 2022 17.10), and
# ONNX Runtime has been built with it since 2024. A lower minor means a
# header that under-reports (another linker writes 14.0) or a build nobody
# has reasoned about, and a major other than 14 is a runtime this script
# does not know: either way a person must look, so packaging stops. The
# floor can only stop a build; it never lowers what a machine must have.
function Get-RuntimeMin([string]$OnnxRuntimeDll) {
    $linker = Get-PeLinkerVersion $OnnxRuntimeDll
    if ($linker.Major -ne 14 -or $linker.Minor -lt 40) {
        throw ("onnxruntime.dll's header names linker $($linker.Major).$($linker.Minor), not 14.40 or later; " +
            'a person must look before an installer is made (a header that under-reports, or a new major version)')
    }
    return [pscustomobject]@{ Major = $linker.Major; Minor = $linker.Minor }
}

function Get-VsWhere {
    $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
    if (-not (Test-Path -LiteralPath $vswhere)) { throw "vswhere not found at ${vswhere}; is Visual Studio installed?" }
    return $vswhere
}

# The module names a binary imports, statically or delay-loaded.
function Get-Imports([string]$Dumpbin, [string]$Path) {
    $output = @(& $Dumpbin /nologo /dependents $Path)
    if ($LASTEXITCODE -ne 0) { throw "dumpbin failed ($LASTEXITCODE) on $Path" }
    return Get-DependentNames ([string[]]$output)
}

# A dumpbin.exe of the newest Visual Studio. The Hostx86\x86 one runs on x64
# and on ARM64 Windows alike, so it is preferred; otherwise the first by an
# ordinal sort (which may be a tool this machine cannot run, so it is only
# the fallback). Any of them reads every image.
function Find-Dumpbin {
    [string[]]$found = @(& (Get-VsWhere) -latest -products * -find 'VC\Tools\MSVC\**\dumpbin.exe')
    if ($found.Count -eq 0) { throw 'no dumpbin.exe under the newest Visual Studio''s VC\Tools\MSVC' }
    [string[]]$preferred = @($found | Where-Object { $_ -like '*\Hostx86\x86\dumpbin.exe' })
    if ($preferred.Count -gt 0) { $found = $preferred }
    [Array]::Sort($found, [StringComparer]::OrdinalIgnoreCase)
    Write-Host "dumpbin: $($found[0])"
    return $found[0]
}

# The names of the Windows list that $Imports uses, lower-cased, in the
# list's order: what a real run prints so the list can be narrowed. Under
# the rule 'host' the list includes $HostNetworkDlls.
function Get-UsedWindowsNames([string[]]$Imports, [string]$Rule) {
    $imported = @($Imports | ForEach-Object { $_.Trim().ToLowerInvariant() })
    $list = $WindowsDlls
    if ($Rule -eq 'host') { $list = $WindowsDlls + $HostNetworkDlls }
    $used = @($list | Where-Object { $imported -contains $_.ToLowerInvariant() } | ForEach-Object { $_.ToLowerInvariant() })
    return , $used
}

# The PowerShell 7 executable: the running one when this script runs under
# PowerShell 7, else pwsh from the PATH.
function Find-Pwsh {
    if ($PSVersionTable.PSVersion.Major -ge 7) { return (Get-Process -Id $PID).Path }
    $pwsh = Get-Command pwsh -ErrorAction SilentlyContinue
    if ($pwsh) { return $pwsh.Source }
    throw 'packaging needs PowerShell 7 (pwsh) to run scripts\check_no_vc_runtime.ps1 on the host; install PowerShell 7'
}

# Step 2, first part: the repository's own check that the host imports no
# Visual C++ runtime, with onnxruntime.dll as the control that does. That
# script holds the matcher; this one only runs it.
function Assert-HostRuntimeStatic([string]$Repository, [string]$HostFile, [string]$OnnxRuntimeDll) {
    $pwsh = Find-Pwsh
    $check = Join-Path $Repository 'scripts\check_no_vc_runtime.ps1'
    $output = @(& $pwsh -NoProfile -File $check $HostFile -MustImport $OnnxRuntimeDll)
    $exit = $LASTEXITCODE
    $output | Write-Output
    if ($exit -ne 0) { throw "scripts\check_no_vc_runtime.ps1 failed on the host (exit $exit)" }
}

# Step 2, second part.
function Assert-Imports($StageList) {
    $dumpbin = Find-Dumpbin
    $besideHost = Get-NamesBesideHost $StageList
    $failed = @()
    foreach ($entry in @($StageList | Where-Object { $_.Destination -eq 'garim-app.exe' -or $_.Destination -like '*.dll' })) {
        $imports = Get-Imports $dumpbin $entry.Source
        $rule = Get-ImportRule $entry.Destination
        $offenders = Get-ImportOffenders $imports $besideHost $rule
        Write-Output "imports of $($entry.Destination): $($imports -join ', ')"
        Write-Output "  Windows list names used by $($entry.Destination): $((Get-UsedWindowsNames $imports -Rule $rule) -join ', ')"
        if ($offenders.Count -gt 0) { $failed += "$($entry.Destination) imports $($offenders -join ', ')" }
        # A filter imports no function that starts a process
        # (Get-FilterImportProblems). A -TestHooks package's -ReplaceNative
        # file is copied in after this check and is not looked at.
        if ($rule -eq 'filter') {
            $functions = @(Get-ImportedFunctions $dumpbin $entry.Source)
            $problems = @(Get-FilterImportProblems $functions)
            Write-Output "  imported functions of $($entry.Destination): $($functions.Count)"
            if ($problems.Count -gt 0) { $failed += "$($entry.Destination): $($problems -join ', ')" }
        }
    }
    if ($failed.Count -gt 0) { throw "imports that break the rules (outside the installation and the lists of Windows' own, or a filter's process start): $($failed -join '; ')" }
}

# Step 4's copy, with the generated SOURCE.txt. The stage directory must not
# exist yet: nothing is removed.
function Copy-Stage([string]$StageDir, $StageList, [string]$SourceNotice) {
    if (Test-Path -LiteralPath $StageDir) { throw "$StageDir exists; remove it or choose another -OutDir" }
    foreach ($entry in @($StageList)) {
        $target = Join-Path $StageDir $entry.Destination
        New-Item -ItemType Directory -Force -Path (Split-Path -Parent $target) | Out-Null
        Copy-Item -LiteralPath $entry.Source -Destination $target
    }
    $licenses = Join-Path $StageDir 'licenses'
    New-Item -ItemType Directory -Force -Path $licenses | Out-Null
    [IO.File]::WriteAllText((Join-Path $licenses 'SOURCE.txt'), $SourceNotice, $Utf8NoBom)
}

# Writes the stage's files, relative and sorted ordinally, one per line, to
# $ListFile; returns them.
function Write-InstalledList([string]$StageDir, [string]$ListFile) {
    [string[]]$installed = @(Get-RelativeFiles $StageDir | ForEach-Object { $_.Relative })
    [Array]::Sort($installed, [StringComparer]::Ordinal)
    [IO.File]::WriteAllText($ListFile, (($installed -join "`r`n") + "`r`n"), $Utf8NoBom)
    return , $installed
}

# The /D defines ISCC compiles garim.iss with.
# Garim Camera's class id is not one: garim.iss holds it and refuses a build
# given Clsid.
function Get-IsccDefines([string]$Version, [string]$Arch, [string]$StageDir,
    [int]$RuntimeMinMajor, [int]$RuntimeMinMinor, [string]$MessagesFile, [bool]$TestHooks) {
    $defines = @("/DAppVersion=$Version", "/DArch=$Arch", "/DStageDir=$StageDir",
        "/DRuntimeMinMajor=$RuntimeMinMajor", "/DRuntimeMinMinor=$RuntimeMinMinor", "/DMessagesFile=$MessagesFile")
    if ($TestHooks) { $defines += '/DTestHooks=1' }
    return , $defines
}

# The address Setup compiled from $IssPath (garim.iss) for $Arch fetches
# Microsoft's runtime package from: the one `RuntimeAddress = '<address>';`
# of $Arch's branch of the block `#if Arch == "arm64"` ... `#else` ...
# `#endif`. The #else branch is x64's because garim.iss compiles for x64 or
# arm64 only. Read as text, so anything else is an error, never a guess: a
# block of another shape (another condition, an #elif, a nested directive,
# no #else or #endif), an assignment outside it, a branch with none or two,
# an address not on aka.ms, an address with anything but letters, digits
# and . _ / - after https://aka.ms/ (such as {#...}, which the preprocessor
# would expand in the compiled Setup and the text does not show). Directives
# count only at the start of a line,
# as garim.iss writes them. Lines that merely name RuntimeAddress (its uses
# in the code) are not assignments. Returns one string. The installer's
# tests print it for a check of the package that address serves today.
function Get-RuntimeAddress([string]$IssPath, [string]$Arch) {
    if ($Arch -ne 'x64' -and $Arch -ne 'arm64') { throw "Get-RuntimeAddress: -Arch must be x64 or arm64, not '$Arch'" }
    $name = Split-Path -Leaf $IssPath
    $lines = Read-TextLines $IssPath
    $assignment = '^\s*RuntimeAddress\s*=\s*''([^'']*)'';\s*$'
    $directive = '^\s*#(if|ifdef|ifndef|elif|else|endif)\b'
    $at = @(for ($i = 0; $i -lt $lines.Count; $i++) { if ($lines[$i] -match $assignment) { $i } })
    if ($at.Count -eq 0) { throw "no RuntimeAddress assignment in $name" }

    # The block's first line: the nearest directive above the first
    # assignment, or above the #else when the arm64 branch has none.
    $open = $at[0] - 1
    while ($open -ge 0 -and $lines[$open] -notmatch $directive) { $open-- }
    if ($open -ge 0 -and $lines[$open] -match '^#else\b') {
        $open--
        while ($open -ge 0 -and $lines[$open] -notmatch $directive) { $open-- }
    }
    if ($open -lt 0) { throw "${name}:$($at[0] + 1): RuntimeAddress is assigned outside any #if block" }
    if ($lines[$open] -notmatch '^#') { throw "${name}:$($open + 1): a directive that does not start its line: '$($lines[$open])'" }
    if ($lines[$open] -notmatch '^#if') { throw "${name}:$($at[0] + 1): RuntimeAddress is assigned outside the #if Arch == ""arm64"" block" }
    if ($lines[$open].TrimEnd() -cne '#if Arch == "arm64"') {
        throw "${name}:$($open + 1): the RuntimeAddress block opens with '$($lines[$open].Trim())', not '#if Arch == ""arm64""'"
    }

    $found = @{ arm64 = New-Object Collections.Generic.List[string]; x64 = New-Object Collections.Generic.List[string] }
    $branch = 'arm64'
    $end = -1
    for ($i = $open + 1; $i -lt $lines.Count; $i++) {
        $line = $lines[$i]
        if ($line -match $directive) {
            if ($line -notmatch '^#') { throw "${name}:$($i + 1): a directive that does not start its line: '$line'" }
            if ($line -match '^#endif\b') { $end = $i; break }
            if ($line -match '^#else\b' -and $branch -eq 'arm64') { $branch = 'x64'; continue }
            throw "${name}:$($i + 1): '$($line.Trim())' in the RuntimeAddress block, which holds only #if Arch == ""arm64"", #else and #endif"
        }
        if ($line -match $assignment) { $found[$branch].Add($Matches[1]) }
    }
    if ($end -lt 0) { throw "${name}:$($open + 1): the RuntimeAddress block has no #endif" }
    if ($branch -ne 'x64') { throw "${name}:$($open + 1): the RuntimeAddress block has no #else" }
    foreach ($i in $at) {
        if ($i -gt $end) { throw "${name}:$($i + 1): RuntimeAddress is assigned outside the #if Arch == ""arm64"" block" }
    }
    foreach ($key in 'arm64', 'x64') {
        $addresses = $found[$key]
        if ($addresses.Count -ne 1) { throw "the $key branch of the RuntimeAddress block (${name}:$($open + 1)) assigns it $($addresses.Count) times, not once" }
        if (-not $addresses[0].StartsWith('https://aka.ms/', [StringComparison]::Ordinal)) {
            throw "the $key address '$($addresses[0])' does not begin with https://aka.ms/"
        }
        if ($addresses[0] -cnotmatch '^https://aka\.ms/[A-Za-z0-9._/-]+$') {
            throw "the $key address '$($addresses[0])' holds characters other than letters, digits and . _ / - after https://aka.ms/"
        }
    }
    return $found[$Arch][0]
}

function Find-Iscc {
    $candidate = Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 6\ISCC.exe'
    if (Test-Path -LiteralPath $candidate) { return $candidate }
    $onPath = Get-Command ISCC.exe -ErrorAction SilentlyContinue
    if ($onPath) { return $onPath.Source }
    throw "ISCC.exe not found under $candidate or on PATH; install Inno Setup 6, or pass -NoCompile"
}

function Invoke-Package {
    if (-not $Arch -or -not $Version -or -not $HostExe -or -not $OnnxRuntime -or -not $Filters -or -not $OutDir -or
        -not $SourceUrl) {
        throw 'usage: package.ps1 -Arch x64|arm64 -Version <x.y.z> -HostExe <file> -OnnxRuntime <dir> -Filters <dir> -OutDir <dir> -SourceUrl <https://...> [-TestHooks [-ReplaceNative <file>]] [-NoCompile]'
    }
    if ($SourceUrl -notmatch '^https://\S+$') { throw "-SourceUrl '$SourceUrl' is not an https:// address" }
    if ($ReplaceNative -and -not $TestHooks) { throw '-ReplaceNative is allowed only with -TestHooks' }
    $hostFile = Resolve-ArgumentPath $HostExe
    $runtimeDir = Resolve-ArgumentPath $OnnxRuntime
    $filtersDir = Resolve-ArgumentPath $Filters
    $out = Resolve-ArgumentPath $OutDir
    if ($out.Length -gt ([IO.Path]::GetPathRoot($out)).Length) { $out = $out.TrimEnd('\', '/') }

    $repository = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..\..'))
    $iss = Join-Path $repository 'platform\windows\installer\garim.iss'
    if (-not $NoCompile -and -not (Test-Path -LiteralPath $iss)) {
        throw "the installer script $iss does not exist; pass -NoCompile to stage without compiling"
    }
    $names = Get-SetupNames $Version $Arch $TestHooks.IsPresent
    $iscc = $null
    $innoLicence = ''
    if (-not $NoCompile) {
        $iscc = Find-Iscc
        $innoLicence = Join-Path (Split-Path -Parent $iscc) 'license.txt'
        Write-Output "ISCC: $iscc ($((Get-Item -LiteralPath $iscc).VersionInfo.FileVersion))"
    }

    $stageList = Get-StageList $repository $Arch $hostFile $runtimeDir $filtersDir $innoLicence
    Assert-HostRuntimeStatic $repository $hostFile (Join-Path $runtimeDir 'onnxruntime.dll')
    Assert-Imports $stageList
    $runtimeMin = Get-RuntimeMin (Join-Path $runtimeDir 'onnxruntime.dll')
    Write-Output "required runtime: $($runtimeMin.Major).$($runtimeMin.Minor) (the linker that built onnxruntime.dll)"

    # The sentences first: a fluent error then leaves no stage behind to
    # block the next run.
    $stageRoot = Join-Path $out 'stage'
    New-Item -ItemType Directory -Force -Path $stageRoot | Out-Null
    $messages = Join-Path $stageRoot 'messages.iss.inc'
    $generator = Join-Path $PSScriptRoot 'installer_messages.ps1'
    # Without Inno Setup the sentences are only checked: the include needs
    # the installed Inno Setup's language files, and nothing compiles it.
    if ($NoCompile) {
        & $generator -I18nDir (Join-Path $repository 'i18n')
    } else {
        & $generator -I18nDir (Join-Path $repository 'i18n') -InnoDir (Split-Path -Parent $iscc) -Out $messages
    }

    $stage = Join-Path $stageRoot 'Garim'
    Copy-Stage $stage $stageList (Get-SourceNotice $SourceUrl $names.Tag $TestHooks.IsPresent)
    if ($ReplaceNative) {
        $replaced = Join-Path $stage "filters\$(Get-NativeFilterName $Arch)"
        Copy-Item -LiteralPath (Resolve-ArgumentPath $ReplaceNative) -Destination $replaced -Force
        Write-Output "test build: $replaced replaced by $ReplaceNative"
    }
    $listFile = Join-Path $out "$($names.OutputBaseName).files.txt"
    $installed = Write-InstalledList $stage $listFile
    Write-Output "staged $($installed.Count) files in $stage; list in $listFile"
    if ($NoCompile) { return }

    $defines = Get-IsccDefines $names.Version $Arch $stage $runtimeMin.Major $runtimeMin.Minor $messages $TestHooks.IsPresent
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
