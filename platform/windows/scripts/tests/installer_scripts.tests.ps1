# SPDX-License-Identifier: GPL-3.0-or-later
#
# Tests the parts of package.ps1 and installer_messages.ps1 that need no
# Visual Studio, no dumpbin and no Inno Setup: the stage list against a
# fake repository, the copy and the list of installed files, the fluent
# reader and the include it makes (against a stand-in Inno Setup), the
# import rules, the reader of imported functions and the
# filters' rule on them, the required runtime version, the version, tag
# and output names, the PE header reader, the CLSID reader and the reader
# of garim.iss's runtime address by architecture; check_install.ps1's
# comparisons on fake listings; the text of installer\garim.iss; the filters'
# version resource template and how CMakeLists.txt uses it; that no source
# of the filter calls the host-start step; and, with cmake
# from PATH (required when CI is set), that cmake\version.cmake reads the
# workspace version as package.ps1 does. Written for Windows PowerShell
# 5.1 and PowerShell 7, from anywhere:
#
#   powershell.exe -NoProfile -File platform\windows\scripts\tests\installer_scripts.tests.ps1
#   pwsh -NoProfile -File platform\windows\scripts\tests\installer_scripts.tests.ps1
#
# One line per test, ok or FAIL; exit 1 if any failed. The fake trees live
# in one fresh directory under the temporary directory, with a space in its
# name so that every path is exercised with one, removed at the end.
Set-StrictMode -Version 2.0
$ErrorActionPreference = 'Stop'

$scripts = Split-Path -Parent $PSScriptRoot
$repository = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..\..\..'))
. (Join-Path $scripts 'package.ps1')
. (Join-Path $scripts 'installer_messages.ps1')
. (Join-Path $scripts 'check_install.ps1')
$issPath = Join-Path $repository 'platform\windows\installer\garim.iss'

$script:Failures = 0
$scratch = Join-Path ([IO.Path]::GetTempPath()) ('garim installer tests ' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $scratch | Out-Null
$utf8 = New-Object Text.UTF8Encoding($false)

function Test-Case([string]$Name, [scriptblock]$Body) {
    try {
        & $Body
        [Console]::Out.WriteLine("ok   $Name")
    } catch {
        $script:Failures++
        [Console]::Out.WriteLine("FAIL $Name : $($_.Exception.Message)")
    }
}

function Assert-True([bool]$Condition, [string]$Message) {
    if (-not $Condition) { throw $Message }
}

function Assert-Equal($Expected, $Actual, [string]$What) {
    if ($Expected -cne $Actual) { throw "${What}: expected '$Expected', got '$Actual'" }
}

# Runs $Body and requires it to throw a message matching $Pattern.
function Assert-Throws([scriptblock]$Body, [string]$Pattern) {
    $message = $null
    try { & $Body } catch { $message = $_.Exception.Message }
    if ($null -eq $message) { throw "expected an error matching '$Pattern', got none" }
    if ($message -notmatch $Pattern) { throw "expected an error matching '$Pattern', got '$message'" }
}

function Write-TestFile([string]$Path, [string]$Text) {
    New-Item -ItemType Directory -Force -Path (Split-Path -Parent $Path) | Out-Null
    [IO.File]::WriteAllText($Path, $Text, $utf8)
}

# The fake models\MANIFEST.toml, with CRLF line ends.
$FakeManifest = (@(
        '# comment', '', '[[model]]', 'name    = "face"', 'purpose = "a test"', 'file    = "face.onnx"', '',
        '[[model]]', 'name    = "yunet"', 'file    = "yunet.onnx"', 'sha256  = "00"'
    ) -join "`r`n") + "`r`n"

# A fake repository and fake inputs under $scratch\<Name>; returns their paths.
# Under models\ it also holds what the manifest does not name (a stray
# file, a hidden file, an unlisted model, cache\ and optional\).
function New-FakeTree([string]$Name) {
    $root = Join-Path $scratch $Name
    $repo = Join-Path $root 'repo'
    $files = @(
        'LICENSE', 'THIRD_PARTY.md', 'THIRD_PARTY_LICENSES.html',
        'models\yunet\LICENSE', 'models\yunet\MODEL_CARD.md', 'models\yunet\yunet.onnx',
        'models\face\LICENSE', 'models\face\NOTICE', 'models\face\MODEL_CARD.md', 'models\face\face.onnx',
        'models\yunet\debug.png', 'models\.DS_Store', 'models\extra\LICENSE', 'models\extra\MODEL_CARD.md',
        'models\cache\downloaded.onnx', 'models\optional\extra.onnx',
        'assets\fonts\pretendard\OFL.txt', 'assets\fonts\pretendard\Pretendard.otf',
        'assets\covers\emoji\LICENSE', 'assets\covers\emoji\LICENSE-2.0.txt', 'assets\covers\emoji\mask.png',
        'assets\covers\health-mask\LICENSE', 'assets\covers\health-mask\LICENSE-2.0.txt',
        'assets\icons\LICENSE', 'platform\windows\LICENSES\LGPL-2.1-or-later.txt',
        'platform\windows\LICENSES\LGPL-3.0-or-later.txt'
    )
    foreach ($file in $files) { Write-TestFile (Join-Path $repo $file) $file }
    Write-TestFile (Join-Path $repo 'models\MANIFEST.toml') $FakeManifest
    $hostExe = Join-Path $root 'build output\garim-app.exe'
    $ort = Join-Path $root 'onnx runtime'
    $filters = Join-Path $root 'filters'
    $inno = Join-Path $root 'inno setup\license.txt'
    Write-TestFile $hostExe 'host'
    foreach ($file in 'onnxruntime.dll', 'LICENSE', 'ThirdPartyNotices.txt') { Write-TestFile (Join-Path $ort $file) $file }
    foreach ($file in 'garim-camera-x86.dll', 'garim-camera-x64.dll', 'garim-camera-arm64x.dll') {
        Write-TestFile (Join-Path $filters $file) $file
    }
    Write-TestFile $inno 'inno'
    return @{ Root = $root; Repo = $repo; Host = $hostExe; Ort = $ort; Filters = $filters; Inno = $inno }
}

# Like the functions under test, this returns the array as ONE object (the
# leading comma), so callers assign it directly: wrapped in @(...) it would
# become a one-element array holding the list.
function Get-FakeStageList($Tree, [string]$Machine) {
    $list = Get-StageList $Tree.Repo $Machine $Tree.Host $Tree.Ort $Tree.Filters $Tree.Inno
    return , $list
}

# A minimal PE file at $Path whose optional header names linker
# $Major.$Minor: MZ, e_lfanew 0x80, the PE signature, a zero COFF header,
# the PE32+ magic, then the two linker bytes.
function Write-FakePe([string]$Path, [int]$Major, [int]$Minor) {
    $bytes = New-Object byte[] 0x9C
    $bytes[0] = 0x4D; $bytes[1] = 0x5A
    $bytes[0x3C] = 0x80
    $bytes[0x80] = 0x50; $bytes[0x81] = 0x45
    $bytes[0x98] = 0x0B; $bytes[0x99] = 0x02
    $bytes[0x9A] = $Major; $bytes[0x9B] = $Minor
    [IO.File]::WriteAllBytes($Path, $bytes)
    return , $bytes
}

# The text Get-FluentText writes for $Key, and what the reader makes of it:
# the keys of $PlaceableKeys carry their one placeable, read as %1.
function Get-FluentSample([string]$Key) {
    if ($PlaceableKeys -contains $Key) { return "Text of ${Key}: { `$names }." }
    return "Text of $Key."
}
function Get-ReadSample([string]$Key) {
    if ($PlaceableKeys -contains $Key) { return "Text of ${Key}: %1." }
    return "Text of $Key."
}

# Every message of the table as fluent lines, joined by $Newline.
function Get-FluentText([string]$Newline, [string[]]$Skip = @()) {
    $lines = @('# a comment', '')
    foreach ($key in $InstallerMessageNames.Keys) {
        if ($Skip -contains $key) { continue }
        $lines += '# draft (test): not yet confirmed'
        $lines += "$key = $(Get-FluentSample $key)"
    }
    return ($lines -join $Newline) + $Newline
}

# An i18n tree under $scratch\<Name>\i18n with a directory per tag of $Tags,
# each holding the repository's installer.ftl of that tag, or the English
# one where the repository has none. Returns the tree's path.
function New-I18nFixture([string]$Name, [string[]]$Tags) {
    $root = Join-Path (Join-Path $scratch $Name) 'i18n'
    foreach ($tag in $Tags) {
        $source = Join-Path $repository "i18n\$tag\installer.ftl"
        if (-not (Test-Path -LiteralPath $source)) { $source = Join-Path $repository 'i18n\en\installer.ftl' }
        Write-TestFile (Join-Path $root "$tag\installer.ftl") ([IO.File]::ReadAllText($source, $utf8))
    }
    return $root
}

# The ErrorRegSvr32Failed text a fixture Inno Setup holds for $Tag: found
# nowhere else, with %1, and not ASCII for ko and de.
function Get-InnoFixtureText([string]$Tag) {
    $own = ''
    if ($Tag -ceq 'ko') { $own = [string][char]0xC2E4 + [char]0xD328 }
    if ($Tag -ceq 'de') { $own = 'Fehlschlag ' + [char]0x00FC + [char]0x00DF }
    return "Fixture $Tag regsvr32 $own code %1"
}

# A stand-in for Inno Setup's directory at $Root: Default.isl and
# Languages\<file> for each offered tag of $Tags, each with an [Messages]
# ErrorRegSvr32Failed line (Get-InnoFixtureText), lines joined by $Newline.
# Returns $Root.
function New-InnoFixture([string]$Root, [string[]]$Tags, [string]$Newline = "`r`n") {
    foreach ($tag in $Tags) {
        $lines = @('; fixture', '[LangOptions]', "LanguageName=$tag", '[Messages]', 'SetupAppTitle=Setup',
            "ErrorRegSvr32Failed=$(Get-InnoFixtureText $tag)", '[CustomMessages]', 'NameAndVersion=%1 version %2')
        Write-TestFile (Join-Path $Root $InstallerLanguages[$tag].File) (($lines -join $Newline) + $Newline)
    }
    return $Root
}

# The languages of the repository's own i18n tree, as one object.
function Get-RealLanguages {
    $languages = Get-InstallerLanguages (Join-Path $repository 'i18n')
    return , $languages
}

# The include generated from the repository's i18n tree against a fixture
# Inno Setup under $scratch\<Name> for its offered languages.
function Get-RealInclude([string]$Name) {
    $languages = Get-RealLanguages
    $tags = @($languages | ForEach-Object { $_.Tag })
    $inno = New-InnoFixture (Join-Path $scratch $Name) $tags
    return Get-InstallerMessagesInclude (Join-Path $repository 'i18n') $inno
}

# The lines of one section of a generated include, from the line after
# $Header to the next section header (an #if line is not one).
function Get-IncludeSection([string]$Include, [string]$Header) {
    $lines = @($Include -split '\r?\n')
    $start = [Array]::IndexOf($lines, $Header)
    if ($start -lt 0) { throw "the include has no line '$Header'" }
    $section = New-Object Collections.Generic.List[string]
    for ($i = $start + 1; $i -lt $lines.Count; $i++) {
        if ($lines[$i] -match '^\[[A-Za-z]+\]$') { break }
        if ($lines[$i] -ne '') { $section.Add($lines[$i]) }
    }
    return , $section.ToArray()
}

# The WindowsVersionNotSupported lines of a generated include by Arch branch,
# as (x64, arm64). Any directive in [Messages] other than the one block is
# an error: an #else or a nested #if would change which Setup gets which
# sentence without this walk seeing it.
function Get-ArchRefusals([string]$Include) {
    $branch = ''
    $found = @{ 'x64' = @(); 'arm64' = @() }
    foreach ($line in (Get-IncludeSection $Include '[Messages]')) {
        if ($branch -eq '' -and $line -ceq '#if Arch == "x64"') { $branch = 'x64'; continue }
        if ($branch -eq 'x64' -and $line -ceq '#elif Arch == "arm64"') { $branch = 'arm64'; continue }
        if ($branch -eq 'arm64' -and $line -ceq '#endif') { $branch = 'done'; continue }
        Assert-True (-not $line.StartsWith('#')) "a directive in [Messages] other than the one Arch block: $line"
        if ($line.Contains('WindowsVersionNotSupported')) {
            Assert-True ($branch -eq 'x64' -or $branch -eq 'arm64') "WindowsVersionNotSupported outside an Arch branch: $line"
            $found[$branch] += $line
        }
    }
    Assert-Equal 'done' $branch 'the Arch block in [Messages] ends with #endif'
    return $found
}

$expectedStage = @(
    'garim-app.exe', 'onnxruntime.dll', 'filters\garim-camera-x86.dll', 'filters\garim-camera-x64.dll',
    'models\MANIFEST.toml',
    'models\yunet\LICENSE', 'models\yunet\MODEL_CARD.md', 'models\yunet\yunet.onnx',
    'models\face\LICENSE', 'models\face\NOTICE', 'models\face\MODEL_CARD.md', 'models\face\face.onnx',
    'licenses\LICENSE', 'licenses\THIRD_PARTY.md', 'licenses\THIRD_PARTY_LICENSES.html',
    'licenses\LGPL-2.1-or-later.txt', 'licenses\LGPL-3.0-or-later.txt',
    'licenses\assets\fonts\pretendard\OFL.txt',
    'licenses\assets\covers\emoji\LICENSE', 'licenses\assets\covers\emoji\LICENSE-2.0.txt',
    'licenses\assets\covers\health-mask\LICENSE', 'licenses\assets\covers\health-mask\LICENSE-2.0.txt',
    'licenses\assets\icons\LICENSE',
    'licenses\models\yunet\LICENSE', 'licenses\models\yunet\MODEL_CARD.md',
    'licenses\models\face\LICENSE', 'licenses\models\face\NOTICE', 'licenses\models\face\MODEL_CARD.md',
    'licenses\onnxruntime\LICENSE', 'licenses\onnxruntime\ThirdPartyNotices.txt',
    'licenses\inno-setup\license.txt'
)

try {

Test-Case 'stage_list_names_every_file_once' {
    $tree = New-FakeTree 'every file'
    $list = Get-FakeStageList $tree 'x64'
    $actual = @($list | ForEach-Object { $_.Destination })
    Assert-Equal (@($expectedStage | Sort-Object) -join '|') (@($actual | Sort-Object) -join '|') 'destinations'
    Assert-Equal $actual.Count (@($actual | Sort-Object -Unique).Count) 'unique destinations'
    foreach ($entry in $list) {
        Assert-True ($entry.Source -is [string]) "one entry per file, not a nested list: $($entry.Destination)"
        Assert-True (Test-Path -LiteralPath $entry.Source) "no source for $($entry.Destination)"
    }

    $armList = Get-FakeStageList $tree 'arm64'
    $arm = @($armList | ForEach-Object { $_.Destination })
    Assert-True ($arm -contains 'filters\garim-camera-arm64x.dll') 'arm64 stages the Arm64X filter'
    Assert-True (-not ($arm -contains 'filters\garim-camera-x64.dll')) 'arm64 does not stage the x64 filter'
    $noInnoList = Get-StageList $tree.Repo 'x64' $tree.Host $tree.Ort $tree.Filters ''
    $noInno = @($noInnoList | ForEach-Object { $_.Destination })
    Assert-Equal ($actual.Count - 1) $noInno.Count 'entries without Inno Setup'
}

Test-Case 'models_not_named_in_the_manifest_are_not_staged' {
    $tree = New-FakeTree 'unlisted models'
    $list = Get-FakeStageList $tree 'x64'
    $actual = @($list | ForEach-Object { $_.Destination })
    Assert-Equal (@($expectedStage | Sort-Object) -join '|') (@($actual | Sort-Object) -join '|') 'destinations'
    foreach ($stray in 'debug.png', '.DS_Store', 'extra', 'cache', 'optional') {
        $hits = @($actual | Where-Object { $_ -like "*$stray*" })
        Assert-Equal '' ($hits -join ',') "staged for $stray"
    }
}

Test-Case 'a_manifest_entry_whose_file_is_missing_fails' {
    $tree = New-FakeTree 'missing model file'
    Remove-Item -LiteralPath (Join-Path $tree.Repo 'models\face\face.onnx')
    Assert-Throws { Get-FakeStageList $tree 'x64' } 'missing: .*face\.onnx'
    Assert-Throws { Read-ModelManifest @('[[model]]', 'name = "yunet"') } 'without name or file'
    Assert-Throws { Read-ModelManifest @('[[model]]', 'name = "..\up"', 'file = "x"') } 'not a plain file or directory name'
}

Test-Case 'stage_list_fails_on_a_missing_licence' {
    $tree = New-FakeTree 'missing asset'
    Remove-Item -LiteralPath (Join-Path $tree.Repo 'assets\covers\emoji\LICENSE-2.0.txt')
    Assert-Throws { Get-FakeStageList $tree 'x64' } 'assets/covers/emoji/LICENSE-2.0\.txt'

    $tree = New-FakeTree 'missing model card'
    Remove-Item -LiteralPath (Join-Path $tree.Repo 'models\yunet\MODEL_CARD.md')
    Assert-Throws { Get-FakeStageList $tree 'x64' } 'MODEL_CARD\.md'

    $tree = New-FakeTree 'missing bundle'
    Remove-Item -LiteralPath (Join-Path $tree.Repo 'THIRD_PARTY_LICENSES.html')
    Assert-Throws { Get-FakeStageList $tree 'x64' } 'THIRD_PARTY_LICENSES\.html'

    $tree = New-FakeTree 'missing runtime notice'
    Remove-Item -LiteralPath (Join-Path $tree.Ort 'ThirdPartyNotices.txt')
    Assert-Throws { Get-FakeStageList $tree 'x64' } 'ThirdPartyNotices\.txt'

    $tree = New-FakeTree 'missing lgpl text'
    Remove-Item -LiteralPath (Join-Path $tree.Repo 'platform\windows\LICENSES\LGPL-2.1-or-later.txt')
    Assert-Throws { Get-FakeStageList $tree 'x64' } 'missing: .*LICENSES[\\/]LGPL-2\.1-or-later\.txt \(for'

    $tree = New-FakeTree 'missing lgpl 3 text'
    Remove-Item -LiteralPath (Join-Path $tree.Repo 'platform\windows\LICENSES\LGPL-3.0-or-later.txt')
    Assert-Throws { Get-FakeStageList $tree 'x64' } 'missing: .*LICENSES[\\/]LGPL-3\.0-or-later\.txt \(for'
}

Test-Case 'the_required_asset_licences_match_the_release_script' {
    $shell = Read-SourceLines (Join-Path $repository 'scripts\package_asset_licences.sh')
    $named = @($shell | ForEach-Object { [regex]::Matches($_, 'assets/[A-Za-z0-9._/-]+') } | ForEach-Object { $_.Value } |
            Sort-Object -Unique)
    Assert-Equal (@($RequiredAssetLicences | Sort-Object) -join '|') ($named -join '|') 'required asset licences'
}

Test-Case 'the_lgpl_texts_are_their_upstreams_files' {
    $path = Join-Path $repository ($LgplText -replace '/', '\')
    Assert-True (Test-Path -LiteralPath $path -PathType Leaf) "no file at $path"
    $hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $path).Hash.ToLowerInvariant()
    Assert-Equal $LgplTextSha256 $hash 'SHA-256 of the LGPL text'
    Assert-Equal ('licenses\' + [IO.Path]::GetFileName($LgplText)) $LgplTextInstalled 'installed name'

    # Version 3's text: gnulib's doc/COPYING.LESSERv3, the FSF's text.
    Assert-Equal 'platform/windows/LICENSES/LGPL-3.0-or-later.txt' $Lgpl3Text 'path of the LGPL-3.0 text'
    Assert-Equal 'e3a994d82e644b03a792a930f574002658412f62407f5fee083f2555c5f23118' $Lgpl3TextSha256 'recorded SHA-256 of the LGPL-3.0 text'
    $path3 = Join-Path $repository ($Lgpl3Text -replace '/', '\')
    Assert-True (Test-Path -LiteralPath $path3 -PathType Leaf) "no file at $path3"
    $hash3 = (Get-FileHash -Algorithm SHA256 -LiteralPath $path3).Hash.ToLowerInvariant()
    Assert-Equal $Lgpl3TextSha256 $hash3 'SHA-256 of the LGPL-3.0 text'
    Assert-Equal ('licenses\' + [IO.Path]::GetFileName($Lgpl3Text)) $Lgpl3TextInstalled 'installed name of the LGPL-3.0 text'
    $lines3 = Read-SourceLines $path3
    Assert-Equal 'GNU LESSER GENERAL PUBLIC LICENSE' $lines3[0].Trim() 'line 1 of the LGPL-3.0 text'
    Assert-True ($lines3[1].Contains('Version 3, 29 June 2007')) "line 2 of the LGPL-3.0 text: '$($lines3[1])'"
    Assert-True ($LgplText -cne $Lgpl3Text) 'the two LGPL texts have one path'
    Assert-True ($LgplTextSha256 -cne $Lgpl3TextSha256) 'the two LGPL texts have one SHA-256'
}

Test-Case 'copy_stage_writes_the_source_notice_and_refuses_an_existing_directory' {
    $tree = New-FakeTree 'copy'
    $list = Get-FakeStageList $tree 'x64'
    $stage = Join-Path $tree.Root 'out dir\stage\Garim'
    Copy-Stage $stage $list (Get-SourceNotice 'https://example.invalid/garim' 'v0.1.0' $false)
    Assert-Equal "https://example.invalid/garim v0.1.0`r`n" `
        ([IO.File]::ReadAllText((Join-Path $stage 'licenses\SOURCE.txt'))) 'SOURCE.txt'
    # The fake tree writes each file's relative path as its content.
    Assert-Equal 'platform\windows\LICENSES\LGPL-2.1-or-later.txt' `
        ([IO.File]::ReadAllText((Join-Path $stage 'licenses\LGPL-2.1-or-later.txt'))) 'staged LGPL text'
    Assert-Equal 'platform\windows\LICENSES\LGPL-3.0-or-later.txt' `
        ([IO.File]::ReadAllText((Join-Path $stage 'licenses\LGPL-3.0-or-later.txt'))) 'staged LGPL-3.0 text'
    Assert-True (-not (Test-Path -LiteralPath (Join-Path $stage 'licenses\RUNTIME.txt'))) 'no runtime record'
    $runtimeFiles = @(Get-ChildItem -LiteralPath $stage -Recurse -File | Where-Object { $_.Name -like 'vcruntime*' -or $_.Name -like 'msvcp*' })
    Assert-Equal 0 $runtimeFiles.Count 'no Microsoft runtime file staged'
    Assert-Throws { Copy-Stage $stage $list 'x' } 'exists'
}

Test-Case 'the_installed_list_is_ordinal_and_names_every_staged_file' {
    $tree = New-FakeTree 'installed list'
    $list = Get-FakeStageList $tree 'x64'
    $stage = Join-Path $tree.Root 'out dir\stage\Garim'
    Copy-Stage $stage $list 'source'
    $listFile = Join-Path $tree.Root 'out dir\garim-0.1.0-windows-x64-setup.files.txt'
    $returned = Write-InstalledList $stage $listFile
    [string[]]$expected = @($expectedStage) + @('licenses\SOURCE.txt')
    [Array]::Sort($expected, [StringComparer]::Ordinal)
    Assert-Equal ($expected -join '|') ($returned -join '|') 'returned list'
    $lines = Read-SourceLines $listFile
    $written = @($lines | Where-Object { $_ -ne '' })
    Assert-Equal ($expected -join '|') ($written -join '|') 'written list'
    # Ordinal: capitals before small letters, unlike a culture-aware sort.
    $notice = [Array]::IndexOf($written, 'models\face\NOTICE')
    $weights = [Array]::IndexOf($written, 'models\face\face.onnx')
    Assert-True ($notice -ge 0 -and $weights -gt $notice) 'NOTICE sorts before face.onnx'
}

Test-Case 'test_hooks_change_the_version_and_the_name' {
    $release = Get-SetupNames '0.1.0' 'x64' $false
    Assert-Equal '0.1.0' $release.Version 'release version'
    Assert-Equal 'v0.1.0' $release.Tag 'release tag'
    Assert-Equal 'garim-0.1.0-windows-x64-setup' $release.OutputBaseName 'release name'
    $test = Get-SetupNames '0.1.0' 'arm64' $true
    Assert-Equal '0.1.0-test' $test.Version 'test version'
    Assert-Equal 'v0.1.0' $test.Tag 'test tag'
    Assert-Equal 'garim-0.1.0-test-windows-arm64-setup-testhooks' $test.OutputBaseName 'test name'
    Assert-Throws { Get-SetupNames '0.1' 'x64' $false } 'not of the form'
    Assert-Throws { Get-SetupNames '0.1.0-test' 'x64' $true } 'not of the form'
    # A pre-release would compare as higher than its release in Setup's
    # version check, so none is packaged.
    Assert-Throws { Get-SetupNames '0.2.0-rc.1' 'x64' $false } 'not of the form'
    Assert-Throws { Get-SetupNames '0.2.0-rc.1' 'x64' $true } 'not of the form'
}

Test-Case 'the_source_notice_names_the_repository_and_the_tag' {
    Assert-Equal "https://example.invalid/garim v0.1.0`r`n" (Get-SourceNotice 'https://example.invalid/garim' 'v0.1.0' $false) 'release'
    $test = @((Get-SourceNotice 'https://example.invalid/garim' 'v0.1.0' $true) -split '\r?\n')
    Assert-Equal 'https://example.invalid/garim v0.1.0' $test[0] 'first line of a test build'
    Assert-True ($test.Count -ge 2 -and $test[1].Contains('test build')) "the second line says it is a test build: $($test -join ' / ')"
}

Test-Case 'package_requires_a_source_url' {
    Assert-Throws {
        & (Join-Path $scripts 'package.ps1') -Arch x64 -Version 0.1.0 -HostExe a -OnnxRuntime b -Filters c -OutDir d -NoCompile
    } 'SourceUrl'
    Assert-Throws {
        & (Join-Path $scripts 'package.ps1') -Arch x64 -Version 0.1.0 -HostExe a -OnnxRuntime b -Filters c -OutDir d -NoCompile -SourceUrl 'example.org'
    } 'not an https'
}

Test-Case 'messages_need_equal_keys' {
    $english = Read-InstallerMessages ((Get-FluentText "`n") -split "`n") 'en.ftl'
    $korean = Read-InstallerMessages ((Get-FluentText "`n" @('installer-settings-left')) -split "`n") 'ko.ftl'
    Assert-EveryMessage $english 'en.ftl'
    Assert-Throws { Assert-EveryMessage $korean 'ko.ftl' } '^ko\.ftl: key installer-settings-left is missing'
    $extra = @((Get-FluentText "`n") -split "`n") + 'installer-something-else = More.'
    Assert-Throws { Read-InstallerMessages $extra 'ko.ftl' } '^ko\.ftl:\d+: unknown key installer-something-else'
    $twice = @((Get-FluentText "`n") -split "`n") + 'installer-downgrade = Again.'
    Assert-Throws { Read-InstallerMessages $twice 'ko.ftl' } 'appears twice'
}

Test-Case 'messages_refuse_a_placeable' {
    Assert-Throws { Read-InstallerMessages @('# c', 'installer-downgrade = { $app } is open.') 'en.ftl' } '^en\.ftl:2: a placeable'
    Assert-Throws { Read-InstallerMessages @('installer-downgrade = closing } brace') 'en.ftl' } '^en\.ftl:1: a placeable'
    Assert-Throws { Read-InstallerMessages @('installer-downgrade = Text', '    .title = Title') 'en.ftl' } '^en\.ftl:2: a continuation or attribute'
    Assert-Throws { Read-InstallerMessages @('installer-downgrade =', '    Text on the next line') 'en.ftl' } '^en\.ftl:1: not a one-line'
    Assert-Throws { Read-InstallerMessages @('installer-downgrade = 100% sure') 'en.ftl' } '^en\.ftl:1: a percent sign'
    Assert-Throws { Read-InstallerMessages @('-term = Garim') 'en.ftl' } '^en\.ftl:1: not a one-line'
}

Test-Case 'messages_take_one_names_placeable_only_in_the_marked_keys' {
    Assert-Equal 'installer-in-use-named|installer-in-use-named-more' ($PlaceableKeys -join '|') 'the marked keys'
    foreach ($key in $PlaceableKeys) {
        Assert-Equal 'Programs: %1. Close them.' (Read-InstallerMessages @("$key = Programs: { `$names }. Close them.") 'en.ftl')[$key] "$key, spaced"
        Assert-Equal 'Programs: %1.' (Read-InstallerMessages @("$key = Programs: {`$names}.") 'en.ftl')[$key] "$key, unspaced"
        Assert-Throws { Read-InstallerMessages @("$key = Programs are open.") 'en.ftl' } "^en\.ftl:1: $key needs exactly one \{ \`$names \}"
        Assert-Throws { Read-InstallerMessages @("$key = { `$names } and { `$names }.") 'en.ftl' } "^en\.ftl:1: $key needs exactly one"
        Assert-Throws { Read-InstallerMessages @("$key = { `$Names } are open.") 'en.ftl' } "^en\.ftl:1: $key needs exactly one"
        Assert-Throws { Read-InstallerMessages @("$key = { `$names } in { `$app }.") 'en.ftl' } '^en\.ftl:1: a placeable'
        Assert-Throws { Read-InstallerMessages @("$key = { `$names } at 100%.") 'en.ftl' } '^en\.ftl:1: a percent sign'
        Assert-Throws { Read-InstallerMessages @("$key = { `$names }, written %1.") 'en.ftl' } '^en\.ftl:1: a percent sign'
    }
    # The placeable in a key that does not take it.
    Assert-Throws { Read-InstallerMessages @('installer-in-use-generic = { $names } is open.') 'en.ftl' } '^en\.ftl:1: a placeable'
    Assert-Throws { Read-InstallerMessages @('installer-in-use-garim = { $names } is open.') 'en.ftl' } '^en\.ftl:1: a placeable'
    # Both languages are held to it.
    $english = Read-InstallerMessages ((Get-FluentText "`n") -split "`n") 'en.ftl'
    $koreanLines = @((Get-FluentText "`n") -split "`n" | ForEach-Object { $_ -replace '\{ \$names \}', 'names' })
    Assert-Throws { Read-InstallerMessages $koreanLines 'ko.ftl' } '^ko\.ftl:\d+: installer-in-use-named needs exactly one'
    $languages = @(foreach ($tag in 'en', 'ko') {
            [pscustomobject]@{ Tag = $tag; Name = $InstallerLanguages[$tag].Name; File = $InstallerLanguages[$tag].File; Messages = $english }
        })
    $include = ConvertTo-InnoMessages $languages (New-InnoFixture (Join-Path $scratch 'inno placeable') @('en', 'ko'))
    # [CustomMessages] alone: the [Messages] lines hold Inno Setup's own %1.
    $custom = Get-IncludeSection $include '[CustomMessages]'
    $percent = @($custom | Where-Object { $_.Contains('%') })
    Assert-Equal 4 $percent.Count "lines with a percent sign: $($percent -join ' | ')"
    foreach ($line in $percent) {
        Assert-True ($line -match '^(en|ko)\.InUseNamed(More)?=[^%]*%1[^%]*$') "one %1 in a marked message only: $line"
    }
}

Test-Case 'a_message_may_hold_a_slash_and_a_colon' {
    # The sentence that names a command-line switch holds a slash.
    $messages = Read-InstallerMessages @('installer-no-close-applications = Run it without the /CLOSEAPPLICATIONS option: now.') 'en.ftl'
    Assert-Equal 'Run it without the /CLOSEAPPLICATIONS option: now.' $messages['installer-no-close-applications'] 'the text as written'
}

Test-Case 'messages_refuse_a_control_character' {
    Assert-Throws { Read-InstallerMessages @("installer-downgrade = Close it`rand try again.") 'en.ftl' } '^en\.ftl:1: a control character'
    Assert-Throws { Read-InstallerMessages @("installer-downgrade = Close it`tand try again.") 'en.ftl' } '^en\.ftl:1: a control character'
    Assert-Throws { Read-InstallerMessages @('# c', "installer-downgrade = Trailing carriage return`r") 'en.ftl' } '^en\.ftl:2: a control character'
}

Test-Case 'messages_refuse_a_tab_indented_line' {
    Assert-Throws { Read-InstallerMessages @('installer-downgrade = Text', "`t.title = Title") 'en.ftl' } '^en\.ftl:2: a continuation or attribute'
}

Test-Case 'messages_read_crlf_and_lf_alike' {
    $lf = Join-Path $scratch 'lf.ftl'
    $crlf = Join-Path $scratch 'crlf.ftl'
    [IO.File]::WriteAllText($lf, (Get-FluentText "`n"), $utf8)
    [IO.File]::WriteAllText($crlf, (Get-FluentText "`r`n"), $utf8)
    $fromLf = Read-InstallerMessages (Read-SourceLines $lf) $lf
    $fromCrlf = Read-InstallerMessages (Read-SourceLines $crlf) $crlf
    Assert-Equal $InstallerMessageNames.Count $fromLf.Count 'messages from LF'
    foreach ($key in $InstallerMessageNames.Keys) {
        Assert-Equal $fromLf[$key] $fromCrlf[$key] $key
        Assert-Equal (Get-ReadSample $key) $fromCrlf[$key] "$key from CRLF"
    }
}

Test-Case 'messages_read_a_file_that_starts_with_a_byte_order_mark' {
    $path = Join-Path $scratch 'bom.ftl'
    # The first line is a message, so a mark left in the text would break it.
    $text = "installer-downgrade = First.`r`n" + (Get-FluentText "`r`n" @('installer-downgrade'))
    [IO.File]::WriteAllText($path, $text, (New-Object Text.UTF8Encoding($true)))
    Assert-Equal 0xEF ([IO.File]::ReadAllBytes($path)[0]) 'the file starts with the mark'
    $messages = Read-InstallerMessages (Read-SourceLines $path) $path
    Assert-Equal 'First.' $messages['installer-downgrade'] 'first message'
    Assert-Equal $InstallerMessageNames.Count $messages.Count 'messages'
}

Test-Case 'a_relative_out_lands_under_the_current_location' {
    $here = Join-Path $scratch 'current location'
    New-Item -ItemType Directory -Path $here | Out-Null
    $languages = Get-RealLanguages
    $inno = New-InnoFixture (Join-Path $scratch 'inno relative out') @($languages | ForEach-Object { $_.Tag })
    Push-Location -LiteralPath $here
    try {
        & (Join-Path $scripts 'installer_messages.ps1') -I18nDir (Join-Path $repository 'i18n') -InnoDir $inno -Out 'relative out.iss.inc' | Out-Null
    } finally {
        Pop-Location
    }
    Assert-True (Test-Path -LiteralPath (Join-Path $here 'relative out.iss.inc')) 'the include file under the current location'
}

Test-Case 'the_real_fluent_files_produce_every_message' {
    $languages = Get-RealLanguages
    $custom = Get-IncludeSection (Get-RealInclude 'inno real files') '[CustomMessages]'
    foreach ($language in $languages) {
        $prefix = [regex]::Escape($language.Name)
        # Names may hold digits (NeedsX64).
        $own = @($custom | Where-Object { $_ -cmatch "^$prefix\.[A-Za-z0-9]+=\S" })
        Assert-Equal $InstallerMessageNames.Count $own.Count "$($language.Name) messages"
        foreach ($name in 'InUseNamed', 'InUseNamedMore') {
            Assert-True (@($own | Where-Object { $_ -cmatch "^$prefix\.$name=[^%]*%1[^%]*$" }).Count -eq 1) "$($language.Name).$name holds one %1"
        }
        Assert-True (@($own | Where-Object { $_ -cmatch "^$prefix\.NoCloseApplications=.*/CLOSEAPPLICATIONS" }).Count -eq 1) "$($language.Name).NoCloseApplications names the switch"
        foreach ($name in $InstallerMessageNames.Values) {
            Assert-True (@($own | Where-Object { $_.StartsWith("$($language.Name).$name=", [StringComparison]::Ordinal) }).Count -eq 1) "$($language.Name).$name once"
        }
    }
}

Test-Case 'the_directories_are_the_languages' {
    $tree = New-I18nFixture 'languages from directories' @('en', 'ko', 'de', 'zh-Hans')
    $inno = New-InnoFixture (Join-Path $scratch 'inno languages from directories') @('en', 'ko', 'de')
    $include = Get-InstallerMessagesInclude $tree $inno
    $expected = @('Name: "en"; MessagesFile: "compiler:Default.isl"', 'Name: "ko"; MessagesFile: "compiler:Languages\Korean.isl"',
        'Name: "de"; MessagesFile: "compiler:Languages\German.isl"')
    Assert-Equal ($expected -join '|') ((Get-IncludeSection $include '[Languages]') -join '|') '[Languages]'
    $other = @($include -split '\r?\n' | Where-Object { $_.StartsWith('zhHans.') -or $_.StartsWith('zh-Hans.') })
    Assert-Equal 0 $other.Count "lines for zh-Hans: $($other -join ' | ')"
}

Test-Case 'english_is_always_the_first_language' {
    Assert-Equal 'en' (@($InstallerLanguages.Keys)[0]) 'the first tag'
    Assert-Equal 'en' $InstallerLanguages['en'].Name 'the name of English'
    Assert-Equal 'Default.isl' $InstallerLanguages['en'].File 'the file of English'
    $tree = New-I18nFixture 'no english' @('ko', 'de')
    Assert-Throws { Get-InstallerLanguages $tree } 'no en directory'
}

Test-Case 'an_unknown_language_directory_stops_the_build' {
    $tree = New-I18nFixture 'unknown language' @('en', 'xx')
    Assert-Throws { Get-InstallerLanguages $tree } 'xx: Setup does not know the language xx; add it to \$InstallerLanguages or \$EnglishInSetup'
    # Tags are compared case-sensitively.
    $tree = New-I18nFixture 'capital language' @('en', 'KO')
    Assert-Throws { Get-InstallerLanguages $tree } 'does not know the language KO'
}

Test-Case 'every_language_directory_needs_every_sentence' {
    $tree = New-I18nFixture 'missing sentence' @('en', 'zh-Hans')
    Write-TestFile (Join-Path $tree 'zh-Hans\installer.ftl') (Get-FluentText "`r`n" @('installer-downgrade'))
    Assert-Throws { Get-InstallerLanguages $tree } 'zh-Hans[\\/]installer\.ftl: key installer-downgrade is missing'
    $tree = New-I18nFixture 'missing file' @('en', 'de')
    Remove-Item -LiteralPath (Join-Path $tree 'de\installer.ftl')
    Assert-Throws { Get-InstallerLanguages $tree } 'de[\\/]installer\.ftl is missing'
}

Test-Case 'an_offered_language_inno_does_not_ship_stops_the_build' {
    $tree = New-I18nFixture 'without german' @('en', 'ko', 'de')
    $inno = New-InnoFixture (Join-Path $scratch 'inno without german') @('en', 'ko')
    Assert-Throws { Get-InstallerMessagesInclude $tree $inno } 'German\.isl is missing: this Inno Setup does not ship de \(looked in .*ISCC\.exe and Default\.isl'
}

Test-Case 'an_unshipped_language_appearing_in_inno_stops_the_build' {
    $withTags = New-I18nFixture 'english in setup with tags' (@('en', 'ko') + @($EnglishInSetup.Keys))
    $withoutTags = New-I18nFixture 'english in setup without tags' @('en', 'ko')
    $inno = New-InnoFixture (Join-Path $scratch 'inno with unshipped') @('en', 'ko')
    $planted = 0
    foreach ($tag in $EnglishInSetup.Keys) {
        foreach ($file in $EnglishInSetup[$tag]) {
            $path = Join-Path $inno $file
            Write-TestFile $path '[Messages]'
            $planted++
            $pattern = "added a file for $([regex]::Escape($tag)) to its Languages folder\. .*move $([regex]::Escape($tag)) to \`$InstallerLanguages.*i18n/$([regex]::Escape($tag))/installer\.ftl.*crates/garim-app/src/i18n\.rs"
            foreach ($tree in $withTags, $withoutTags) {
                Assert-Throws { Get-InstallerMessagesInclude $tree $inno } $pattern
            }
            Remove-Item -LiteralPath $path
        }
    }
    Assert-Equal 6 $planted 'files planted'
    # And with none of them planted, both trees generate.
    foreach ($tree in $withTags, $withoutTags) { Get-InstallerMessagesInclude $tree $inno | Out-Null }
}

Test-Case 'the_registration_sentence_follows_innos_own_text' {
    $tree = New-I18nFixture 'registration' @('en', 'ko', 'de')
    $fluent = Join-Path $tree 'de\installer.ftl'
    $sentence = (Read-InstallerMessages (Read-SourceLines $fluent) $fluent)['installer-registration-failed']
    $expected = 'de.ErrorRegSvr32Failed=' + (Get-InnoFixtureText 'de') + '%n%n' + $sentence
    foreach ($newline in "`r`n", "`n") {
        $inno = New-InnoFixture (Join-Path $scratch ('inno registration ' + $newline.Length)) @('en', 'ko', 'de') $newline
        $messages = Get-IncludeSection (Get-InstallerMessagesInclude $tree $inno) '[Messages]'
        $lines = @($messages | Where-Object { $_.StartsWith('de.ErrorRegSvr32Failed=', [StringComparison]::Ordinal) })
        Assert-Equal 1 $lines.Count "de.ErrorRegSvr32Failed lines with a newline of length $($newline.Length)"
        Assert-Equal $expected $lines[0] "de.ErrorRegSvr32Failed with a newline of length $($newline.Length)"
    }
    $bad = Join-Path $scratch 'inno registration bad.isl'
    # Each: the file's lines, then what the error says.
    $cases = @(
        @(@('[Messages]', 'SetupAppTitle=Setup'), ': 0 lines ErrorRegSvr32Failed= in \[Messages\], not one'),
        @(@('[Messages]', 'ErrorRegSvr32Failed=A %1', 'ErrorRegSvr32Failed=B %1'), ': 2 lines ErrorRegSvr32Failed= in \[Messages\], not one'),
        @(@('[Messages]', 'SetupAppTitle=Setup', '[CustomMessages]', 'ErrorRegSvr32Failed=A %1'), ': 0 lines ErrorRegSvr32Failed= in \[Messages\], not one'),
        @(@('[Messages]', 'ErrorRegSvr32Failed='), ': ErrorRegSvr32Failed= in \[Messages\] has no text'))
    foreach ($case in $cases) {
        Write-TestFile $bad (($case[0] -join "`r`n") + "`r`n")
        Assert-Throws { Read-InnoMessage $bad 'ErrorRegSvr32Failed' } $case[1]
    }
    $english = New-I18nFixture 'registration without percent' @('en')
    $noPercent = Join-Path $scratch 'inno registration without percent'
    Write-TestFile (Join-Path $noPercent 'Default.isl') "[Messages]`r`nErrorRegSvr32Failed=RegSvr32 failed`r`n"
    Assert-Throws { Get-InstallerMessagesInclude $english $noPercent } 'ErrorRegSvr32Failed does not hold %1 exactly once'
}

Test-Case 'pt_br_is_named_without_a_hyphen' {
    $names = @($InstallerLanguages.Values | ForEach-Object { $_.Name })
    foreach ($name in $names) { Assert-True ($name -notmatch '[^A-Za-z0-9_]') "the language name '$name' holds more than letters, digits and _" }
    Assert-Equal $names.Count (@($names | Sort-Object -Unique).Count) 'unique names'
    Assert-Equal 'ptBR' $InstallerLanguages['pt-BR'].Name 'the name of pt-BR'
}

Test-Case 'the_tables_know_every_language_directory' {
    foreach ($tag in $InstallerLanguages.Keys) {
        Assert-True (-not (@($EnglishInSetup.Keys) -ccontains $tag)) "$tag is in both tables"
    }
    foreach ($directory in @(Get-ChildItem -LiteralPath (Join-Path $repository 'i18n') -Directory)) {
        $tag = $directory.Name
        $offered = @($InstallerLanguages.Keys) -ccontains $tag
        $english = @($EnglishInSetup.Keys) -ccontains $tag
        Assert-True ($offered -or $english) "i18n\$tag is in neither table of installer_messages.ps1"
    }
}

Test-Case 'a_check_only_run_writes_nothing' {
    $here = Join-Path $scratch 'check only'
    New-Item -ItemType Directory -Path $here | Out-Null
    $generator = Join-Path $scripts 'installer_messages.ps1'
    Push-Location -LiteralPath $here
    try {
        & $generator -I18nDir (Join-Path $repository 'i18n') | Out-Null
        Assert-Throws { & $generator -I18nDir (Join-Path $repository 'i18n') -Out 'x.inc' } '^usage: installer_messages\.ps1'
        Assert-Throws { & $generator -I18nDir (Join-Path $repository 'i18n') -InnoDir $here } '^usage: installer_messages\.ps1'
    } finally {
        Pop-Location
    }
    Assert-Equal 0 @(Get-ChildItem -LiteralPath $here -Force).Count 'files written'
}

Test-Case 'dependents_are_read_from_both_blocks_whatever_their_extension' {
    $text = @(
        'Microsoft (R) COFF/PE Dumper Version 14.44.35211.0', '', '',
        'Dump of file C:\build\garim-app.exe', '', 'File Type: EXECUTABLE IMAGE', '',
        '  Image has the following dependencies:', '',
        '    KERNEL32.dll', '    WINSPOOL.DRV', '    helper.exe', '',
        '  Image has the following delay load dependencies:', '',
        '    mf.dll', '    MFPlat.DLL', '',
        '  Summary', '', '        1000 .data', '        2000 .text'
    )
    Assert-Equal 'KERNEL32.dll,WINSPOOL.DRV,helper.exe,mf.dll,MFPlat.DLL' ((Get-DependentNames $text) -join ',') 'names'
    $withCr = @($text | ForEach-Object { "$_`r" })
    Assert-Equal 'KERNEL32.dll,WINSPOOL.DRV,helper.exe,mf.dll,MFPlat.DLL' ((Get-DependentNames $withCr) -join ',') 'names from CRLF'
    Assert-Equal 'WINSPOOL.DRV' ((Get-ImportOffenders (Get-DependentNames $text) @('helper.exe') 'host') -join ',') 'an unlisted .drv fails'
}

Test-Case 'the_names_beside_the_host_are_the_top_level_dlls' {
    $tree = New-FakeTree 'beside host'
    $list = Get-FakeStageList $tree 'x64'
    Assert-Equal 'onnxruntime.dll' ((Get-NamesBesideHost $list) -join ',') 'names'
}

Test-Case 'each_installed_binary_has_its_import_rule' {
    Assert-Equal 'host' (Get-ImportRule 'garim-app.exe') 'host'
    Assert-Equal 'onnxruntime' (Get-ImportRule 'onnxruntime.dll') 'onnxruntime'
    Assert-Equal 'filter' (Get-ImportRule 'filters\garim-camera-x86.dll') 'filter'
    Assert-Throws { Get-ImportRule 'other.dll' } 'no import rule'
    Assert-Throws { Get-ImportOffenders @('kernel32.dll') @() 'other' } 'unknown import rule'
}

Test-Case 'imports_outside_the_stage_and_windows_fail' {
    $imports = @('KERNEL32.dll', 'onnxruntime.dll', 'api-ms-win-crt-runtime-l1-1-0.dll',
        'ext-ms-win-ntuser-window-l1-1-0.dll', 'unknown.dll')
    $staged = @('onnxruntime.dll')
    Assert-Equal 'ext-ms-win-ntuser-window-l1-1-0.dll,unknown.dll' ((Get-ImportOffenders $imports $staged 'host') -join ',') 'offenders'
    Assert-Equal '' ((Get-ImportOffenders @('kernel32.dll', 'onnxruntime.dll') $staged 'host') -join ',') 'clean'
    Assert-Equal 'onnxruntime.dll' ((Get-ImportOffenders @('onnxruntime.dll') @() 'host') -join ',') 'not staged'
}

Test-Case 'a_host_importing_the_runtime_fails' {
    $offenders = Get-ImportOffenders @('KERNEL32.dll', 'VCRUNTIME140.dll', 'MSVCP140.dll') @('onnxruntime.dll') 'host'
    Assert-Equal 'VCRUNTIME140.dll,MSVCP140.dll' ($offenders -join ',') 'offenders'
}

Test-Case 'the_windows_names_used_are_listed' {
    $used = Get-UsedWindowsNames @('KERNEL32.dll', 'onnxruntime.dll', 'API-MS-WIN-CRT-HEAP-L1-1-0.dll', 'unknown.dll')
    Assert-Equal 'kernel32.dll,api-ms-win-crt-heap-l1-1-0.dll' ($used -join ',') 'used names'
    Assert-Equal '' ((Get-UsedWindowsNames @('onnxruntime.dll')) -join ',') 'none used'
    $network = @('KERNEL32.dll', 'CRYPT32.dll')
    Assert-Equal 'kernel32.dll,crypt32.dll' ((Get-UsedWindowsNames $network -Rule 'host') -join ',') 'a host lists its network names'
    Assert-Equal 'kernel32.dll' ((Get-UsedWindowsNames $network -Rule 'filter') -join ',') 'a filter does not'
    Assert-Equal 'kernel32.dll' ((Get-UsedWindowsNames $network) -join ',') 'no rule, as before'
}

Test-Case 'onnxruntime_may_import_only_the_installed_runtime' {
    $installed = @('VCRUNTIME140.dll', 'VCRUNTIME140_1.dll', 'MSVCP140.dll', 'MSVCP140_1.dll', 'KERNEL32.dll', 'dbghelp.dll')
    Assert-Equal '' ((Get-ImportOffenders $installed @('onnxruntime.dll') 'onnxruntime') -join ',') 'the four runtime names'
    Assert-Equal 'MSVCP140_2.dll' ((Get-ImportOffenders @('MSVCP140_2.dll', 'msvcp140.dll') @() 'onnxruntime') -join ',') 'another runtime name'
}

Test-Case 'an_unlisted_api_set_fails' {
    $imports = @('api-ms-win-core-synch-l1-2-0.dll', 'api-ms-win-core-winrt-l1-1-0.dll')
    Assert-Equal 'api-ms-win-core-winrt-l1-1-0.dll' ((Get-ImportOffenders $imports @() 'host') -join ',') 'host offenders'
    Assert-Equal 'api-ms-win-core-winrt-l1-1-0.dll' ((Get-ImportOffenders $imports @() 'filter') -join ',') 'filter offenders'
}

Test-Case 'only_the_host_may_import_the_updaters_network_dlls' {
    $network = @('crypt32.dll', 'bcrypt.dll', 'ws2_32.dll', 'CRYPT32.DLL', 'BCRYPT.DLL', 'WS2_32.dll', ' WS2_32.dll ')
    $imports = @('KERNEL32.dll') + $network + @('USER32.dll')
    Assert-Equal '' ((Get-ImportOffenders $imports @('onnxruntime.dll') 'host') -join ',') 'host offenders'
    $all = ($network | ForEach-Object { $_.Trim() }) -join ','
    Assert-Equal $all ((Get-ImportOffenders $imports @() 'onnxruntime') -join ',') 'onnxruntime offenders'
    Assert-Equal $all ((Get-ImportOffenders $imports @() 'filter') -join ',') 'filter offenders'
    foreach ($other in @('winhttp.dll', 'wininet.dll', 'dnsapi.dll', 'iphlpapi.dll', 'mswsock.dll', 'secur32.dll', 'ncrypt.dll')) {
        Assert-Equal $other ((Get-ImportOffenders @('KERNEL32.dll', $other) @('onnxruntime.dll') 'host') -join ',') "host offender $other"
    }
}

Test-Case 'a_filter_importing_the_runtime_fails' {
    $imports = @('KERNEL32.dll', 'VCRUNTIME140.dll', 'MSVCP140.dll', 'api-ms-win-crt-heap-l1-1-0.dll', 'ole32.dll')
    $staged = @('onnxruntime.dll')
    $offenders = Get-ImportOffenders $imports $staged 'filter'
    Assert-Equal 'VCRUNTIME140.dll,MSVCP140.dll,api-ms-win-crt-heap-l1-1-0.dll' ($offenders -join ',') 'offenders'
    Assert-Equal '' ((Get-ImportOffenders @('KERNEL32.dll', 'ole32.dll', 'ADVAPI32.dll') $staged 'filter') -join ',') 'clean'
    Assert-Equal 'onnxruntime.dll' ((Get-ImportOffenders @('onnxruntime.dll') $staged 'filter') -join ',') 'staged is not beside a filter'
}

Test-Case 'imported_functions_are_read_from_a_dumpbin_listing' {
    $text = @(
        'Microsoft (R) COFF/PE Dumper Version 14.44.35211.0', 'Copyright (C) Microsoft Corporation.  All rights reserved.', '', '',
        'Dump of file C:\build\garim-camera-x64.dll', '', 'File Type: DLL', '',
        '  Section contains the following imports:', '',
        '    KERNEL32.dll',
        '             180012000 Import Address Table',
        '             180015A58 Import Name Table',
        '                     0 time date stamp',
        '                     0 Index of first forwarder reference', '',
        '                         4E1 QueryPerformanceCounter',
        '                         5C8 SetWaitableTimer', '',
        '    OLEAUT32.dll',
        '             180012300 Import Address Table',
        '             180015D58 Import Name Table',
        '                     0 time date stamp',
        '                     0 Index of first forwarder reference', '',
        '                             Ordinal     6', '',
        '  Section contains the following delay load imports:', '',
        '    USER32.dll',
        '              00000001 Characteristics',
        '      0000000180020000 Address of HMODULE',
        '      0000000180020008 Import Address Table',
        '      000000018001F000 Import Name Table',
        '      000000018001F100 Bound Import Name Table',
        '      0000000000000000 Unload Import Name Table',
        '                     0 time date stamp', '',
        '      0000000180009ABC              1B2 GetShellWindow', '',
        '  Summary', '', '        1000 .data', '        2000 .text'
    )
    $expected = 'kernel32.dll!QueryPerformanceCounter,kernel32.dll!SetWaitableTimer,oleaut32.dll!#6,user32.dll!GetShellWindow'
    $names = @(Get-ImportedFunctionNames $text)
    Assert-Equal $expected ($names -join ',') 'names'
    $withCr = @($text | ForEach-Object { "$_`r" })
    Assert-Equal $expected (@(Get-ImportedFunctionNames $withCr) -join ',') 'names from CRLF'
    foreach ($word in 'Characteristics', 'HMODULE', 'Table', 'stamp', 'reference', 'Summary', '.data', '.text', 'Dump', 'garim-camera') {
        Assert-Equal '' (@($names | Where-Object { $_.Contains($word) }) -join ',') "a name with $word"
    }
    $start = @(
        'Dump of file C:\build\start_job_helper.exe', '',
        '  Section contains the following imports:', '',
        '    KERNEL32.dll',
        '             140012000 Import Address Table',
        '             140015A58 Import Name Table',
        '                     0 time date stamp',
        '                     0 Index of first forwarder reference', '',
        '                         E5 CreateProcessW', '',
        '  Summary'
    )
    Assert-Equal 'kernel32.dll!CreateProcessW' (@(Get-ImportedFunctionNames $start) -join ',') 'a process start'
    Assert-Equal 0 @(Get-ImportedFunctionNames @()).Count 'names in an empty listing'
    # A module's line ends the names of the module before it, blank line or not.
    $joined = @(
        '  Section contains the following imports:', '',
        '    KERNEL32.dll',
        '             180012000 Import Address Table',
        '                     0 Index of first forwarder reference', '',
        '                         4E1 QueryPerformanceCounter',
        '    ADVAPI32.dll',
        '             180012300 Import Address Table',
        '                     0 Index of first forwarder reference', '',
        '                          2B RegOpenKeyExW', '',
        '  Summary'
    )
    Assert-Equal 'kernel32.dll!QueryPerformanceCounter,advapi32.dll!RegOpenKeyExW' (@(Get-ImportedFunctionNames $joined) -join ',') 'two modules with no blank line between'
}

Test-Case 'a_filter_that_imports_a_process_start_is_refused' {
    $usual = @('kernel32.dll!QueryPerformanceCounter', 'kernel32.dll!SetWaitableTimer', 'ole32.dll!CoTaskMemAlloc',
        'advapi32.dll!RegOpenKeyExW', 'oleaut32.dll!#6')
    Assert-Equal '' (@(Get-FilterImportProblems $usual) -join ' | ') 'the usual list'
    foreach ($start in 'kernel32.dll!CreateProcessW', 'advapi32.dll!CreateProcessAsUserW',
        'api-ms-win-core-processthreads-l1-1-0.dll!CreateProcessA', 'shell32.dll!ShellExecuteExW', 'kernel32.dll!WinExec',
        'ntdll.dll!NtCreateUserProcess', 'ntdll.dll!ZwCreateUserProcess', 'ntdll.dll!RtlCreateUserProcess',
        'ntdll.dll!NtCreateProcessEx') {
        $problems = @(Get-FilterImportProblems ($usual + @($start)))
        Assert-Equal 1 $problems.Count "problems with $start"
        Assert-Equal "$start starts a process" $problems[0] "the problem with $start"
    }
    $empty = @(Get-FilterImportProblems @())
    Assert-Equal 1 $empty.Count 'problems with an empty list'
    Assert-Equal 'no imported function listed' $empty[0] 'the problem with an empty list'
    $noKernel32 = @(Get-FilterImportProblems @('ole32.dll!CoTaskMemAlloc', 'advapi32.dll!RegOpenKeyExW'))
    Assert-Equal 1 $noKernel32.Count 'problems without kernel32'
    Assert-Equal 'no kernel32.dll function listed' $noKernel32[0] 'the problem without kernel32'
    # Names that only resemble a start are not one.
    Assert-Equal '' (@(Get-ProcessStartImports @('ntdll.dll!NtCreateFile', 'ntdll.dll!NtCreateSection',
                'kernel32.dll!createprocessw', 'kernel32.dll!WinExecute', 'kernel32.dll!GetProcessId')) -join ',') 'look-alikes'
    Assert-Equal 'kernel32.dll!CreateProcessW,ntdll.dll!RtlCreateUserProcess' (@(Get-ProcessStartImports @('kernel32.dll!GetLastError',
                'kernel32.dll!CreateProcessW', 'ntdll.dll!RtlCreateUserProcess')) -join ',') 'the starts among others'
}

Test-Case 'the_import_rule_sees_every_function_through_the_callers_form' {
    # Every caller takes these functions' results with @(...), so each must
    # write its names one by one: an array written as one object would be
    # one element, and the rule would see one string.
    $listing = @(
        'Dump of file C:\build\garim-camera-x64.dll', '', 'File Type: DLL', '',
        '  Section contains the following imports:', '',
        '    KERNEL32.dll',
        '             180012000 Import Address Table',
        '             180015A58 Import Name Table',
        '                     0 time date stamp',
        '                     0 Index of first forwarder reference', '',
        '                         4E1 QueryPerformanceCounter',
        '                         5C8 SetWaitableTimer',
        '                         27A GetLastError',
        '                          E5 CreateProcessW', '',
        '  Summary', '', '        1000 .data'
    )
    $expected = @('kernel32.dll!QueryPerformanceCounter', 'kernel32.dll!SetWaitableTimer', 'kernel32.dll!GetLastError',
        'kernel32.dll!CreateProcessW')
    $names = @(Get-ImportedFunctionNames $listing)
    Assert-Equal 4 $names.Count 'names through @()'
    for ($i = 0; $i -lt 4; $i++) { Assert-Equal $expected[$i] $names[$i] "name $i" }
    Assert-Equal 0 @(Get-ImportedFunctionNames @('Dump of file C:\build\x.dll', '', 'File Type: DLL', '', '  Summary')).Count 'names in a listing with no sections'
    $problems = @(Get-FilterImportProblems @(Get-ImportedFunctionNames $listing))
    Assert-Equal 1 $problems.Count 'problems with the last of several kernel32 functions a start'
    Assert-Equal 'kernel32.dll!CreateProcessW starts a process' $problems[0] 'the problem'
    # Through the reader of a tool's output, as check_binaries.ps1 and
    # Assert-Imports call it: a stand-in for dumpbin that prints the listing.
    $listingFile = Join-Path $scratch 'imports listing.txt'
    Write-TestFile $listingFile (($listing -join "`r`n") + "`r`n")
    $tool = Join-Path $scratch 'fake dumpbin.cmd'
    Write-TestFile $tool ("@type `"$listingFile`"`r`n@exit 0`r`n")
    $read = @(Get-ImportedFunctions $tool 'filter.dll')
    Assert-Equal 4 $read.Count 'names read through a tool'
    for ($i = 0; $i -lt 4; $i++) { Assert-Equal $expected[$i] $read[$i] "name $i read through a tool" }
    $failing = Join-Path $scratch 'failing dumpbin.cmd'
    Write-TestFile $failing "@exit 1`r`n"
    Assert-Throws { Get-ImportedFunctions $failing 'filter.dll' } 'dumpbin /imports failed \(1\)'
}

# The lines of $Lines, from the file $Leaf under src\, that name a function
# of the host-start step (allowed only in host_start.*) or take the start
# wish (allowed only in frame_source.*), comments included, one by one on
# the pipeline. An unqualified call of start (the sources sit inside
# namespace garim) is the word start directly followed by "(" with no
# identifier character, ".", ">" or ":" before it, so begin_own_start(,
# va_start(, restart( and a member's .start( or ->start( are not one.
function Get-StartStepMentions([string]$Leaf, [string[]]$Lines) {
    if ($Leaf -eq 'host_start.cpp' -or $Leaf -eq 'host_start.h') { return }
    $needles = @('start_step', 'submit_start', 'run_start', 'run_queued', 'garim::start(', 'product_target(', 'read_machine_text(',
        'read_installed_host(')
    if ($Leaf -ne 'frame_source.cpp' -and $Leaf -ne 'frame_source.h') { $needles += 'take_start_wish(' }
    $hits = @()
    for ($i = 0; $i -lt $Lines.Count; $i++) {
        foreach ($needle in $needles) {
            if ($Lines[$i].Contains($needle)) { $hits += "${Leaf}:$($i + 1): $needle" }
        }
        if ($Lines[$i] -cmatch '(?<![A-Za-z0-9_.>:])start\(') { $hits += "${Leaf}:$($i + 1): start(" }
    }
    return $hits
}

Test-Case 'nothing_in_the_filter_calls_the_start_step' {
    # The shipped filter does not start the host (host_start.h says why).
    # The guard is the check of the built filters' imports (check_binaries.ps1,
    # Assert-Imports); this is the early notice, in the sources. The call is
    # added only once every condition in ADR-0019's list holds ("Note,
    # 2026-12-02"): with no value of Garim's to write, the call is the
    # switch, and every installation starts the host from the moment it
    # exists. Whoever changes this test to let the call in reads that list.
    $src = Join-Path $repository 'platform\windows\src'
    $files = @(Get-ChildItem -LiteralPath $src -File)
    Assert-True ($files.Count -gt 0) "no files under $src"
    $hits = @()
    foreach ($file in $files) { $hits += @(Get-StartStepMentions $file.Name (Read-SourceLines $file.FullName)) }
    Assert-Equal '' ($hits -join ' | ') 'mentions of the start step'
    foreach ($planted in 'product_start_step(now, gap, stamp, reason);', 'submit_start(request);', 'run_start(context);',
        'run_queued(instance, context);', 'garim::start(request);', 'source_.take_start_wish(run, epoch);',
        'const ProductTarget target = product_target();', 'read_machine_text(target.root, target.key, target.value, request);',
        'read_installed_host(target, drive_is_fixed, *request);',
        '  start(*request);', 'if (!start(request)) {') {
        Assert-Equal 1 @(Get-StartStepMentions 'filter.cpp' @('// a line', $planted)).Count "planted: $planted"
    }
    foreach ($other in 'begin_own_start(wait_, stamp);', 'settle_start(epoch, outcome, stamp);', 'va_start(args, format);',
        'restart();', 'timer.start();', 'timer->start();', '// a start (the first) of the host') {
        Assert-Equal 0 @(Get-StartStepMentions 'filter.cpp' @($other)).Count "not a call of start: $other"
    }
    Assert-Equal 0 @(Get-StartStepMentions 'frame_source.cpp' @('bool FrameSource::take_start_wish(uint64_t run) {')).Count 'the wish in its own file'
    Assert-Equal 0 @(Get-StartStepMentions 'host_start.cpp' @('StepOutcome start_step(')).Count 'the step in its own file'
}

# The body of the one C++ function in $Lines whose definition begins with
# $Signature (the return type and name as written, e.g. 'bool f('): the
# signature runs from that line through the first line that ends in "{",
# and the body is every line after it up to the first line that is exactly
# "}". Returned as one line: every run of white space one space, no space
# beside ( ) { } , or ;, trimmed, so that only the layout clang-format
# chooses is left out of a comparison; comments in the body stay in it.
# No such line, or more than one: an error.
function Get-CppFunctionBody([string[]]$Lines, [string]$Signature) {
    $starts = @(for ($i = 0; $i -lt $Lines.Count; $i++) {
            if ($Lines[$i].StartsWith($Signature, [StringComparison]::Ordinal)) { $i }
        })
    if ($starts.Count -ne 1) { throw "$($starts.Count) lines begin with '$Signature'" }
    $i = $starts[0]
    while ($i -lt $Lines.Count -and -not $Lines[$i].EndsWith('{')) { $i++ }
    $body = New-Object Collections.Generic.List[string]
    for ($i++; $i -lt $Lines.Count -and $Lines[$i] -cne '}'; $i++) { $body.Add($Lines[$i]) }
    if ($i -ge $Lines.Count) { throw "the body of '$Signature' has no closing line" }
    return ((($body -join ' ') -replace '\s+', ' ') -replace ' ?([(){},;]) ?', '$1').Trim()
}

Test-Case 'a_cpp_function_body_is_read_across_a_two_line_signature' {
    $lines = @('int before() {', '}', 'StepOutcome product_start_step(uint64_t now,',
        '                               Refusal &reason) noexcept {', '  int a = 1;  // one',
        '  if (a) {', '    a = 2 ;', '  }', '}', 'int after() {', '  return 0;', '}')
    Assert-Equal 'int a = 1;// one if(a){a = 2;}' (Get-CppFunctionBody $lines 'StepOutcome product_start_step(') 'the body'
    Assert-Throws { Get-CppFunctionBody $lines 'bool missing(' } '0 lines begin with'
    Assert-Throws { Get-CppFunctionBody ($lines + $lines) 'int after(' } '2 lines begin with'
    Assert-Throws { Get-CppFunctionBody @('int open() {', '  return 0;') 'int open(' } 'no closing line'
}

# The body of $Signature in host_start.cpp is $Expected, and every planted
# body (the lines of a whole function) differs from it.
function Assert-ProductBody([string]$Test, [string]$Signature, [string]$Expected, [object[]]$Planted) {
    $hint = "$Test`: a legitimate change of the function changes the expected body in this test in the same commit"
    foreach ($lines in $Planted) {
        $body = Get-CppFunctionBody ([string[]]$lines) $Signature
        Assert-True ($body -cne $Expected) "$Test`: a planted body passed: $body"
    }
    $real = Get-CppFunctionBody (Read-SourceLines (Join-Path $repository 'platform\windows\src\host_start.cpp')) $Signature
    Assert-Equal $Expected $real $hint
}

# These three bodies are what no test runs of the product's step: which
# read, which submit and which words it hands to start_step. The texts are
# an early notice in the sources, as the .iss tests are, not a run.
Test-Case 'the_product_read_is_one_call_of_the_whole_read' {
    $signature = 'bool product_read_path('
    $head = 'bool product_read_path(void *, StartRequest &request) noexcept {'
    $call = '  return garim::read_installed_host(garim::product_target(),'
    $tail = '                                    garim::drive_is_fixed, request);'
    Assert-ProductBody 'the_product_read_is_one_call_of_the_whole_read' $signature `
        'return garim::read_installed_host(garim::product_target(),garim::drive_is_fixed,request);' @(
        , @($head, '  return garim::read_installed_host(garim::other_target(),', $tail, '}')
        , @($head, '  _wgetenv(L"ProgramFiles");', $call, $tail, '}')
        , @($head, '  return true;', '}')
        , @($head, $call, $tail, '  log_read(request);', '}')
        , @($head, '  return read_installed_host(product_target(), drive_is_fixed, request);', '}')
        , @($head, '  return garim::read_other_host(garim::product_target(),', $tail, '}'))
}

Test-Case 'the_product_submit_is_one_call_of_submit_start' {
    $signature = 'bool product_submit('
    $head = 'bool product_submit(void *, StartRequest *request) noexcept {'
    Assert-ProductBody 'the_product_submit_is_one_call_of_submit_start' $signature 'return submit_start(request);' @(
        , @($head, '  return run_start_now(request);', '}')
        , @($head, '  log_start(request);', '  return submit_start(request);', '}')
        , @($head, '  return true;', '}'))
}

Test-Case 'the_product_step_is_the_body_it_is_today' {
    $signature = 'StepOutcome product_start_step('
    $expected = 'TokenFacts token{nullptr,0};const TokenCloser closer{token};FactSource facts = token_fact_source(token);' +
        'facts.session = open_and_read_session;const StartDeps deps{facts,nullptr,product_read_path,product_submit};' +
        'const StepOutcome outcome = start_step(now,gap_ticks,g_start_pacing,g_start_under_way,deps,stamp,reason);' +
        '#ifndef NDEBUG if(outcome != StepOutcome::NotYet){debug_log(L"host start: outcome %d,refusal %d",' +
        'static_cast<int>(outcome),static_cast<int>(reason));}#endif return outcome;'
    $head = @('StepOutcome product_start_step(uint64_t now, uint64_t gap_ticks,',
        '                               uint64_t &stamp, Refusal &reason) noexcept {',
        '  TokenFacts token{nullptr, 0};', '  const TokenCloser closer{token};',
        '  FactSource facts = token_fact_source(token);', '  facts.session = open_and_read_session;')
    $call = @('  const StepOutcome outcome = start_step(',
        '      now, gap_ticks, g_start_pacing, g_start_under_way, deps, stamp, reason);')
    $debug = @('#ifndef NDEBUG', '  if (outcome != StepOutcome::NotYet) {',
        '    debug_log(L"host start: outcome %d, refusal %d", static_cast<int>(outcome),',
        '              static_cast<int>(reason));', '  }', '#endif', '  return outcome;', '}')
    $deps = '  const StartDeps deps{facts, nullptr, product_read_path, product_submit};'
    $other = @('  const StartDeps again{facts, nullptr, other_read, product_submit};',
        '  start_step(now, gap_ticks, g_start_pacing, g_start_under_way, again, stamp, reason);')
    Assert-ProductBody 'the_product_step_is_the_body_it_is_today' $signature $expected @(
        , ($head[0..1] + @('  return StepOutcome::NotYet;', '}'))
        , ($head + @('  const StartDeps deps{facts, nullptr, other_read, product_submit};') + $call + $debug)
        , ($head + @('  const StartDeps deps{facts, nullptr, product_read_path, other_submit};') + $call + $debug)
        , ($head + @($deps) + @('  const StepOutcome outcome = start_step(',
                '      now, gap_ticks, g_start_pacing, g_other_word, deps, stamp, reason);') + $debug)
        , ($head + @('  const auto product_read_path = other_read;', $deps) + $call + $debug)
        , ($head + @($deps) + $call + $debug[0..1] + $other + $debug[2..7]))
}

# What the lines before the first #include of a source file say about the
# code it adapts: Paths, every platform/windows/LICENSES/<name> its comment
# lines name (a name does not end in a full stop, so a sentence's own is not
# taken); Dated, whether the line "// Adapted for Garim on 2026-11-30." is
# there with only "// Changed on YYYY-MM-DD: ..." comment lines after it;
# Installed, the lines that name the installed place: licenses\ in any
# letter case (Windows paths ignore case; an address has no backslash), or
# licenses/ in small letters at the start of the line or after a space, a
# backtick, a quote, ( or <, so neither the repository's LICENSES/ nor an
# address such as gnu.org's /licenses/ counts.
# Spdx, the first line trimmed ('' when there is none); Text, the comment
# lines before the first #include without their // and the whitespace after
# it, trimmed, blank ones dropped, joined with single spaces, so that a
# sentence is found however it is wrapped.
# A trailing CR (or space) on a line is ignored.
function Get-AdaptationNotice([string[]]$Lines) {
    $paths = New-Object Collections.Generic.List[string]
    $installed = New-Object Collections.Generic.List[string]
    $text = New-Object Collections.Generic.List[string]
    $dated = $false
    foreach ($raw in $Lines) {
        $line = $raw.TrimEnd()
        if ($line.StartsWith('#include', [StringComparison]::Ordinal)) { break }
        if ($line -match 'licenses\\' -or $line -cmatch '(^|[\s`''"(<])licenses/') { $installed.Add($line) }
        if (-not $line.StartsWith('//', [StringComparison]::Ordinal)) { continue }
        $words = $line.Substring(2).Trim()
        if ($words -ne '') { $text.Add($words) }
        foreach ($match in [regex]::Matches($line, 'platform/windows/LICENSES/[A-Za-z0-9._-]*[A-Za-z0-9_-]')) {
            $paths.Add($match.Value)
        }
        if ($line -ceq '// Adapted for Garim on 2026-11-30.') { $dated = $true }
        elseif ($dated -and $line -cnotmatch '^// Changed on [0-9]{4}-[0-9]{2}-[0-9]{2}: ') { $dated = $false }
    }
    $spdx = ''
    if ($Lines.Count -gt 0) { $spdx = $Lines[0].Trim() }
    return [pscustomobject]@{
        Paths = $paths.ToArray(); Dated = $dated; Installed = $installed.ToArray(); Spdx = $spdx; Text = $text -join ' '
    }
}

# The sentence both adapted files hold: the licence version under which
# Garim takes the adapted code, as their five comment lines read joined.
$AdaptedCodeFooting = @(
    'Garim takes the adapted code under version 3 of the GNU Lesser General',
    'Public License, as "any later version" allows, and conveys it in this',
    'GPL-3.0-or-later program with none of that version''s additional',
    'permissions (GPL-3.0 section 7); version 3''s text is',
    'platform/windows/LICENSES/LGPL-3.0-or-later.txt.'
) -join ' '

function Assert-AdaptationNotice([string[]]$Lines, [string]$Expected, [string]$Expected3, [string]$What) {
    $notice = Get-AdaptationNotice $Lines
    Assert-Equal "$Expected|$Expected3" (@($notice.Paths) -join '|') "${What}: licence paths in the header"
    Assert-Equal '// SPDX-License-Identifier: GPL-3.0-or-later AND LGPL-2.1-or-later' $notice.Spdx "${What}: first line"
    Assert-True ($notice.Text.Contains($AdaptedCodeFooting)) "${What}: no sentence '$AdaptedCodeFooting' in the header"
    Assert-True $notice.Dated "${What}: no line '// Adapted for Garim on 2026-11-30.' ending the header"
    Assert-Equal '' (@($notice.Installed) -join ' | ') "${What}: header lines naming the installed place"
}

Test-Case 'the_adapted_files_name_the_lgpl_texts_the_footing_and_the_date' {
    $src = Join-Path $repository 'platform\windows\src'
    foreach ($leaf in 'filter.cpp', 'media_types.cpp') {
        $lines = Read-SourceLines (Join-Path $src $leaf)
        Assert-AdaptationNotice $lines $LgplText $Lgpl3Text $leaf
        Assert-AdaptationNotice @($lines | ForEach-Object { $_ + "`r" }) $LgplText $Lgpl3Text "$leaf with CR"
    }
    $twice = Get-AdaptationNotice @('// platform/windows/LICENSES/LGPL-2.1-or-later.txt and',
        '// platform/windows/LICENSES/LGPL-2.1-or-later.txt', '#include "a.h"')
    Assert-True ((@($twice.Paths) -join '|') -cne "$LgplText|$Lgpl3Text") 'planted: the 2.1 path twice'
    $rewrapped = @('// SPDX-License-Identifier: GPL-3.0-or-later', '//',
        '// Garim takes the adapted code under version 3 of the',
        '//   GNU Lesser General Public License, as "any later version" allows, and',
        '// conveys it in this GPL-3.0-or-later program with none of that',
        '// version''s additional permissions (GPL-3.0 section 7); version 3''s text',
        '// is platform/windows/LICENSES/LGPL-3.0-or-later.txt.', '#include "a.h"')
    Assert-True ((Get-AdaptationNotice $rewrapped).Text.Contains($AdaptedCodeFooting)) 'planted: the sentence wrapped elsewhere'
    $changed = [string[]]$rewrapped.Clone()
    $changed[2] = $changed[2].Replace('Garim takes', 'Garim took')
    Assert-True (-not (Get-AdaptationNotice $changed).Text.Contains($AdaptedCodeFooting)) 'planted: one changed word'
    $notAnd = (Get-AdaptationNotice $rewrapped).Spdx
    Assert-True ($notAnd -cne '// SPDX-License-Identifier: GPL-3.0-or-later AND LGPL-2.1-or-later') "planted: first line '$notAnd'"
    $after = @('// SPDX-License-Identifier: GPL-3.0-or-later', '#include "a.h"') + $rewrapped[2..6]
    Assert-True (-not (Get-AdaptationNotice $after).Text.Contains($AdaptedCodeFooting)) 'planted: the sentence after #include'
    Assert-Equal '' (Get-AdaptationNotice @()).Spdx 'planted: no lines'
    $planted = Get-AdaptationNotice @('// The text is platform/windows/LICENSES/Other-1.0.txt.', '//',
        '// Adapted for Garim on 2026-11-30.', '', '#include "a.h"', '// platform/windows/LICENSES/After.txt')
    Assert-Equal 'platform/windows/LICENSES/Other-1.0.txt' (@($planted.Paths) -join '|') 'planted: another path'
    Assert-True $planted.Dated 'planted: dated'
    Assert-True (-not (Get-AdaptationNotice @('// Adapted for Garim.', '#include "a.h"')).Dated) 'planted: no dated line'
    Assert-True (Get-AdaptationNotice @('// Adapted for Garim on 2026-11-30.', '// Changed on 2027-01-02: why.')).Dated `
        'planted: a changed line after it'
    Assert-True (-not (Get-AdaptationNotice @('// Adapted for Garim on 2026-11-30.', '// Something else.')).Dated) `
        'planted: another line after it'
    # The two addresses are joined so that this file does not hold them
    # (the_gating_tests_fetch_nothing_from_the_internet).
    $counted = @('// as licenses\LGPL-2.1-or-later.txt', '// or licenses/LGPL-2.1-or-later.txt',
        '// under Licenses\ beside the GPL text', '// installed as `licenses/LGPL-2.1-or-later.txt`')
    $places = $counted + @(('// see <https:' + '//www.gnu.org/licenses/>.'),
        '// platform/windows/LICENSES/LGPL-2.1-or-later.txt', ('// https:' + '//www.gnu.org/licenses/LGPL'))
    $installed = @((Get-AdaptationNotice $places).Installed)
    Assert-Equal 4 $installed.Count 'planted: lines naming the installed place'
    Assert-Equal ($counted -join '|') ($installed -join '|') 'planted: the lines naming the installed place'
}

# Only the two files that hold adapted libdshowcapture code name the LGPL
# in their SPDX line; every other source of the filter, the probe and the
# tests is Garim's own.
Test-Case 'only_the_adapted_files_are_labelled_lgpl' {
    $windows = Join-Path $repository 'platform\windows'
    $extensions = @('.cpp', '.h', '.rc', '.in', '.def', '.rs')
    $labelled = 0
    $lgpl = @()
    foreach ($dir in 'src', 'probe', 'tests') {
        foreach ($file in @(Get-ChildItem -LiteralPath (Join-Path $windows $dir) -Recurse -File)) {
            if ($extensions -notcontains $file.Extension) { continue }
            $first = (Read-SourceLines $file.FullName)[0]
            if (-not $first.Contains('SPDX-License-Identifier')) { continue }
            $labelled++
            if ($first.Contains('LGPL')) { $lgpl += $file.FullName.Substring($windows.Length + 1) }
        }
    }
    Assert-True ($labelled -ge 30) "only $labelled files under src, probe and tests carry an SPDX line"
    Assert-Equal 'src\filter.cpp|src\media_types.cpp' (@($lgpl | Sort-Object) -join '|') 'files labelled LGPL'
}

# The strings of $Wanted that the one line of $Lines naming both
# libdshowcapture and platform/windows/src/filter.cpp (THIRD_PARTY.md's row
# for the adapted functions) does not contain, compared ordinally; or one
# message when there is not exactly one such line.
function Get-MissingInAdaptedRow([string[]]$Lines, [string[]]$Wanted) {
    $rows = @($Lines | Where-Object { $_.Contains('libdshowcapture') -and $_.Contains('platform/windows/src/filter.cpp') })
    if ($rows.Count -ne 1) { return @("$($rows.Count) rows name libdshowcapture and filter.cpp") }
    return @($Wanted | Where-Object { -not $rows[0].Contains($_) })
}

Test-Case 'third_party_names_both_lgpl_texts' {
    $wanted = @($LgplText, $Lgpl3Text, $LgplTextInstalled, $Lgpl3TextInstalled, 'GPL-3.0-or-later AND LGPL-2.1-or-later')
    $lines = Read-SourceLines (Join-Path $repository 'THIRD_PARTY.md')
    Assert-Equal '' (@(Get-MissingInAdaptedRow $lines $wanted) -join ' | ') 'THIRD_PARTY.md row of the adapted functions lacks'
    $row = '| platform/windows/src/filter.cpp | libdshowcapture | platform/windows/LICENSES/LGPL-2.1-or-later.txt |'
    Assert-Equal 'platform/windows/LICENSES/LGPL-3.0-or-later.txt' `
        (@(Get-MissingInAdaptedRow @('# x', $row) @('platform/windows/LICENSES/LGPL-2.1-or-later.txt',
                    'platform/windows/LICENSES/LGPL-3.0-or-later.txt')) -join '|') 'planted: a row without the 3.0 path'
    Assert-Equal '2 rows name libdshowcapture and filter.cpp' (@(Get-MissingInAdaptedRow @($row, $row) @('x')) -join '|') `
        'planted: two rows'
    Assert-Equal '0 rows name libdshowcapture and filter.cpp' (@(Get-MissingInAdaptedRow @('# x', '| other |') @('x')) -join '|') `
        'planted: no row'
}

# The first difference between upstream's quoted notice $Quoted and the
# lines before the first #include of $Lines, or '' when the notice is there
# line for line. Its first line must occur exactly once in that header. A
# trailing CR (or space) on a line is ignored.
function Get-QuotedNoticeDifference([string[]]$Lines, [string[]]$Quoted) {
    $header = New-Object Collections.Generic.List[string]
    foreach ($raw in $Lines) {
        $line = $raw.TrimEnd()
        if ($line.StartsWith('#include', [StringComparison]::Ordinal)) { break }
        $header.Add($line)
    }
    $starts = @(for ($i = 0; $i -lt $header.Count; $i++) { if ($header[$i] -ceq $Quoted[0]) { $i } })
    if ($starts.Count -ne 1) { return "the line '$($Quoted[0])' is in the header $($starts.Count) times" }
    $start = $starts[0]
    if ($start + $Quoted.Count -gt $header.Count) { return "the header ends before the quoted notice does" }
    for ($i = 0; $i -lt $Quoted.Count; $i++) {
        if ($header[$start + $i] -cne $Quoted[$i]) {
            return "header line $($start + $i + 1): expected '$($Quoted[$i])', got '$($header[$start + $i])'"
        }
    }
    return ''
}

Test-Case 'the_adapted_files_quote_upstreams_notice_unchanged' {
    $quoted = @(
        '//   Copyright (C) 2023 Lain Bailey <lain@obsproject.com>',
        '//',
        '//   This library is free software; you can redistribute it and/or',
        '//   modify it under the terms of the GNU Lesser General Public',
        '//   License as published by the Free Software Foundation; either',
        '//   version 2.1 of the License, or (at your option) any later version.',
        '//',
        '//   This library is distributed in the hope that it will be useful,',
        '//   but WITHOUT ANY WARRANTY; without even the implied warranty of',
        '//   MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the GNU',
        '//   Lesser General Public License for more details.',
        '//',
        '//   You should have received a copy of the GNU Lesser General Public',
        '//   License along with this library; if not, write to the Free Software',
        '//   Foundation, Inc., 51 Franklin Street, Fifth Floor, Boston, MA  02110-1301',
        '//   USA'
    )
    $src = Join-Path $repository 'platform\windows\src'
    foreach ($leaf in 'filter.cpp', 'media_types.cpp') {
        $lines = Read-SourceLines (Join-Path $src $leaf)
        Assert-Equal '' (Get-QuotedNoticeDifference $lines $quoted) "$leaf quotes upstream's notice"
        Assert-Equal '' (Get-QuotedNoticeDifference @($lines | ForEach-Object { $_ + "`r" }) $quoted) "$leaf with CR"
    }
    $intact = @('// whose header reads:', '//') + $quoted + @('', '#include "a.h"')
    Assert-Equal '' (Get-QuotedNoticeDifference $intact $quoted) 'planted: intact'
    $changed = [string[]]$intact.Clone()
    $changed[4] = $changed[4].Replace('free software', 'fine software')
    Assert-True ((Get-QuotedNoticeDifference $changed $quoted) -like 'header line 5:*') 'planted: one changed word'
    Assert-True ((Get-QuotedNoticeDifference $intact[0..9] $quoted) -like '*ends before*') 'planted: truncated'
    Assert-True ((Get-QuotedNoticeDifference (@($quoted[0]) + $intact) $quoted) -like '* 2 times') 'planted: twice'
    Assert-True ((Get-QuotedNoticeDifference @('// none', '#include "a.h"') $quoted) -like '* 0 times') 'planted: missing'
}

# Each line of $Lines that begins with $Signature, as (Line, Marked): Marked
# when the contiguous // lines directly above it hold the line that asks a
# change to the function to add a dated line. A trailing CR is ignored.
function Get-AdaptedFunctionMarks([string[]]$Lines, [string]$Signature) {
    $wanted = '// A change to this function adds a dated line under "Adapted for Garim on".'
    for ($i = 0; $i -lt $Lines.Count; $i++) {
        if (-not $Lines[$i].StartsWith($Signature, [StringComparison]::Ordinal)) { continue }
        $marked = $false
        for ($j = $i - 1; $j -ge 0; $j--) {
            $line = $Lines[$j].TrimEnd()
            if (-not $line.StartsWith('//', [StringComparison]::Ordinal)) { break }
            if ($line -ceq $wanted) { $marked = $true }
        }
        [pscustomobject]@{ Line = $i + 1; Marked = $marked }
    }
}

Test-Case 'each_adapted_function_says_a_change_adds_its_date' {
    $src = Join-Path $repository 'platform\windows\src'
    $adapted = @{
        'STDMETHODIMP Filter::Pin::Get(' = 'filter.cpp'
        'STDMETHODIMP Filter::Pin::QuerySupported(' = 'filter.cpp'
        'void fill_stream_caps(' = 'media_types.cpp'
    }
    foreach ($signature in $adapted.Keys) {
        $leaf = $adapted[$signature]
        $found = @(Get-AdaptedFunctionMarks (Read-SourceLines (Join-Path $src $leaf)) $signature)
        Assert-Equal 1 $found.Count "definitions of $signature in $leaf"
        Assert-True $found[0].Marked "${leaf}:$($found[0].Line): no dated-change line above $signature"
    }
    $line = '// A change to this function adds a dated line under "Adapted for Garim on".'
    $planted = @($line, 'void other() {}', '// Adapted from x.', 'void fill_stream_caps(Format f) {',
        '// Adapted from y.', $line, 'void fill_stream_caps(int) {')
    foreach ($form in 'LF', 'CR') {
        $lines = $planted
        if ($form -eq 'CR') { $lines = @($planted | ForEach-Object { $_ + "`r" }) }
        $marks = @(Get-AdaptedFunctionMarks $lines 'void fill_stream_caps(')
        Assert-Equal 'False|True' (@($marks | ForEach-Object { $_.Marked }) -join '|') "planted ($form): marks"
    }
}

Test-Case 'the_required_runtime_is_the_linker_of_onnxruntime' {
    $pe = Join-Path $scratch 'fake onnxruntime.dll'
    Write-FakePe $pe 14 44 | Out-Null
    $runtime = Get-RuntimeMin $pe
    Assert-True ($runtime.Major -is [int] -and $runtime.Minor -is [int]) 'two integers'
    Assert-Equal '14.44' "$($runtime.Major).$($runtime.Minor)" 'required runtime'
    Write-FakePe $pe 14 40 | Out-Null
    Assert-Equal 40 (Get-RuntimeMin $pe).Minor 'the floor itself is accepted'
}

Test-Case 'a_runtime_below_the_floor_or_of_another_major_stops_packaging' {
    $pe = Join-Path $scratch 'floor onnxruntime.dll'
    Write-FakePe $pe 14 4 | Out-Null
    Assert-Throws { Get-RuntimeMin $pe } 'not 14\.40 or later; a person must look'
    Write-FakePe $pe 14 39 | Out-Null
    Assert-Throws { Get-RuntimeMin $pe } 'a person must look'
    Write-FakePe $pe 15 0 | Out-Null
    Assert-Throws { Get-RuntimeMin $pe } 'a person must look'
}

Test-Case 'the_compiler_defines_name_every_input' {
    $defines = Get-IsccDefines '0.1.0' 'arm64' 'C:\stage dir\Garim' 14 44 'C:\m.inc' $false
    Assert-Equal ('/DAppVersion=0.1.0|/DArch=arm64|/DStageDir=C:\stage dir\Garim|' +
        '/DRuntimeMinMajor=14|/DRuntimeMinMinor=44|/DMessagesFile=C:\m.inc') ($defines -join '|') 'release defines'
    $test = Get-IsccDefines '0.1.0-test' 'x64' 'C:\s' 14 44 'C:\m.inc' $true
    Assert-Equal '/DTestHooks=1' $test[-1] 'test hooks last'
    Assert-Equal 0 @($defines | Where-Object { $_ -like '/DRuntimeMin=*' }).Count 'no one-string runtime'
}

Test-Case 'package_checks_the_sentences_without_inno_and_generates_with_it' {
    # Invoke-Package reaches the generator only after its import checks,
    # which need dumpbin, so its two calls are held by their text: without
    # Inno Setup (-NoCompile) the sentences are only checked; with it the
    # include is written against the compiler's own directory.
    $lines = @((Read-SourceLines (Join-Path $scripts 'package.ps1')) | ForEach-Object { $_.Trim() })
    Assert-Equal 2 @($lines | Where-Object { $_.StartsWith('& $generator', [StringComparison]::Ordinal) }).Count 'calls of the generator'
    $assigned = @(for ($i = 0; $i -lt $lines.Count; $i++) { if ($lines[$i].StartsWith('$generator = ', [StringComparison]::Ordinal)) { $i } })
    Assert-Equal 1 $assigned.Count 'lines assigning $generator'
    $at = -1
    for ($i = $assigned[0] + 1; $i -lt $lines.Count; $i++) { if ($lines[$i] -ceq 'if ($NoCompile) {') { $at = $i; break } }
    Assert-True ($at -gt 0) 'an if ($NoCompile) { after $generator is assigned'
    $check = $lines[$at + 1]
    Assert-True ($check.StartsWith('& $generator -I18nDir ', [StringComparison]::Ordinal)) "the -NoCompile branch: $check"
    Assert-True (-not ($check.Contains('-Out') -or $check.Contains('-InnoDir'))) "the -NoCompile branch writes an include: $check"
    Assert-Equal '} else {' $lines[$at + 2] 'the line after the -NoCompile call'
    $generate = $lines[$at + 3]
    Assert-True ($generate.StartsWith('& $generator -I18nDir ', [StringComparison]::Ordinal)) "the compile branch: $generate"
    foreach ($needed in '-InnoDir (Split-Path -Parent $iscc)', '-Out $messages') {
        Assert-True ($generate.Contains($needed)) "the compile branch lacks '$needed': $generate"
    }
    Assert-Equal '}' $lines[$at + 4] 'the end of the branches'
}

Test-Case 'iscc_is_not_given_a_class_id' {
    # garim.iss holds the class id itself and refuses a build given one.
    foreach ($testHooks in $false, $true) {
        $defines = Get-IsccDefines '0.1.0' 'x64' 'C:\s' 14 44 'C:\m.inc' $testHooks
        Assert-Equal 0 @($defines | Where-Object { $_ -like '/DClsid*' }).Count "defines naming Clsid, test hooks $testHooks"
    }
}

Test-Case 'replace_native_is_refused_without_test_hooks' {
    Assert-Throws {
        & (Join-Path $scripts 'package.ps1') -Arch x64 -Version 0.1.0 -HostExe a -OnnxRuntime b -Filters c -OutDir d -NoCompile `
            -SourceUrl 'https://example.invalid/garim' -ReplaceNative 'stub.dll'
    } 'ReplaceNative is allowed only with -TestHooks'
    Assert-Equal 'garim-camera-arm64x.dll' (Get-NativeFilterName 'arm64') 'arm64 native filter'
    Assert-Equal 'garim-camera-x64.dll' (Get-NativeFilterName 'x64') 'x64 native filter'
}

Test-Case 'the_linker_version_is_read_only_from_a_pe_file' {
    $pe = Join-Path $scratch 'fake pe.dll'
    $bytes = Write-FakePe $pe 14 41
    $linker = Get-PeLinkerVersion $pe
    Assert-Equal '14.41' "$($linker.Major).$($linker.Minor)" 'linker version'

    $text = Join-Path $scratch 'not a pe.dll'
    [IO.File]::WriteAllText($text, ('not a program ' * 20), $utf8)
    Assert-Throws { Get-PeLinkerVersion $text } 'not a PE file'
    $bytes[0x81] = 0x00
    $badSignature = Join-Path $scratch 'bad signature.dll'
    [IO.File]::WriteAllBytes($badSignature, $bytes)
    Assert-Throws { Get-PeLinkerVersion $badSignature } 'no PE signature'
}

Test-Case 'the_clsid_is_read_from_the_transport_header' {
    $header = Read-SourceLines (Join-Path $repository 'platform\windows\src\garim_transport.h')
    Assert-Equal '{D75DA6C3-A8AB-4E26-A7D9-52FCAD776E24}' (Get-TransportClsid $header) 'CLSID'
    $withCr = @($header | ForEach-Object { "$_`r" })
    Assert-Equal '{D75DA6C3-A8AB-4E26-A7D9-52FCAD776E24}' (Get-TransportClsid $withCr) 'CLSID from CRLF lines'
    Assert-Throws { Get-TransportClsid @('#define OTHER 1') } 'GARIM_CAMERA_CLSID_TEXT not found'
}

# --- check_install.ps1's comparisons ---

Test-Case 'the_expected_files_are_the_list_and_the_uninstallers_two' {
    $expected = Get-ExpectedFiles @('garim-app.exe', "filters\garim-camera-x86.dll`r", '', 'licenses\LICENSE')
    Assert-Equal 'garim-app.exe|filters\garim-camera-x86.dll|licenses\LICENSE|unins000.exe|unins000.dat' ($expected -join '|') 'expected'
}

Test-Case 'a_file_set_reports_missing_and_extra_without_case' {
    $same = Compare-FileSet @('A.exe', 'filters\b.dll') @('a.EXE', 'FILTERS\B.dll')
    Assert-Equal 0 ($same.Missing.Count + $same.Extra.Count) 'equal without case'
    $set = Compare-FileSet @('a.exe', 'b.dll', 'unins000.dat') @('a.exe', 'c.tmp', 'unins000.dat')
    Assert-Equal 'b.dll' ($set.Missing -join ',') 'missing'
    Assert-Equal 'c.tmp' ($set.Extra -join ',') 'extra'
    $empty = Compare-FileSet @('a.exe') @()
    Assert-Equal 'a.exe' ($empty.Missing -join ',') 'nothing installed'
}

Test-Case 'an_inherited_directory_with_an_allowed_owner_passes' {
    foreach ($owner in 'BA', 'SY', 'S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464') {
        $sddl = "O:${owner}D:AI(A;OICIID;FA;;;SY)(A;OICIID;FA;;;BA)(A;OICIIOID;GA;;;CO)(A;OICIID;0x1200a9;;;BU)"
        Assert-Equal '' (Get-AclProblem $sddl) "owner $owner"
    }
    Assert-Equal '' (Get-AclProblem 'O:BAD:AI(D;OICI;FA;;;WD)(A;OICIID;FA;;;BA)') 'a non-inherited deny entry is no problem'
    Assert-Equal '' (Get-AclProblem 'O:BAD:AI(XD;OICI;FA;;;WD;(Member_of {SID(BU)}))(OD;;FA;bf967aba-0de6-11d0-a285-00aa003049e2;;WD)(A;OICIID;FA;;;BA)') 'own callback and object deny entries'
    Assert-Equal '' (Get-AclProblem 'O:BAD:AI(XD;OICIID;FA;;;WD;(Member_of {SID(BA)} || Member_of {SID(BU)}))(A;OICIID;FA;;;BA)') 'an inherited callback deny entry with nested parentheses'
}

Test-Case 'a_program_files_child_as_windows_makes_it_passes' {
    # The entries a directory made under C:\Program Files inherits, as
    # Get-Acl shows them (with the group), for each allowed owner.
    $ti = 'S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464'
    $dacl = "D:AI(A;ID;FA;;;$ti)(A;CIIOID;GA;;;$ti)(A;ID;0x1301bf;;;SY)(A;OICIIOID;GA;;;SY)(A;ID;0x1301bf;;;BA)" +
        '(A;OICIIOID;GA;;;BA)(A;ID;0x1200a9;;;BU)(A;OICIIOID;GXGR;;;BU)(A;OICIIOID;GA;;;CO)(A;ID;0x1200a9;;;AC)' +
        '(A;OICIIOID;GXGR;;;AC)(A;ID;0x1200a9;;;S-1-15-2-2)(A;OICIIOID;GXGR;;;S-1-15-2-2)'
    foreach ($owner in 'BA', 'SY', $ti) {
        Assert-Equal '' (Get-AclProblem "O:${owner}G:SY$dacl") "owner $owner with a group"
        Assert-Equal '' (Get-AclProblem "O:$owner$dacl") "owner $owner"
    }
}

Test-Case 'an_inherited_grant_beyond_read_and_execute_fails' {
    Assert-True ((Get-AclProblem 'O:BAD:AI(A;OICIID;FA;;;WD)') -match 'grants WD more') 'Everyone full control, inherited'
    Assert-True ((Get-AclProblem 'O:BAD:AI(A;OICIID;FA;;;BA)(A;OICIID;GA;;;CO)') -match 'grants CO more') 'CREATOR OWNER on an entry that is not inherit-only'
    Assert-True ((Get-AclProblem 'O:BAD:AI(A;OICIID;FA;;;BA)(A;OICIID;0x1301bf;;;BU)') -match 'grants BU more') 'Users modify'
    Assert-True ((Get-AclProblem 'O:BAD:AI(A;OICIID;FA;;;BA)(A;OICIIOID;GW;;;BU)') -match 'grants BU more') 'Users generic write'
    Assert-True ((Get-AclProblem 'O:BAD:AI(A;OICIID;FA;;;BA)(A;OICIID;FA;;;S-1-5-21-1-2-3-1001)') -match 'grants another account more') 'a full SID is not named'
    foreach ($rights in '0x1200a9', '0x1200A9', 'GXGR', 'GRGX', 'FRFX', 'FXFR', 'GR', 'GX', 'FR', 'FX') {
        Assert-Equal '' (Get-AclProblem "O:BAD:AI(A;OICIID;FA;;;BA)(A;OICIID;$rights;;;BU)") "Users with $rights"
    }
    # Read and execute with more appended, the same number written another
    # way, no rights at all, and a registry right: none is on the list.
    foreach ($rights in 'FRFXWD', 'GRGXGW', '0x001200a9', '', 'KR') {
        Assert-True ((Get-AclProblem "O:BAD:AI(A;OICIID;FA;;;BA)(A;OICIID;$rights;;;BU)") -match 'grants BU more') "Users with '$rights'"
    }
}

Test-Case 'program_files_may_grant_only_read_and_execute' {
    $ti = 'S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464'
    $programFiles = "O:${ti}G:${ti}D:PAI(A;;FA;;;$ti)(A;CIIO;GA;;;$ti)(A;;0x1301bf;;;SY)(A;OICIIO;GA;;;SY)" +
        '(A;;0x1301bf;;;BA)(A;OICIIO;GA;;;BA)(A;;0x1200a9;;;BU)(A;OICIIO;GXGR;;;BU)(A;OICIIO;GA;;;CO)' +
        '(A;;0x1200a9;;;AC)(A;OICIIO;GXGR;;;AC)(A;;0x1200a9;;;S-1-15-2-2)(A;OICIIO;GXGR;;;S-1-15-2-2)'
    Assert-Equal '' (Get-ProgramFilesProblem $programFiles) 'Program Files as Windows makes it (protected, its own entries)'
    Assert-True ((Get-ProgramFilesProblem ($programFiles + '(A;OICI;0x1301bf;;;BU)')) -match 'grants BU more') 'Users modify'
    Assert-True ((Get-ProgramFilesProblem 'O:BAD:NO_ACCESS_CONTROL') -match 'NO_ACCESS_CONTROL') 'no DACL'
    Assert-True ((Get-ProgramFilesProblem 'O:S-1-5-21-1-2-3-1001D:PAI(A;;0x1200a9;;;BU)(A;;FA;;;BA)') -match '^owner') 'owned by a user'
}

# The hook lines of a script's text: each line that names SOFTWARE\GarimTest
# or a log line of the tests' own (garim-test-...), with whether it lies
# between `#ifdef TestHooks` and the next `#else`, `#elif` or `#endif`. A
# nested #if inside a hook region ends it early, which can only make a
# line count as outside.
function Get-HookLines([string[]]$Lines) {
    $found = New-Object Collections.Generic.List[object]
    $inHooks = Get-HookRegions $Lines
    for ($i = 0; $i -lt $Lines.Count; $i++) {
        $line = $Lines[$i].Trim()
        if ($line.Contains('GarimTest') -or $line.Contains('garim-test-')) {
            $found.Add([pscustomobject]@{ Number = $i + 1; Text = $line; InHooks = $inHooks[$i] })
        }
    }
    return , $found.ToArray()
}

# For each line, whether it lies in a hook region (the directive lines
# themselves count as outside).
function Get-HookRegions([string[]]$Lines) {
    $regions = New-Object bool[] $Lines.Count
    $inHooks = $false
    for ($i = 0; $i -lt $Lines.Count; $i++) {
        $line = $Lines[$i].Trim()
        if ($line -eq '#ifdef TestHooks') { $inHooks = $true; continue }
        if ($inHooks -and $line -match '^#(endif|else|elif)') { $inHooks = $false; continue }
        $regions[$i] = $inHooks
    }
    return , $regions
}

# The Log(...) statements outside hook regions, each with its continuation
# lines up to the one that ends with ';'.
function Get-ReleaseLogStatements([string[]]$Lines) {
    $inHooks = Get-HookRegions $Lines
    $found = New-Object Collections.Generic.List[string]
    for ($i = 0; $i -lt $Lines.Count; $i++) {
        if ($inHooks[$i] -or $Lines[$i] -notmatch '\bLog\(') { continue }
        $statement = $Lines[$i].Trim()
        $j = $i
        while (-not $Lines[$j].TrimEnd().EndsWith(';') -and $j + 1 -lt $Lines.Count) {
            $j++
            $statement += ' ' + $Lines[$j].Trim()
        }
        $found.Add($statement)
    }
    return , $found.ToArray()
}

Test-Case 'a_release_build_logs_no_process_id_or_session' {
    $statements = Get-ReleaseLogStatements (Read-SourceLines $issPath)
    Assert-True ($statements.Count -ge 5) "the release log lines are found ($($statements.Count))"
    foreach ($statement in $statements) {
        foreach ($word in 'ProcessId', '.Session', 'Mine', 'Holders[', 'ImagePath', 'Buffer') {
            Assert-True (-not $statement.Contains($word)) "a release log line uses ${word}: $statement"
        }
    }
    # The rule on a text that breaks it, across a continuation line.
    $broken = Get-ReleaseLogStatements @("Log('x: ' +", '  IntToStr(Holders[I].ProcessId));', '#ifdef TestHooks', "Log(IntToStr(Mine));", '#endif')
    Assert-Equal 1 $broken.Count 'statements outside the region'
    Assert-True ($broken[0].Contains('Holders[')) "the continuation line is read: $($broken[0])"
}

Test-Case 'close_applications_is_the_first_refusal' {
    # Inno Setup's own close-applications step, which a switch can turn on
    # whatever the script says, would log and close every holder: refused
    # before anything else is looked at.
    $lines = Read-SourceLines $issPath
    $start = [Array]::IndexOf($lines, 'function Refusal(var Token: String; Quiet: Boolean): String;')
    Assert-True ($start -gt 0) 'the function Refusal'
    $tokens = New-Object Collections.Generic.List[string]
    for ($i = $start + 1; $i -lt $lines.Count -and $lines[$i] -ne 'end;'; $i++) {
        if ($lines[$i] -match "Token := '([a-z-]+)';") { $tokens.Add($Matches[1]) }
    }
    Assert-Equal 'close-applications|update-arguments|dir|acl|runtime-missing|downgrade|in-use|in-use' ($tokens -join '|') 'the refusals in order'
    Assert-Equal 1 @($lines | Where-Object { $_.Trim() -ceq 'Token := Asked;' }).Count 'the token of asking Garim to close'
    # What asking Garim to close can answer: nothing in the way, or one of
    # two tokens, each a literal where it is decided.
    $askAt = [Array]::IndexOf($lines, 'function AskHostToClose(const EventName: String; HostId: Cardinal): String;')
    Assert-True ($askAt -gt 0) 'the function AskHostToClose'
    $ask = @(for ($i = $askAt + 1; $i -lt $lines.Count -and $lines[$i] -ne 'end;'; $i++) { $lines[$i] })
    $results = @($ask | ForEach-Object { [regex]::Matches($_, "Result := '([a-z-]*)';") } | ForEach-Object { $_.Groups[1].Value } |
            Sort-Object -Unique)
    Assert-Equal '|host-not-asked|host-stayed' ($results -join '|') "AskHostToClose's results"
    foreach ($switch in '/CLOSEAPPLICATIONS', '/FORCECLOSEAPPLICATIONS') {
        Assert-True (@($lines | Where-Object { $_.Contains("'$switch'") }).Count -eq 1) "the switch $switch is matched"
    }
    Assert-True (@($lines | Where-Object { $_ -match "GetIniBool\('Setup', 'CloseApplications'" }).Count -eq 1) 'a /LOADINF file is read for CloseApplications'
    # The engine's own answer, which holds whatever turned the step on and
    # whatever happened to the /LOADINF file since start-up.
    $begin = [Array]::IndexOf($lines, 'function AsksToClosePrograms: Boolean;')
    Assert-True ($begin -gt 0) 'the function AsksToClosePrograms'
    $body = New-Object Collections.Generic.List[string]
    for ($i = $begin + 1; $i -lt $lines.Count -and $lines[$i] -ne 'end;'; $i++) { $body.Add($lines[$i]) }
    Assert-True (@($body | Where-Object { $_ -match '^\s*Result := RmSessionStarted;' }).Count -eq 1) 'AsksToClosePrograms starts from RmSessionStarted'
}

Test-Case 'the_test_hook_values_are_read_only_in_test_builds' {
    # So a release build reads no hook and logs no process id or session.
    $hookLines = Get-HookLines (Read-SourceLines $issPath)
    $named = New-Object Collections.Generic.List[string]
    $testLines = 0
    foreach ($hook in $hookLines) {
        Assert-True $hook.InHooks "garim.iss:$($hook.Number) is a test hook outside #ifdef TestHooks: $($hook.Text)"
        if ($hook.Text.Contains('garim-test-')) { $testLines++ }
        foreach ($value in [regex]::Matches($hook.Text, "'SOFTWARE\\GarimTest', '([A-Za-z]+)'")) { $named.Add($value.Groups[1].Value) }
    }
    foreach ($value in 'RuntimeKeyPrefix', 'ProgramFilesPath', 'HolderRecords', 'HoldersFail', 'SessionReadFails', 'OwnSessionIs',
        'RuntimeUrl', 'RuntimeInstallerExitCode', 'VerifyOnly', 'ExpectedSigner', 'FirstProcessIs', 'HostExitBoundMs', 'ClassIdIs') {
        Assert-True ($named -contains $value) "the hook value $value is read (found: $($named -join ', '))"
    }
    # ClassIdCase0, ClassIdCase1, ... are read by a name built at run time.
    $cases = @($hookLines | Where-Object { $_.Text.Contains("'SOFTWARE\GarimTest', 'ClassIdCase' + IntToStr(") })
    Assert-True ($cases.Count -eq 1 -and $cases[0].InHooks) "the ClassIdCase values are read once, in a test build ($($cases.Count) lines)"
    Assert-True ($testLines -ge 7) "the probe, record, own-session, tmp, run-directory and outcome lines are found ($testLines lines)"
}

Test-Case 'a_hook_region_ends_at_else_as_at_endif' {
    $text = @('#ifdef TestHooks', "  Log('garim-test-probe: x');", '#else', "  Log('garim-test-probe: y');", '#endif',
        "Log('garim-test-record: z');", '#ifdef TestHooks', "RegQueryDWordValue(HKLM64, 'SOFTWARE\GarimTest', 'A', V);", '#endif')
    $hookLines = Get-HookLines $text
    $outside = @($hookLines | Where-Object { -not $_.InHooks } | ForEach-Object { $_.Number })
    Assert-Equal '4|6' ($outside -join '|') 'the lines outside a hook region'
}

Test-Case 'a_directory_without_a_usable_dacl_fails' {
    Assert-True ((Get-AclProblem 'O:BAD:NO_ACCESS_CONTROL') -match 'NO_ACCESS_CONTROL') 'no DACL'
    Assert-True ((Get-AclProblem 'O:BAG:SYD:NO_ACCESS_CONTROL') -match 'NO_ACCESS_CONTROL') 'no DACL, with a group'
    Assert-True ((Get-AclProblem 'O:BAD:') -match 'no entries') 'an empty DACL'
    Assert-True ((Get-AclProblem 'O:BAD:AI') -match 'no entries') 'an empty DACL with flags'
    Assert-True ((Get-AclProblem 'O:BA') -match 'no DACL part') 'no DACL part'
    Assert-True ((Get-AclProblem 'O:BAD:AI(A;OICIID;FA;;;BA') -match 'cannot be read') 'an unclosed entry'
    Assert-True ((Get-AclProblem 'O:BAD:AI(A;OICIID;FA;;;BA))') -match 'cannot be read') 'an extra parenthesis'
}

Test-Case 'an_own_allow_entry_of_any_type_fails' {
    Assert-True ((Get-AclProblem 'O:BAD:AI(XA;;FA;;;WD;(Member_of {SID(WD)}))(A;OICIID;FA;;;BA)') -match 'type XA') 'callback allow'
    Assert-True ((Get-AclProblem 'O:BAD:AI(XA;OICIID;FA;;;WD;(Member_of {SID(BA)}))(A;OICIID;FA;;;BA)') -match 'conditional allow entry \(type XA\)') 'an inherited callback allow'
    Assert-True ((Get-AclProblem 'O:BAD:AI(XD;OICI;FA;;;WD;(Member_of {SID(BA)} && @User.title == "a(b"))(A;OICIID;FA;;;BA)') -match 'holds a string') 'a condition with a string'
    Assert-True ((Get-AclProblem 'O:BAD:AI(A;OICIID;FA;;;BA)(OA;;FA;bf967aba-0de6-11d0-a285-00aa003049e2;;WD)') -match 'type OA') 'object allow'
    Assert-True ((Get-AclProblem 'O:BAD:AI(ZA;;FA;bf967aba-0de6-11d0-a285-00aa003049e2;;WD;(Member_of {SID(WD)}))') -match 'type ZA') 'callback object allow'
    Assert-True ((Get-AclProblem 'O:BAD:AI(QQ;OICI;FA;;;WD)') -match 'type QQ') 'an unknown type'
    Assert-True ((Get-AclProblem 'O:BAD:AI(A;OICIIDX;FA;;;WD)') -match 'type A') 'flags that are not pairs'
    Assert-True ((Get-AclProblem 'O:BAD:AI(A;OICI;FA;;;WD)S:AI(AU;ID;FA;;;WD)') -match 'type A ') 'the DACL ends before the SACL'
    Assert-Equal '' (Get-AclProblem 'O:BAD:AI(A;OICIID;FA;;;BA)S:(AU;SA;FA;;;WD)') 'a SACL entry is not read as a DACL entry'
}

Test-Case 'a_directory_anyone_but_an_administrator_could_have_made_fails' {
    Assert-True ((Get-AclProblem 'O:BUD:AI(A;OICIID;FA;;;BA)') -match '^owner BU') 'owner Users'
    Assert-True ((Get-AclProblem 'O:S-1-5-21-1-2-3-1001D:AI(A;OICIID;FA;;;BA)') -match '^owner') 'owner a user'
    Assert-True ((Get-AclProblem 'O:BAD:PAI(A;OICIID;FA;;;BA)') -match '^protected') 'protected DACL'
    Assert-True ((Get-AclProblem 'O:BAD:P(A;;FA;;;BA)') -match '^protected') 'protected without AI'
    Assert-True ((Get-AclProblem 'O:BAD:AI(A;OICIID;FA;;;BA)(A;OICI;0x1301bf;;;BU)') -match 'not inherited') 'own allow entry'
    Assert-True ((Get-AclProblem 'O:BAD:AI(A;;FA;;;BA)') -match 'not inherited') 'own allow entry without flags'
    Assert-True ((Get-AclProblem 'D:AI(A;OICIID;FA;;;BA)') -match 'no owner') 'no owner'
}

Test-Case 'a_snapshot_comparison_names_every_difference' {
    Assert-Equal 0 (Compare-Snapshot @('a', 'b') @('a', 'b')).Count 'equal'
    Assert-Equal '- b 1|+ b 2|+ c' ((Compare-Snapshot @('a', 'b 1') @('a', 'b 2', 'c')) -join '|') 'differences'
    Assert-Equal '- A|+ a' ((Compare-Snapshot @('A') @('a')) -join '|') 'case counts'
}

Test-Case 'check_install_holds_the_installers_app_id' {
    $all = Read-SourceLines $issPath
    $guid = @($all | ForEach-Object { [regex]::Match($_, '^#define AppGuid "([0-9A-F-]{36})"$') } |
            Where-Object { $_.Success } | ForEach-Object { $_.Groups[1].Value })
    Assert-Equal 1 $guid.Count 'one AppGuid define'
    Assert-Equal $guid[0] $AppGuid 'check_install.ps1 and garim.iss'
}

# --- The installer script's text ---

# garim.iss's lines without comments (a line starting with ';' in a section,
# '//' in [Code]), the same whether checked out with LF or CRLF.
function Get-IssLines {
    $all = Read-SourceLines $issPath
    return , @($all | Where-Object { $_ -notmatch '^\s*(;|//)' })
}

Test-Case 'the_installer_script_asks_for_no_log' {
    $lines = Get-IssLines
    foreach ($line in $lines) {
        Assert-True ($line -notmatch 'SetupLogging|UninstallLogging') "logging directive: $line"
    }
}

# The lines of one section of garim.iss, from the line after its header to
# the next section header, each with its depth of #if blocks (0: outside
# every #if, #ifdef and #ifndef).
function Get-IssSection([string[]]$Lines, [string]$Header) {
    $start = [Array]::IndexOf($Lines, $Header)
    if ($start -lt 0) { throw "garim.iss has no line '$Header'" }
    $section = New-Object Collections.Generic.List[object]
    $depth = 0
    for ($i = $start + 1; $i -lt $Lines.Count; $i++) {
        $line = $Lines[$i].Trim()
        if ($line -match '^\[[A-Za-z]+\]$') { break }
        if ($line -match '^#if') { $depth++; continue }
        if ($line -match '^#endif') { $depth--; continue }
        $section.Add([pscustomobject]@{ Text = $line; Depth = $depth })
    }
    return , $section.ToArray()
}

Test-Case 'setup_and_its_uninstaller_carry_the_app_icon' {
    $lines = Get-IssLines
    $setup = Get-IssSection $lines '[Setup]'
    $expected = @{
        'SetupIconFile'        = '..\..\..\assets\icon\garim.ico'
        'UninstallDisplayIcon' = '{app}\garim-app.exe'
    }
    foreach ($name in $expected.Keys) {
        $all = @($setup | Where-Object { $_.Text -match "^$name\s*=" })
        Assert-Equal 1 $all.Count "$name lines in [Setup]"
        Assert-Equal 0 $all[0].Depth "$name inside an #if block"
        Assert-Equal "$name=$($expected[$name])" $all[0].Text $name
    }
    $icons = Get-IssSection $lines '[Icons]'
    foreach ($entry in $icons) {
        Assert-True ($entry.Text -notmatch 'IconFilename') "the shortcut names its own icon: $($entry.Text)"
    }
    # Inno Setup resolves the path from the script's own directory.
    $ico = [IO.Path]::GetFullPath((Join-Path (Split-Path -Parent $issPath) $expected['SetupIconFile']))
    Assert-Equal ([IO.Path]::GetFullPath((Join-Path $repository 'assets\icon\garim.ico'))) $ico 'the icon path'
    Assert-True (Test-Path -LiteralPath $ico -PathType Leaf) "no file at $ico"
}

# Bytes as text, refusing a byte that is not UTF-8 (the decoder's second
# argument makes it throw instead of putting in U+FFFD).
function ConvertFrom-StrictUtf8([byte[]]$Bytes, [string]$What) {
    try {
        return (New-Object Text.UTF8Encoding($false, $true)).GetString($Bytes)
    } catch {
        throw "$What is not valid UTF-8: $($_.Exception.Message)"
    }
}

# The copyright line of the macOS bundle: the text between <string> and
# </string> on the line after the NSHumanReadableCopyright key, from the
# plist's text; $Path only names the file in errors.
function Get-PlistCopyright([string]$Text, [string]$Path) {
    $lines = @($Text -split '\r?\n')
    for ($i = 0; $i -lt $lines.Count - 1; $i++) {
        if ($lines[$i].Trim() -ceq '<key>NSHumanReadableCopyright</key>') {
            if ($lines[$i + 1] -match '^\s*<string>(.*)</string>\s*$') { return $Matches[1] }
            throw "${Path}: the line after NSHumanReadableCopyright is not one <string>"
        }
    }
    throw "${Path}: no NSHumanReadableCopyright key"
}

# Throws unless the script's bytes name the publisher and the copyright
# holder in [Setup] as Setup must, and carry its file version. Inno Setup
# 6.7.1's compiler reads a script without a byte order mark as UTF-8 only
# when all of it is valid UTF-8; otherwise it reads it as ANSI, with no
# error, and the copyright sign would come out as two other characters.
function Assert-SetupNames([byte[]]$Bytes, [string]$Copyright) {
    # The engine would accept a byte order mark too; one is refused because
    # the repository's own readers of the script (the tests' line reader)
    # and its tools expect none, and one rule is simpler to hold than two.
    Assert-True (-not ($Bytes.Count -ge 3 -and $Bytes[0] -eq 0xEF -and $Bytes[1] -eq 0xBB -and $Bytes[2] -eq 0xBF)) 'garim.iss starts with a byte order mark'
    $text = ConvertFrom-StrictUtf8 $Bytes 'garim.iss'
    $lines = @($text -split '\r?\n' | Where-Object { $_ -notmatch '^\s*(;|//)' })
    $setup = Get-IssSection $lines '[Setup]'
    $expected = [ordered]@{
        'AppPublisher'       = 'Netwalk Studio'
        'AppPublisherURL'    = 'https://netwalk.me'
        'AppCopyright'       = $Copyright
        'VersionInfoVersion' = '{#VersionInfoNumbers}'
    }
    foreach ($name in $expected.Keys) {
        $all = @($setup | Where-Object { $_.Text -match "^$name\s*=" })
        Assert-Equal 1 $all.Count "$name lines in [Setup]"
        Assert-Equal 0 $all[0].Depth "$name inside an #if block"
        Assert-Equal $expected[$name] ($all[0].Text -replace "^$name\s*=", '').Trim() $name
    }
    # Inno Setup 6.7.1's Setup writes these into the uninstall entry (HelpLink,
    # URLUpdateInfo and the others) only when they are set; none of them is.
    foreach ($entry in $setup) {
        Assert-True ($entry.Text -notmatch '^(AppSupportURL|AppUpdatesURL|AppContact|AppComments|AppSupportPhone|AppReadmeFile)\s*=') "set in [Setup]: $($entry.Text)"
    }
}

Test-Case 'setup_names_its_publisher_and_copyright_holder' {
    # The sign is built from its code point: Windows PowerShell 5.1 reads
    # this file, which has no byte order mark, as ANSI.
    $copyright = 'Copyright ' + [char]0x00A9 + ' 2026 Netwalk Studio. GPL-3.0-or-later.'
    $bytes = [IO.File]::ReadAllBytes($issPath)
    Assert-SetupNames $bytes $copyright
    $plist = Join-Path $repository 'platform\macos\HostApp\Info.plist.in'
    $plistText = ConvertFrom-StrictUtf8 ([IO.File]::ReadAllBytes($plist)) $plist
    $sameLine = {
        param([string]$Mac)
        Assert-True ($Mac -ceq $copyright) "the copyright line differs: change garim.iss's AppCopyright in step with NSHumanReadableCopyright in $plist ('$Mac')"
    }
    & $sameLine (Get-PlistCopyright $plistText $plist)

    # Planted cases, on copies of the plist's and the script's text.
    $plistPlain = $plistText.Replace($copyright, $copyright.Replace([string][char]0x00A9, '(c)'))
    Assert-True ($plistPlain -cne $plistText) 'the planted (c) in the plist changed nothing'
    Assert-Throws { & $sameLine (Get-PlistCopyright $plistPlain $plist) } 'the copyright line differs'
    $noKey = $plistText.Replace('<key>NSHumanReadableCopyright</key>', '<key>Other</key>')
    Assert-Throws { Get-PlistCopyright $noKey $plist } 'no NSHumanReadableCopyright key'
    $text = ConvertFrom-StrictUtf8 $bytes 'garim.iss'
    $newline = if ($text.Contains("`r`n")) { "`r`n" } else { "`n" }
    $short = $text.Replace("AppPublisher=Netwalk Studio$newline", "AppPublisher=Netwalk$newline")
    Assert-True ($short -cne $text) 'the planted publisher changed nothing'
    Assert-Throws { Assert-SetupNames $utf8.GetBytes($short) $copyright } "AppPublisher: expected 'Netwalk Studio'"
    $moved = $text.Replace("AppPublisher=Netwalk Studio$newline", '').Replace("ArchitecturesAllowed=x64os$newline", "ArchitecturesAllowed=x64os${newline}AppPublisher=Netwalk Studio$newline")
    Assert-True ($moved -cne $text) 'the planted move changed nothing'
    Assert-Throws { Assert-SetupNames $utf8.GetBytes($moved) $copyright } 'AppPublisher inside an #if block'
    $link = 'AppPublisherURL=https://netwalk.me'
    $updates = $text.Replace($link + $newline, $link + $newline + 'AppUpdatesURL=https://netwalk.me' + $newline)
    Assert-True ($updates -cne $text) 'the planted updates link changed nothing'
    Assert-Throws { Assert-SetupNames $utf8.GetBytes($updates) $copyright } 'set in \[Setup\]: AppUpdatesURL'
    $plain = $text.Replace($copyright, $copyright.Replace([string][char]0x00A9, '(c)'))
    Assert-True ($plain -cne $text) 'the planted (c) changed nothing'
    Assert-Throws { Assert-SetupNames $utf8.GetBytes($plain) $copyright } "AppCopyright: expected"
    Assert-Throws { Assert-SetupNames ([byte[]]($bytes + [byte]0xFF)) $copyright } 'not valid UTF-8'
    Assert-Throws { Assert-SetupNames ([byte[]](@([byte]0xEF, [byte]0xBB, [byte]0xBF) + $bytes)) $copyright } 'byte order mark'
}

Test-Case 'setup_file_version_is_the_version_in_four_numbers' {
    # Each part of VersionInfoVersion must be a number from 0 to 65535, so a
    # test build's -test is cut off; the fourth part, 0, makes Setup's text
    # file version read x.y.z.0.
    $lines = @(Read-SourceLines $issPath | ForEach-Object { $_.Trim() })
    $defines = @(for ($i = 0; $i -lt $lines.Count; $i++) { if ($lines[$i] -match '^#define VersionInfoNumbers\b') { $i } })
    Assert-Equal 2 $defines.Count '#define VersionInfoNumbers lines'
    $first = $defines[0]
    $second = $defines[1]
    Assert-Equal '#ifdef TestHooks' $lines[$first - 1] 'the line before the first define'
    Assert-Equal '#define VersionInfoNumbers Copy(AppVersion, 1, Len(AppVersion) - 5) + ".0"' $lines[$first] 'the test build define'
    Assert-Equal '#else' $lines[$first + 1] 'the line after the first define'
    Assert-Equal ($first + 2) $second 'the second define follows #else'
    Assert-Equal '#define VersionInfoNumbers AppVersion + ".0"' $lines[$second] 'the release define'
    Assert-Equal '#endif' $lines[$second + 1] 'the line after the second define'
}

# The filters' version resource (src\garim-camera.rc.in, which CMake fills
# in) and the build that gives it to them.
$filterRcPath = Join-Path $repository 'platform\windows\src\garim-camera.rc.in'
$cmakeListsPath = Join-Path $repository 'platform\windows\CMakeLists.txt'
$versionCmakePath = Join-Path $repository 'platform\windows\cmake\version.cmake'

# The text of the one VALUE "<Name>", "<text>" line of the template's text.
function Get-RcValue([string[]]$Lines, [string]$Name) {
    $found = @($Lines | ForEach-Object { [regex]::Match($_, "^\s*VALUE\s+""$Name""\s*,\s*""([^""]*)""\s*$") } |
            Where-Object { $_.Success })
    if ($found.Count -ne 1) { throw "garim-camera.rc.in: $($found.Count) VALUE lines for $Name" }
    return $found[0].Groups[1].Value
}

# Throws unless the template's bytes are UTF-8 without a byte order mark,
# switch the resource compiler to UTF-8 before the version block, describe a
# DLL, carry the macOS bundle's copyright line (from the plist's text) and
# describe the filter by the camera's name (from identity.h's text). The
# resource compiler reads a script without a byte order mark in the
# system's ANSI code page until #pragma code_page says otherwise, and the
# copyright sign would come out as two other characters.
function Assert-FilterResource([byte[]]$Bytes, [string]$PlistText, [string]$IdentityText) {
    Assert-True (-not ($Bytes.Count -ge 3 -and $Bytes[0] -eq 0xEF -and $Bytes[1] -eq 0xBB -and $Bytes[2] -eq 0xBF)) 'garim-camera.rc.in starts with a byte order mark'
    $lines = @((ConvertFrom-StrictUtf8 $Bytes 'garim-camera.rc.in') -split '\r?\n' | ForEach-Object { $_.Trim() })
    $pragma = @(for ($i = 0; $i -lt $lines.Count; $i++) { if ($lines[$i] -ceq '#pragma code_page(65001)') { $i } })
    $block = @(for ($i = 0; $i -lt $lines.Count; $i++) { if ($lines[$i] -cmatch '^VS_VERSION_INFO\s+VERSIONINFO$') { $i } })
    Assert-Equal 1 $pragma.Count '#pragma code_page(65001) lines'
    Assert-Equal 1 $block.Count 'VERSIONINFO lines'
    Assert-True ($pragma[0] -lt $block[0]) '#pragma code_page(65001) stands after the VERSIONINFO line'
    Assert-Equal 1 @($lines | Where-Object { $_ -cmatch '^FILETYPE\s+VFT_DLL$' }).Count 'FILETYPE VFT_DLL lines'
    # The version and the names are CMake's to fill in: a number written
    # here would pass every other check while the workspace is at 0.0.0.
    foreach ($field in 'FILEVERSION', 'PRODUCTVERSION') {
        Assert-Equal 1 @($lines | Where-Object { $_ -ceq "$field @GARIM_VERSION_COMMAS@" }).Count "$field @GARIM_VERSION_COMMAS@ lines"
    }
    $filled = [ordered]@{
        FileVersion = '@GARIM_VERSION_TEXT@'; ProductVersion = '@GARIM_VERSION_TEXT@'
        InternalName = '@GARIM_FILTER_NAME@'; OriginalFilename = '@GARIM_FILTER_FILE@'
    }
    foreach ($name in $filled.Keys) { Assert-Equal $filled[$name] (Get-RcValue $lines $name) $name }
    $copyright = 'Copyright ' + [char]0x00A9 + ' 2026 Netwalk Studio. GPL-3.0-or-later.'
    $mac = Get-PlistCopyright $PlistText 'Info.plist.in'
    Assert-True ($mac -ceq $copyright) "the copyright line differs: change garim-camera.rc.in's LegalCopyright in step with NSHumanReadableCopyright ('$mac')"
    Assert-Equal $mac (Get-RcValue $lines 'LegalCopyright') 'LegalCopyright'
    $name = @($IdentityText -split '\r?\n' | ForEach-Object { [regex]::Match($_, '^\s*inline constexpr wchar_t kFriendlyName\[\] = L"([^"]*)";\s*$') } |
            Where-Object { $_.Success })
    Assert-Equal 1 $name.Count 'kFriendlyName lines in identity.h'
    Assert-Equal $name[0].Groups[1].Value (Get-RcValue $lines 'FileDescription') 'FileDescription'
}

Test-Case 'the_filters_version_resource_states_what_the_filter_is' {
    $bytes = [IO.File]::ReadAllBytes($filterRcPath)
    $plist = Join-Path $repository 'platform\macos\HostApp\Info.plist.in'
    $plistText = ConvertFrom-StrictUtf8 ([IO.File]::ReadAllBytes($plist)) $plist
    $identity = Join-Path $repository 'platform\windows\src\identity.h'
    $identityText = ConvertFrom-StrictUtf8 ([IO.File]::ReadAllBytes($identity)) $identity
    Assert-FilterResource $bytes $plistText $identityText
    $text = ConvertFrom-StrictUtf8 $bytes 'garim-camera.rc.in'
    $sign = [string][char]0x00A9
    Assert-Equal 1 ($text.Length - $text.Replace($sign, '').Length) 'copyright signs in garim-camera.rc.in'

    # Planted cases, on copies of the three texts.
    $plain = $text.Replace($sign, '(c)')
    Assert-Throws { Assert-FilterResource $utf8.GetBytes($plain) $plistText $identityText } 'LegalCopyright: expected'
    $plistPlain = $plistText.Replace($sign, '(c)')
    Assert-True ($plistPlain -cne $plistText) 'the planted (c) in the plist changed nothing'
    Assert-Throws { Assert-FilterResource $bytes $plistPlain $identityText } 'the copyright line differs'
    $otherName = $identityText.Replace('kFriendlyName[] = L"Garim Camera";', 'kFriendlyName[] = L"Garim Webcam";')
    Assert-True ($otherName -cne $identityText) 'the planted camera name changed nothing'
    Assert-Throws { Assert-FilterResource $bytes $plistText $otherName } 'FileDescription: expected'
    $app = $text.Replace('VFT_DLL', 'VFT_APP')
    Assert-True ($app -cne $text) 'the planted file type changed nothing'
    Assert-Throws { Assert-FilterResource $utf8.GetBytes($app) $plistText $identityText } 'FILETYPE VFT_DLL lines'
    $fixedText = $text.Replace('@GARIM_VERSION_TEXT@', '0.0.0')
    Assert-True ($fixedText -cne $text) 'the planted text version changed nothing'
    Assert-Throws { Assert-FilterResource $utf8.GetBytes($fixedText) $plistText $identityText } 'FileVersion: expected'
    $fixedNumbers = $text.Replace('FILEVERSION @GARIM_VERSION_COMMAS@', 'FILEVERSION 0,0,0,0')
    Assert-True ($fixedNumbers -cne $text) 'the planted file version numbers changed nothing'
    Assert-Throws { Assert-FilterResource $utf8.GetBytes($fixedNumbers) $plistText $identityText } 'FILEVERSION @GARIM_VERSION_COMMAS@ lines'
    $noPragma = $text.Replace('#pragma code_page(65001)', '')
    Assert-True ($noPragma -cne $text) 'the planted removal of the pragma changed nothing'
    $late = $noPragma.Replace('VS_VERSION_INFO VERSIONINFO', "VS_VERSION_INFO VERSIONINFO`n#pragma code_page(65001)")
    Assert-True ($late -cne $noPragma) 'the planted late pragma changed nothing'
    Assert-Throws { Assert-FilterResource $utf8.GetBytes($late) $plistText $identityText } 'stands after the VERSIONINFO line'
    Assert-Throws { Assert-FilterResource ([byte[]]($bytes + [byte]0xFF)) $plistText $identityText } 'not valid UTF-8'
    Assert-Throws { Assert-FilterResource ([byte[]](@([byte]0xEF, [byte]0xBB, [byte]0xBF) + $bytes)) $plistText $identityText } 'byte order mark'
}

Test-Case 'only_the_shipped_filters_are_given_the_version_resource' {
    # The ARM64 tree's DLL is only the native half of the Arm64X image and
    # ships nowhere; the Arm64X image is linked in the ARM64EC tree and
    # carries that tree's resource. RC is enabled before the ARM64EC tree
    # returns.
    $lines = @(Read-SourceLines $cmakeListsPath | ForEach-Object { $_.Trim() })
    $index = {
        param([string]$Line)
        $found = @(for ($i = 0; $i -lt $lines.Count; $i++) { if ($lines[$i] -ceq $Line) { $i } })
        Assert-Equal 1 $found.Count "lines '$Line' in CMakeLists.txt"
        return $found[0]
    }
    $guard = & $index 'if(NOT BUILD_AS_ARM64X STREQUAL "ARM64")'
    $end = & $index 'endif() # NOT BUILD_AS_ARM64X STREQUAL "ARM64"'
    $configure = & $index 'configure_file(src/garim-camera.rc.in "${CMAKE_CURRENT_BINARY_DIR}/garim-camera.rc" @ONLY)'
    $sources = & $index 'target_sources(garim-camera PRIVATE "${CMAKE_CURRENT_BINARY_DIR}/garim-camera.rc")'
    Assert-True ($guard -lt $configure -and $configure -lt $sources -and $sources -lt $end) 'the resource is configured and added inside the guard, in that order'
    Assert-True ((& $index 'set(garim_suffix "arm64x")') -lt $guard) 'the guard follows the final file name'
    $rc = & $index 'enable_language(RC)'
    $library = @(for ($i = 0; $i -lt $lines.Count; $i++) { if ($lines[$i].StartsWith('add_library(garim-camera SHARED ')) { $i } })
    Assert-Equal 1 $library.Count 'add_library(garim-camera SHARED lines'
    Assert-Equal ($library[0] - 1) $rc 'enable_language(RC) stands directly before add_library(garim-camera'
    Assert-True ($rc -lt (& $index 'return() # the ARM64EC tree exists only for the Arm64X DLL')) 'enable_language(RC) stands before the ARM64EC tree returns'
}

# Runs cmake\version.cmake as a script on $Manifest. Its standard error (a
# refusal's message) is dropped; the exit code is what is checked.
function Invoke-VersionScript([string]$CMake, [string]$Manifest) {
    $ErrorActionPreference = 'Continue'
    $out = @(& $CMake "-DCARGO_TOML=$Manifest" -P $versionCmakePath 2>$null | ForEach-Object { "$_" })
    return [pscustomobject]@{ Exit = $LASTEXITCODE; Output = ($out -join "`n") }
}

$cmakeOnPath = @(Get-Command cmake -CommandType Application -ErrorAction SilentlyContinue)
if ($cmakeOnPath.Count -eq 0 -and -not $env:CI) {
    [Console]::Out.WriteLine('skip the_build_reads_the_workspace_version_as_the_scripts_do : cmake is not on PATH')
} else {
    Test-Case 'the_build_reads_the_workspace_version_as_the_scripts_do' {
        Assert-True ($cmakeOnPath.Count -gt 0) 'cmake is not on PATH'
        $cmake = $cmakeOnPath[0].Source
        $manifest = Join-Path $repository 'Cargo.toml'
        $run = Invoke-VersionScript $cmake $manifest
        Assert-Equal 0 $run.Exit 'the exit code on the repository Cargo.toml'
        Assert-Equal (Get-WorkspaceVersion $manifest) $run.Output 'the version CMake reads'

        # Planted manifests, in a directory of $scratch (removed with it).
        $dir = Join-Path $scratch 'cmake version'
        New-Item -ItemType Directory -Path $dir | Out-Null
        $planted = Join-Path $dir 'Cargo.toml'
        # The manifest's lines, with CRLF line ends.
        $writeLines = { param([string[]]$Lines) Write-TestFile $planted (($Lines -join "`r`n") + "`r`n") }
        # Another table's version before the right one, another key before it.
        $write = {
            param([string]$Version)
            & $writeLines @('[package]', 'version = "9.9.9"', '', '[workspace.package]', 'edition = "2024"',
                "version = ""$Version""", 'license = "GPL-3.0-or-later"')
        }
        foreach ($good in '1.22.333', '0.0.65535') {
            & $write $good
            $run = Invoke-VersionScript $cmake $planted
            Assert-Equal 0 $run.Exit "the exit code for $good"
            Assert-Equal $good $run.Output "the version CMake reads for $good"
            Assert-Equal $good (Get-WorkspaceVersion $planted) "the version the scripts read for $good"
        }
        foreach ($bad in '01.2.3', '1.2.65536', '1.2.3-rc.1', '1.2', '99999999999999999999.0.0') {
            & $write $bad
            $run = Invoke-VersionScript $cmake $planted
            Assert-True ($run.Exit -ne 0) "CMake took the version $bad (exit $($run.Exit), output '$($run.Output)')"
        }
        # A version only in a later table is not the workspace's.
        & $writeLines @('[workspace.package]', 'edition = "2024"', '', '[foo]', 'version = "2.0.0"')
        $run = Invoke-VersionScript $cmake $planted
        Assert-True ($run.Exit -ne 0) "CMake took [foo]'s version (exit $($run.Exit), output '$($run.Output)')"
        Assert-Throws { Get-WorkspaceVersion $planted } 'no version in \[workspace.package\]'
        # A later table's version does not replace the workspace's.
        & $writeLines @('[workspace.package]', 'version = "1.2.3"', '', '[x]', 'version = "5.0.0"')
        $run = Invoke-VersionScript $cmake $planted
        Assert-Equal 0 $run.Exit 'the exit code with a later [x] version'
        Assert-Equal '1.2.3' $run.Output 'the version CMake reads with a later [x] version'
        Assert-Equal '1.2.3' (Get-WorkspaceVersion $planted) 'the version the scripts read with a later [x] version'
    }
}

# The lines of one function or procedure of garim.iss, trimmed: from its
# header line, exactly as written, to the first line that is "end;" alone.
# Returned as one array, so it is assigned before it is filtered.
function Get-IssFunction([string[]]$Lines, [string]$Header) {
    $start = [Array]::IndexOf($Lines, $Header)
    if ($start -lt 0) { throw "garim.iss has no line '$Header'" }
    $body = New-Object Collections.Generic.List[string]
    for ($i = $start; $i -lt $Lines.Count; $i++) {
        $body.Add($Lines[$i].Trim())
        if ($i -gt $start -and $Lines[$i] -eq 'end;') { break }
    }
    return , $body.ToArray()
}

# The names of the functions and procedures whose bodies hold a line
# matching $Pattern (a declaration's own header line not counted).
function Get-FunctionsWith([string[]]$Lines, [string]$Pattern) {
    $names = New-Object Collections.Generic.List[string]
    $current = ''
    foreach ($line in $Lines) {
        if ($line -match '^(function|procedure) ([A-Za-z]+)') { $current = $Matches[2]; continue }
        if ($line -match $Pattern -and $current -and -not $names.Contains($current)) { $names.Add($current) }
    }
    return , $names.ToArray()
}

Test-Case 'setup_contacts_one_address_only' {
    # ADR-0010's amendment: one request, to Microsoft's address, only from
    # the button. Any second download path, archive step or shell start
    # would break it.
    $lines = Get-IssLines
    # AppPublisherURL is no request: Setup stores the address in Garim's
    # uninstall entry (URLInfoAbout), which Windows' lists of installed
    # programs read, and never opens it itself
    # (setup_names_its_publisher_and_copyright_holder holds its value).
    # PrivacyAddress is no request either: the page shows it as text, and
    # nothing opens it (the_page_says_garims_sentences_in_order holds where
    # it points).
    $addresses = @($lines | Where-Object { $_ -cne 'AppPublisherURL=https://netwalk.me' -and -not $_.StartsWith('#define PrivacyAddress "') } | ForEach-Object { [regex]::Matches($_, '(?i)https?://[^''"\s]*') } | ForEach-Object { $_.Value } | Sort-Object -Unique)
    Assert-Equal 'https://aka.ms/vc14/vc_redist.arm64.exe|https://aka.ms/vc14/vc_redist.x64.exe' ($addresses -join '|') 'addresses'
    Assert-Equal 1 @($lines | Where-Object { $_.Contains('CreateDownloadPage') }).Count 'CreateDownloadPage'
    $adds = @($lines | Where-Object { $_ -match '\.Add\(' })
    Assert-Equal 1 $adds.Count "the download page's Add: $($adds -join ' | ')"
    Assert-True ($adds[0].Trim() -ceq "DownloadPage.Add(RuntimeUrl, RuntimeFileName, '');") "the one Add takes RuntimeUrl: $($adds[0])"
    $downloads = @($lines | Where-Object { $_ -match '\.Download\b' })
    Assert-Equal 1 $downloads.Count "the download page's Download: $($downloads -join ' | ')"
    Assert-Equal 'DownloadRuntime' ((Get-FunctionsWith $lines '\.Add\(|\.Download\b') -join ',') 'Add and Download only in DownloadRuntime'
    Assert-Equal 'RuntimeButtonClick' ((Get-FunctionsWith $lines '\bDownloadRuntime\b') -join ',') 'DownloadRuntime called only by the button'
    # In a release build RuntimeUrl is the address constant.
    $url = Get-IssFunction $lines 'function RuntimeUrl: String;'
    $release = @($url | Where-Object { $_ -match ':=' })
    Assert-True ($release[0] -ceq 'Result := RuntimeAddress;') "RuntimeUrl starts from RuntimeAddress: $($release[0])"
    foreach ($word in 'DownloadTemporaryFile', 'ExtractArchive', 'CreateExtractionPage', 'ShellExec', 'CopyFileW', 'CopyFile(',
        'FileCopy(', 'CreateProcess', 'WinExec', 'URLDownload', 'WinHttp', 'InternetOpen') {
        $hits = @($lines | Where-Object { $_.IndexOf($word, [StringComparison]::OrdinalIgnoreCase) -ge 0 })
        Assert-Equal 0 $hits.Count "$word in garim.iss: $($hits -join ' | ')"
    }
    foreach ($line in $lines) {
        Assert-True ($line.Trim() -notmatch '^\[(Run|UninstallRun)\]') "a run section: $line"
        if ($line -match '^Source: .*Flags: (.*)$') {
            Assert-True ($Matches[1] -notmatch '\b(external|download|extractarchive)\b') "a [Files] entry that fetches: $line"
        }
    }
}

# $Lines as a list a test can change.
function Copy-Lines([string[]]$Lines) {
    $list = New-Object Collections.Generic.List[string]
    $list.AddRange($Lines)
    return , $list
}

# A copy of garim.iss's lines with one change, written under $scratch with
# $Eol between lines; returns its path.
function New-PlantedIss([string]$Name, [Collections.Generic.List[string]]$Lines, [string]$Eol = "`n") {
    $path = Join-Path $scratch "planted-iss\$Name.iss"
    Write-TestFile $path ($Lines.ToArray() -join $Eol)
    return $path
}

Test-Case 'the_runtime_address_is_read_by_architecture' {
    Assert-Equal 'https://aka.ms/vc14/vc_redist.arm64.exe' (Get-RuntimeAddress $issPath 'arm64') 'arm64 address'
    Assert-Equal 'https://aka.ms/vc14/vc_redist.x64.exe' (Get-RuntimeAddress $issPath 'x64') 'x64 address'

    # Where the block is in the real file, each place checked before it is
    # changed below.
    $real = Read-TextLines $issPath
    $at = @(for ($i = 0; $i -lt $real.Count; $i++) { if ($real[$i] -match '^\s*RuntimeAddress\s*=') { $i } })
    Assert-Equal 2 $at.Count 'RuntimeAddress assignments in garim.iss'
    $open = $at[0] - 1
    $elseAt = $at[1] - 1
    Assert-Equal '#if Arch == "arm64"' $real[$open] 'the line before the first assignment'
    Assert-Equal '#else' $real[$elseAt] 'the line before the second assignment'
    $end = $at[1] + 1
    while ($end -lt $real.Count -and $real[$end] -cne '#endif') { $end++ }
    Assert-True ($end -lt $real.Count -and $end -le $at[1] + 3) 'no #endif just after the second assignment'

    # The two addresses swapped: the reader follows the branches, so the
    # assertions on the real file above pin which is which.
    $swapped = Copy-Lines $real
    $swapped[$at[0]] = $real[$at[1]]
    $swapped[$at[1]] = $real[$at[0]]
    foreach ($eol in "`n", "`r`n") {
        $path = New-PlantedIss "swapped-$($eol.Length)" $swapped $eol
        Assert-Equal 'https://aka.ms/vc14/vc_redist.x64.exe' (Get-RuntimeAddress $path 'arm64') "swapped arm64 address, line end of $($eol.Length)"
        Assert-Equal 'https://aka.ms/vc14/vc_redist.arm64.exe' (Get-RuntimeAddress $path 'x64') "swapped x64 address, line end of $($eol.Length)"
    }

    $none = Copy-Lines $real
    $none.RemoveAt($at[0])
    Assert-Throws { Get-RuntimeAddress (New-PlantedIss 'none-in-arm64' $none) 'x64' } 'arm64 branch .* 0 times'
    $neither = Copy-Lines $real
    $neither.RemoveAt($at[1])
    $neither.RemoveAt($at[0])
    Assert-Throws { Get-RuntimeAddress (New-PlantedIss 'none-at-all' $neither) 'arm64' } 'no RuntimeAddress assignment'
    $two = Copy-Lines $real
    $two.Insert($at[1] + 1, $real[$at[1]])
    Assert-Throws { Get-RuntimeAddress (New-PlantedIss 'two-in-x64' $two) 'arm64' } 'x64 branch .* 2 times'
    $foreign = Copy-Lines $real
    # An address the gating tests already name (they hold every address in
    # this file to a list), and not one on aka.ms. The pattern spells the
    # scheme without its slashes for the same reason.
    $foreign[$at[1]] = "  RuntimeAddress = 'https://example.invalid/garim';"
    Assert-Throws { Get-RuntimeAddress (New-PlantedIss 'not-aka-ms' $foreign) 'arm64' } 'does not begin with https:..aka\.ms/'
    $noElse = Copy-Lines $real
    $noElse.RemoveAt($elseAt)
    Assert-Throws { Get-RuntimeAddress (New-PlantedIss 'no-else' $noElse) 'arm64' } 'has no #else'
    $x64First = Copy-Lines $real
    $x64First[$open] = '#if Arch == "x64"'
    Assert-Throws { Get-RuntimeAddress (New-PlantedIss 'opens-with-x64' $x64First) 'arm64' } 'opens with ''#if Arch == "x64"'''
    $elif = Copy-Lines $real
    $elif[$elseAt] = '#elif Arch == "x64"'
    Assert-Throws { Get-RuntimeAddress (New-PlantedIss 'elif' $elif) 'x64' } '''#elif Arch == "x64"'' in the RuntimeAddress block'
    $outside = Copy-Lines $real
    $outside.Insert($end + 1, "RuntimeAddress = 'https://aka.ms/vc14/vc_redist.x64.exe';")
    Assert-Throws { Get-RuntimeAddress (New-PlantedIss 'outside' $outside) 'x64' } 'assigned outside the'
    $indented = Copy-Lines $real
    $indented[$elseAt] = '  #else'
    Assert-Throws { Get-RuntimeAddress (New-PlantedIss 'indented' $indented) 'x64' } 'does not start its line'
    # A preprocessor expression in the address: the compiled Setup would
    # fetch what it expands to, which the text does not show. The address
    # is joined so that the gating tests' scanner does not read its start
    # as an address of its own.
    $expression = Copy-Lines $real
    $expression[$at[0]] = "  RuntimeAddress = '" + 'https:' + "//aka.ms/{#Path}';"
    Assert-Throws { Get-RuntimeAddress (New-PlantedIss 'expression' $expression) 'x64' } 'arm64 address .* holds characters other than'
    # A nested condition in the arm64 branch: around its assignment, and
    # after it.
    $nested = Copy-Lines $real
    $nested.Insert($at[0] + 1, '#endif')
    $nested.Insert($at[0], '#ifdef X')
    Assert-Throws { Get-RuntimeAddress (New-PlantedIss 'nested-around' $nested) 'arm64' } 'opens with ''#ifdef X'''
    $nested = Copy-Lines $real
    $nested.Insert($at[0] + 1, '#endif')
    $nested.Insert($at[0] + 1, '#ifdef X')
    Assert-Throws { Get-RuntimeAddress (New-PlantedIss 'nested-after' $nested) 'arm64' } '''#ifdef X'' in the RuntimeAddress block'
    $above = Copy-Lines $real
    $above.Insert($open, "RuntimeAddress = 'https://aka.ms/vc14/vc_redist.x64.exe';")
    Assert-Throws { Get-RuntimeAddress (New-PlantedIss 'above' $above) 'x64' } 'assigned outside the'
}

Test-Case 'the_runtime_installer_is_started_with_exec_from_the_run_directory' {
    $lines = Get-IssLines
    $starts = @($lines | Where-Object { $_ -match '\bExec\(' })
    Assert-Equal 1 $starts.Count "Exec calls: $($starts -join ' | ')"
    Assert-True ($starts[0].Trim() -ceq "Result := Exec(RunDir + '\' + RuntimeFileName, '/install /passive /norestart', RunDir, SW_SHOW, ewWaitUntilTerminated, ExitCode);") `
        "the file and the working directory are the run directory: $($starts[0])"
    Assert-Equal 'RunRuntimeInstaller' ((Get-FunctionsWith $lines '\bExec\(') -join ',') 'Exec only in RunRuntimeInstaller'
    Assert-Equal 'InstallVerifiedRuntime' ((Get-FunctionsWith $lines '\bRunRuntimeInstaller\(') -join ',') 'RunRuntimeInstaller only after the rule'
    $install = Get-FunctionsWith $lines '\bInstallVerifiedRuntime\b'
    Assert-Equal 'RuntimeButtonClick' ($install -join ',') 'InstallVerifiedRuntime only from the button'
    $press = Get-IssFunction $lines 'procedure RuntimeButtonClick(Sender: TObject);'
    $guard = @($press | Where-Object { $_.Trim() -eq 'if RunCopyVerified then' })
    Assert-Equal 1 $guard.Count 'the installer runs only when the copy was verified'
}

Test-Case 'the_signature_rule_holds_its_four_parts' {
    $lines = Get-IssLines
    $text = $lines -join "`n"
    foreach ($needed in @(
            # WINTRUST_ACTION_GENERIC_VERIFY_V2 as four little-endian parts.
            'Action.Part1 := $00AAC56B;', 'Action.Part2 := $11D0CD44;', 'Action.Part3 := $C000C28C;', 'Action.Part4 := $EE95C24F;',
            'WTD_CACHE_ONLY_URL_RETRIEVAL = $1000;', 'WTD_REVOKE_NONE = 0;', 'WTD_UI_NONE = 2;',
            'Data.ProviderFlags := WTD_CACHE_ONLY_URL_RETRIEVAL;', 'Data.RevocationChecks := WTD_REVOKE_NONE;',
            'CERT_CHAIN_POLICY_MICROSOFT_ROOT = 7;', 'MicrosoftApplicationRoot = $00020000;', 'Para.Flags := MicrosoftApplicationRoot;',
            "MicrosoftSigner = 'Microsoft Corporation';", 'if Name <> ExpectedSignerName then',
            "ProductNamePrefix = 'Microsoft Visual C++ ';")) {
        Assert-True (@($lines | Where-Object { $_.Trim() -ceq $needed }).Count -eq 1) "garim.iss lacks: $needed"
    }
    # In a release build the expected signer is Microsoft's name.
    $expected = Get-IssFunction $lines 'function ExpectedSignerName: String;'
    $assignments = @($expected | Where-Object { $_ -match ':=' })
    Assert-True ($assignments[0] -ceq 'Result := MicrosoftSigner;') "ExpectedSignerName starts from MicrosoftSigner: $($assignments[0])"
    $identity = Get-IssFunction $lines 'function IsTheRedistributable(const Path: String): Boolean;'
    foreach ($needed in @("if Copy(Name, 1, Length(ProductNamePrefix)) <> ProductNamePrefix then",
            "else if Pos(Lowercase(' Redistributable (' + RuntimeArchName + ')'), Lowercase(Name)) = 0 then",
            'Result := (Major > RuntimeMinMajor) or ((Major = RuntimeMinMajor) and (Minor >= RuntimeMinMinor));')) {
        Assert-True ($identity -ccontains $needed) "IsTheRedistributable lacks: $needed"
    }
    # Microsoft's test roots are never accepted, and nothing names an issuer.
    Assert-True ($text.IndexOf('$00010000', [StringComparison]::OrdinalIgnoreCase) -lt 0) 'the test-root flag $00010000'
    Assert-True ($text -notmatch '(?i)issuer|Code Signing PCA') 'an issuer is named'
    # The four parts, in this order, all required.
    $rule = Get-IssFunction $lines 'function RuntimeIsMicrosofts(const Path: String): Boolean;'
    Assert-Equal 'Result := SignedByMicrosoft(Path);|if Result then|Result := IsTheRedistributable(Path);' `
        (@($rule | Where-Object { $_ -match '^(Result|if)' }) -join '|') 'the rule'
    # The state is closed on every path: the close follows the verify's
    # finally.
    $signed = Get-IssFunction $lines 'function SignedByMicrosoft(const Path: String): Boolean;'
    $verify = [Array]::IndexOf($signed, 'Verdict := WinVerifyTrust(INVALID_HANDLE_VALUE, Action, Data);')
    Assert-True ($verify -gt 0) 'the verify call'
    Assert-Equal 'try' $signed[$verify + 1] 'a try follows the verify'
    $finally = [Array]::IndexOf($signed, 'finally', $verify)
    Assert-True ($finally -gt $verify) 'a finally after the verify'
    Assert-Equal 'Data.StateAction := WTD_STATEACTION_CLOSE;|WinVerifyTrust(INVALID_HANDLE_VALUE, Action, Data);' `
        ($signed[($finally + 1)..($finally + 2)] -join '|') 'the close in that finally'
    Assert-Equal 1 @($lines | Where-Object { $_ -match '\bWTD_STATEACTION_VERIFY;' }).Count 'one verify'
}

Test-Case 'the_copy_reads_through_one_handle_that_shares_only_reading' {
    $lines = Get-IssLines
    Assert-True (@($lines | Where-Object { $_.Trim() -ceq 'FILE_SHARE_READ = 1;' }).Count -eq 1) 'FILE_SHARE_READ is 1'
    $copy = Get-IssFunction $lines 'function CopyIntoRunDir(const Source: String): Boolean;'
    $open = @($copy | Where-Object { $_ -match 'CreateFileW\(' })
    Assert-Equal 1 $open.Count 'one open of the source'
    Assert-True ($open[0] -ceq 'Handle := CreateFileW(Source, GENERIC_READ, FILE_SHARE_READ, 0, OPEN_EXISTING, FILE_FLAG_OPEN_REPARSE_POINT, 0);') "the source open: $($open[0])"
    Assert-True (@($copy | Where-Object { $_ -ceq 'Why := CopyFromHandle(Handle, RunDirFile, Size);' }).Count -eq 1) 'the copy reads that handle'
    $loop = Get-IssFunction $lines 'function CopyFromHandle(Source: Cardinal; const Target: String; Size: Cardinal): String;'
    Assert-True (@($loop | Where-Object { $_ -ceq "while (Result = '') and (Copied < Size) do begin" }).Count -eq 1) 'the loop stops at the size read before it'
    Assert-True (@($loop | Where-Object { $_ -match 'CreateFileW\(Target, GENERIC_WRITE, 0, 0, CREATE_NEW,' }).Count -eq 1) 'the copy is a new file'
}

Test-Case 'the_press_always_leaves_the_page_usable' {
    $lines = Get-IssLines
    $press = Get-IssFunction $lines 'procedure RuntimeButtonClick(Sender: TObject);'
    $begin = [Array]::IndexOf($press, 'begin')
    Assert-Equal 'begin|try' ($press[$begin..($begin + 1)] -join '|') 'the body opens with try'
    Assert-Equal 'finally|RuntimeBusy := False;|ApplyRuntimePageState;|end;|end;' ($press[($press.Count - 5)..($press.Count - 1)] -join '|') 'the body ends with the finally'
    Assert-Equal 1 @($press | Where-Object { $_ -eq 'finally' }).Count 'one finally'
    Assert-True (@($press | Where-Object { $_ -ceq 'if not RunCopyVerified then begin' }).Count -eq 1) 'a second press reuses a verified copy'
    # A press after the runtime has appeared makes no request.
    $installed = [Array]::IndexOf($press, 'if RuntimeIsInstalled then begin')
    $download = @(for ($i = 0; $i -lt $press.Count; $i++) { if ($press[$i] -match '\bDownloadRuntime\b') { $i } })
    Assert-True ($installed -gt 0 -and $download.Count -eq 1 -and $installed -lt $download[0]) 'the press checks the runtime before it downloads'
    $next = Get-IssFunction $lines 'function NextButtonClick(CurPageID: Integer): Boolean;'
    $busy = [Array]::IndexOf($next, 'if RuntimeBusy then begin')
    $page = [Array]::IndexOf($next, 'if (RuntimePage = nil) or (CurPageID <> RuntimePage.ID) then')
    Assert-True ($page -gt 0 -and $busy -eq $page + 2) 'Next on the page tests RuntimeBusy before anything else'
    $deinitialize = Get-IssFunction $lines 'procedure DeinitializeSetup;'
    Assert-True ($deinitialize -contains 'RemoveRunDirAtEnd;') 'DeinitializeSetup removes the run directory'
    # A failed removal is not forgotten: RunDir is cleared only on success.
    $remove = Get-IssFunction $lines 'procedure RemoveRunDir;'
    Assert-Equal 'if DelTree(RunDir, True, True, True) then begin|RunDir := '''';' `
        (@($remove | Where-Object { $_ -match 'DelTree|RunDir :=' }) -join '|') 'RemoveRunDir forgets only a removed directory'
    Assert-True ($remove[2] -ceq 'RunCopyVerified := False;') 'every removal clears the verified flag first'
    # A removal that succeeds after a failed one says so, so a log never
    # ends on a failure for a directory that is gone.
    Assert-True ($remove -ccontains "Log('garim-runtime-copy: the run directory is removed');") 'a later removal is logged'
    # Right after Microsoft's installer: the engine's own 13 tries for a
    # file in use, then the directory again.
    $after = Get-IssFunction $lines 'procedure RemoveRunDirAfterInstaller;'
    Assert-Equal 'RemoveRunDir;|DelayDeleteFile(RunDirFile, 13);|RemoveRunDir;' `
        (@($after | Where-Object { $_ -match '^(RemoveRunDir|DelayDeleteFile)' }) -join '|') 'RemoveRunDirAfterInstaller'
    $installs = Get-IssFunction $lines 'procedure InstallVerifiedRuntime;'
    Assert-Equal 2 @($installs | Where-Object { $_ -ceq 'RemoveRunDirAfterInstaller;' }).Count 'both endings after the installer get the second chance'
    Assert-Equal 0 @($installs | Where-Object { $_ -ceq 'RemoveRunDir;' }).Count 'no plain removal right after the installer'
    $atEnd = Get-IssFunction $lines 'procedure RemoveRunDirAtEnd;'
    foreach ($needed in 'DelayDeleteFile(RunDirFile, 13);', 'RestartReplace(RunDirFile, '''');', 'RestartReplace(RunDir, '''');') {
        Assert-True ($atEnd -ccontains $needed) "RemoveRunDirAtEnd lacks: $needed"
    }
    # Install pressed with the runtime missing: the button while it works,
    # the address alone after a failed press.
    $choice = @($next | Where-Object { $_ -match 'RuntimeButtonEnabled|CustomMessage' })
    Assert-Equal 'if RuntimeButtonEnabled then|SetRuntimeStatus(CustomMessage(''RuntimeStillMissing''))|SetRuntimeStatus(CustomMessage(''RuntimeStillMissingManual''));' `
        ($choice -join '|') 'the sentence follows the button'
    $page = Get-IssFunction $lines 'procedure CreateRuntimePage;'
    Assert-True ($page -ccontains 'Sentence := NewPageLabel(0, CustomMessage(''RuntimeMissingPage''));') 'the page opens with its own sentence'
    Assert-True ($next -contains 'RemoveRunDir') 'Next leaving the page removes the run directory'
}

Test-Case 'the_runtime_page_is_offered_only_in_a_window' {
    $lines = Get-IssLines
    $wizard = Get-IssFunction $lines 'procedure InitializeWizard;'
    Assert-Equal 'if WizardSilent then|Exit;|CreateDoesPage;|if RuntimePageWanted then|CreateRuntimePage;|end;' `
        ($wizard[($wizard.Count - 6)..($wizard.Count - 1)] -join '|') 'InitializeWizard ends with the silent short-cut, then the pages'
    # Offered only when the runtime is the one reason among the refusals
    # that do not wait.
    $wanted = Get-IssFunction $lines 'function RuntimePageWanted: Boolean;'
    Assert-Equal 'Refusal(Token, True);|Result := (Token = ''runtime-missing'') and not IsDowngrade(Installed);' `
        (@($wanted | Where-Object { $_ -match '^(Refusal|Result)' }) -join '|') 'RuntimePageWanted'
    Assert-Equal 'InitializeWizard' ((Get-FunctionsWith $lines '\bCreateRuntimePage;') -join ',') 'the page is made only there'
    Assert-True (@($lines | Where-Object { $_.Trim() -ceq 'if IsDowngrade(Installed) then begin' }).Count -eq 1) 'Refusal asks the same downgrade check'
    Assert-True (@($lines | Where-Object { $_.Trim() -ceq 'Result := Refusal(RefusalToken, False);' }).Count -eq 1) 'PrepareToInstall checks everything, loudly'
}

Test-Case 'the_page_says_garims_sentences_in_order' {
    $lines = Get-IssLines
    $text = Get-IssFunction $lines 'function DoesText(const NewLine: String): String;'
    $names = @($text | ForEach-Object { [regex]::Matches($_, "CustomMessage\('([A-Za-z]+)'\)") } | ForEach-Object { $_.Groups[1].Value })
    Assert-Equal 'DoesFiles|DoesCamera|DoesRemove|DoesUpdate|DoesPrivacy' ($names -join '|') 'the sentences of DoesText'
    Assert-Equal "'{#PrivacyAddress}';|end;" ($text[($text.Count - 2)..($text.Count - 1)] -join '|') 'DoesText ends with the address'
    $defines = @($lines | ForEach-Object { [regex]::Match($_.Trim(), '^#define PrivacyAddress "([^"]+)"$') } | Where-Object { $_.Success })
    Assert-Equal 1 $defines.Count 'one PrivacyAddress'
    Assert-Equal 'https://github.com/ndotcom/garim/blob/main/docs/privacy.md' $defines[0].Groups[1].Value 'PrivacyAddress'
    Assert-True (Test-Path -LiteralPath (Join-Path $repository 'docs\privacy.md') -PathType Leaf) 'docs/privacy.md exists'
}

Test-Case 'the_privacy_address_is_shown_and_never_opened' {
    # The address reaches the script's code in one place, the page's text;
    # no other line can hand it to anything that opens it.
    $lines = Get-IssLines
    $uses = @($lines | Where-Object { $_.Contains('{#PrivacyAddress}') } | ForEach-Object { $_.Trim() })
    Assert-Equal "'{#PrivacyAddress}';" ($uses -join '|') 'the lines that use PrivacyAddress'
    $text = Get-IssFunction $lines 'function DoesText(const NewLine: String): String;'
    Assert-True ($text -ccontains $uses[0]) 'the one use is a line of DoesText'
}

Test-Case 'the_page_wraps_and_scrolls' {
    $page = Get-IssFunction (Get-IssLines) 'procedure CreateDoesPage;'
    foreach ($needed in 'Memo.WordWrap := True;', 'Memo.ScrollBars := ssVertical;', 'Memo.ReadOnly := True;') {
        Assert-True ($page -ccontains $needed) "CreateDoesPage lacks: $needed"
    }
    Assert-Equal 1 @($page | Where-Object { $_.StartsWith('DoesPage := CreateCustomPage(wpWelcome,') }).Count 'the page follows wpWelcome'
}

Test-Case 'the_page_text_can_take_the_focus' {
    # Inno Setup's own licence and memo pages keep their memos focusable,
    # so a keyboard scrolls the text and a screen reader reads it.
    $page = Get-IssFunction (Get-IssLines) 'procedure CreateDoesPage;'
    Assert-Equal 0 @($page | Where-Object { $_ -match 'TabStop' }).Count 'a TabStop line in CreateDoesPage'
}

Test-Case 'the_runtime_page_follows_the_page' {
    $page = Get-IssFunction (Get-IssLines) 'procedure CreateRuntimePage;'
    Assert-Equal 1 @($page | Where-Object { $_.Contains('CreateCustomPage(DoesPage.ID,') }).Count 'the runtime page after DoesPage'
    Assert-Equal 0 @($page | Where-Object { $_.Contains('CreateCustomPage(wpWelcome') }).Count 'the runtime page after wpWelcome'
}

Test-Case 'install_is_captioned_only_on_the_last_page' {
    $changed = Get-IssFunction (Get-IssLines) 'procedure CurPageChanged(CurPageID: Integer);'
    $silent = [Array]::IndexOf($changed, 'if WizardSilent then')
    $condition = @(for ($i = 0; $i -lt $changed.Count; $i++) {
        if ($changed[$i] -ceq 'if (DoesPage <> nil) and (CurPageID = DoesPage.ID) and (RuntimePage = nil) then') { $i }
    })
    Assert-Equal 1 $condition.Count 'the condition line once'
    Assert-True ($silent -gt 0 -and $condition[0] -gt $silent) 'the condition after the silent short-cut'
    Assert-Equal 'WizardForm.NextButton.Caption := SetupMessage(msgButtonInstall);' $changed[$condition[0] + 1] 'the caption under the condition'
}

Test-Case 'back_is_set_only_by_the_runtime_page' {
    # Back is off while the runtime page is busy and on otherwise; no other
    # page touches it, so Inno Setup's own handling holds there.
    $lines = Get-IssLines
    $sets = @($lines | Where-Object { $_.Contains('BackButton.Enabled') } | ForEach-Object { $_.Trim() })
    Assert-Equal 'WizardForm.BackButton.Enabled := not RuntimeBusy;' ($sets -join '|') 'the lines that set Back'
    $apply = Get-IssFunction $lines 'procedure ApplyRuntimePageState;'
    Assert-True ($apply -ccontains $sets[0]) 'the one line is in ApplyRuntimePageState'
}

Test-Case 'the_ready_page_stays_off' {
    # With the Ready page off, Next on the last page starts the installation,
    # which the captioning above relies on.
    $section = Get-IssSection (Get-IssLines) '[Setup]'
    $setup = @($section | Where-Object { $_.Depth -eq 0 } | ForEach-Object { $_.Text })
    foreach ($line in 'DisableReadyPage=yes', 'DisableWelcomePage=yes', 'DisableDirPage=yes', 'DisableProgramGroupPage=yes') {
        Assert-Equal 1 @($setup | Where-Object { $_ -ceq $line }).Count $line
    }
}

Test-Case 'the_command_line_is_read_only_where_it_must_be' {
    # A switch or a {param:} constant could steer the download or the run;
    # the command line is read only for the close-applications refusal, for
    # the update mode's condition and its two arguments, and by test hooks.
    $readers = @('AsksToClosePrograms', 'BoxesSuppressed', 'HasFirstProcess', 'UpdateArguments', 'UpdateMode')
    $all = Read-SourceLines $issPath
    $inHooks = Get-HookRegions $all
    $current = ''
    $found = New-Object Collections.Generic.List[string]
    for ($i = 0; $i -lt $all.Count; $i++) {
        if ($all[$i] -match '^(function|procedure) ([A-Za-z]+)') { $current = $Matches[2] }
        if ($all[$i] -match '^\s*(;|//)') { continue }
        if ($all[$i] -match '(?i)\{param:|ParamStr|ParamCount|GetCmdTail') {
            Assert-True ($inHooks[$i] -or $readers -contains $current) "garim.iss:$($i + 1) reads the command line: $($all[$i])"
            if (-not $found.Contains($current)) { $found.Add($current) }
        }
    }
    Assert-Equal ($readers -join ',') (@($found | Sort-Object) -join ',') 'the functions that read the command line'
    $lines = Get-IssLines
    Assert-Equal 0 @($lines | Where-Object { $_ -match '(?i)GetCmdTail' }).Count 'GetCmdTail'
}

Test-Case 'the_update_mode_needs_a_silent_run_suppressed_boxes_and_a_first_process' {
    # Outside the mode the two switches mean nothing; Garim's start at the
    # end goes through Inno Setup's non-elevated first process only when
    # one exists, which its own /SPAWNWND= parameter tells.
    $lines = Get-IssLines
    $mode = (Get-IssFunction $lines 'function UpdateMode: Boolean;') -join ' '
    foreach ($needed in "(ExpandConstant('{param:' + UpdateEventSwitch + '}') <> '')",
        "(ExpandConstant('{param:' + UpdateHostSwitch + '}') <> '')", ') and WizardSilent and BoxesSuppressed and HasFirstProcess;') {
        Assert-True ($mode.Contains($needed)) "UpdateMode lacks: $needed ($mode)"
    }
    $spawn = @($lines | Where-Object { $_.IndexOf('{param:SPAWNWND}', [StringComparison]::OrdinalIgnoreCase) -ge 0 })
    Assert-Equal 1 $spawn.Count "lines that read {param:SPAWNWND}: $($spawn -join ' | ')"
    Assert-Equal 'HasFirstProcess' ((Get-FunctionsWith $lines '(?i)\{param:SPAWNWND\}') -join ',') 'the function that reads {param:SPAWNWND}'
    $first = Get-IssFunction $lines 'function HasFirstProcess: Boolean;'
    $release = @($first | Where-Object { $_ -match ':=' })
    Assert-True ($release[0] -ceq "Result := ExpandConstant('{param:SPAWNWND}') <> '';") "HasFirstProcess starts from the parameter: $($release[0])"
    $boxes = Get-IssFunction $lines 'function BoxesSuppressed: Boolean;'
    Assert-Equal 1 @($boxes | Where-Object { $_ -ceq "if CompareText(ParamStr(I), '/SUPPRESSMSGBOXES') = 0 then" }).Count 'BoxesSuppressed compares each parameter'
}

Test-Case 'the_update_switches_and_the_event_prefix_are_constants' {
    $lines = Get-IssLines
    $constants = [ordered]@{
        UpdateEventSwitch = "'GARIMUPDATE'"; UpdateHostSwitch = "'GARIMHOST'"; UpdateEventPrefix = "'Local\me.netwalk.garim.update-'"
        UpdateEventDigits = '32'; UpdateOutcomeArgument = "'--update-outcome='"; HostExitBoundMs = '30000'
        ProcessSynchronize = '$00100000'; EventModifyState = '$0002'; WaitObject0 = '0'; ErrorInvalidParameter = '87'
    }
    foreach ($name in $constants.Keys) {
        $line = "$name = $($constants[$name]);"
        Assert-Equal 1 @($lines | Where-Object { $_.Trim() -ceq $line }).Count "the constant line $line"
    }
    # The texts themselves are spelled in those lines and nowhere else.
    foreach ($text in 'GARIMUPDATE', 'GARIMHOST', 'garim.update-', '--update-outcome') {
        $hits = @($lines | Where-Object { $_.IndexOf($text, [StringComparison]::OrdinalIgnoreCase) -ge 0 })
        Assert-Equal 1 $hits.Count "lines that spell ${text}: $($hits -join ' | ')"
    }
    # The arguments' rule: the prefix, then exactly that many lowercase
    # hexadecimal digits; an id of 1 to 10 digits, not all zeros, at most
    # 4294967295.
    $name = Get-IssFunction $lines 'function IsEventName(const Name: String): Boolean;'
    foreach ($needed in 'Result := (Length(Name) = Length(UpdateEventPrefix) + UpdateEventDigits) and',
        '(Copy(Name, 1, Length(UpdateEventPrefix)) = UpdateEventPrefix);',
        "if not (((Name[I] >= '0') and (Name[I] <= '9')) or ((Name[I] >= 'a') and (Name[I] <= 'f'))) then") {
        Assert-True ($name -ccontains $needed) "IsEventName lacks: $needed"
    }
    $id = Get-IssFunction $lines 'function IsHostId(const Id: String): Boolean;'
    foreach ($needed in 'Result := (Length(Id) >= 1) and (Length(Id) <= 10);', "if (Id[I] < '0') or (Id[I] > '9') then",
        "if (Length(Id) = 10) and (Id > '4294967295') then") {
        Assert-True ($id -ccontains $needed) "IsHostId lacks: $needed"
    }
}

# The index in $Body of the one line that is exactly $Line; throws unless
# there is exactly one.
function Get-OnlyIndex([string[]]$Body, [string]$Line) {
    $found = @(for ($i = 0; $i -lt $Body.Count; $i++) { if ($Body[$i] -ceq $Line) { $i } })
    if ($found.Count -ne 1) { throw "expected one line '$Line', found $($found.Count)" }
    return $found[0]
}

Test-Case 'the_host_is_asked_only_after_every_refusal_that_needs_nothing_free' {
    # The mode's arguments are checked with the first refusals; the filters
    # are probed, and Garim asked to close, only after the downgrade check,
    # which comes after the quiet call's end (the wizard's quiet call never
    # asks); the probe of all three files stays last.
    $lines = Get-IssLines
    $refusal = Get-IssFunction $lines 'function Refusal(var Token: String; Quiet: Boolean): String;'
    $order = @(
        (Get-OnlyIndex $refusal "Token := 'close-applications';"),
        (Get-OnlyIndex $refusal 'if UpdateMode and not UpdateArguments(EventName, HostId) then begin'),
        (Get-OnlyIndex $refusal 'if Quiet then'),
        (Get-OnlyIndex $refusal 'if IsDowngrade(Installed) then begin'),
        (Get-OnlyIndex $refusal 'if AnyHeld(1) then begin'),
        (Get-OnlyIndex $refusal 'Asked := AskHostToClose(EventName, HostId);'),
        (Get-OnlyIndex $refusal 'if AnyHeld(0) then begin'))
    for ($i = 1; $i -lt $order.Count; $i++) {
        Assert-True ($order[$i - 1] -lt $order[$i]) "Refusal's steps out of order: $($order -join ', ')"
    }
    Assert-Equal 'Exit;' $refusal[$order[2] + 1] 'the quiet call ends before the downgrade check'
    # Every probe names where it starts: the filters alone (1), or all three
    # files (0) for the last check and the uninstaller.
    $calls = @($lines | Where-Object { $_ -match '\bAnyHeld\b' -and $_ -notmatch '^\s*function ' } | ForEach-Object { $_.Trim() })
    Assert-Equal 'if AnyHeld(1) then begin|if AnyHeld(0) then begin|Result := not AnyHeld(0);' ($calls -join '|') 'the probes'
    $probe = Get-IssFunction $lines 'function AnyHeld(First: Integer): Boolean;'
    Assert-Equal 1 @($probe | Where-Object { $_ -ceq 'for I := First to 2 do' }).Count 'AnyHeld probes from First'
}

Test-Case 'setup_refuses_an_inno_setup_it_has_not_been_read_for' {
    # The update mode trusts Inno Setup's own /SPAWNWND= parameter, read in
    # 6.7.1 to 6.7.4 only. No test can make the bound fire without a newer
    # Inno Setup; this holds it in place.
    $lines = Read-SourceLines $issPath
    $at = [Array]::IndexOf($lines, '#if VER >= EncodeVer(6,7,5)')
    Assert-True ($at -gt 0) 'the upper bound #if VER >= EncodeVer(6,7,5)'
    Assert-True ($lines[$at + 1].Trim().StartsWith('#error Inno Setup above 6.7.4 has not been read for the update mode: ')) "the bound's #error: $($lines[$at + 1])"
    foreach ($needed in 'UpdateMode', 'Setup.MainFunc.pas', 'Setup.SpawnClient.pas', 'is-6_7_4', 'raise this bound') {
        Assert-True ($lines[$at + 1].Contains($needed)) "the bound's #error does not name $needed"
    }
    Assert-Equal '#endif' $lines[$at + 2] 'the bound ends after its #error'
    Assert-Equal 1 @($lines | Where-Object { $_ -ceq '#if VER < EncodeVer(6,7,1)' }).Count 'the lower bound'
}

Test-Case 'each_architecture_has_its_own_machine_and_windows_rules' {
    $lines = Read-SourceLines $issPath
    $start = [Array]::IndexOf($lines, 'ArchitecturesAllowed=x64os')
    Assert-True ($start -gt 0 -and $lines[$start - 1] -eq '#if Arch == "x64"') 'the x64 rules follow #if Arch == "x64"'
    Assert-Equal 'ArchitecturesInstallIn64BitMode=x64os|MinVersion=10.0.19044|#elif Arch == "arm64"' `
        ($lines[($start + 1)..($start + 3)] -join '|') 'x64 rules'
    Assert-Equal 'ArchitecturesAllowed=arm64|ArchitecturesInstallIn64BitMode=arm64|MinVersion=10.0.22000|#endif' `
        ($lines[($start + 4)..($start + 7)] -join '|') 'arm64 rules'
    foreach ($name in 'ArchitecturesAllowed', 'ArchitecturesInstallIn64BitMode', 'MinVersion') {
        Assert-Equal 2 @($lines | Where-Object { $_ -like "$name=*" }).Count "$name once per architecture"
    }
}

Test-Case 'each_arch_gets_every_languages_refusal' {
    $languages = Get-RealLanguages
    $refusals = Get-ArchRefusals (Get-RealInclude 'inno arch refusals')
    $keys = @{ 'x64' = 'installer-needs-x64'; 'arm64' = 'installer-needs-arm64' }
    foreach ($arch in 'x64', 'arm64') {
        Assert-Equal $languages.Count $refusals[$arch].Count "lines in the $arch branch"
        foreach ($language in $languages) {
            $line = "$($language.Name).WindowsVersionNotSupported=$($language.Messages[$keys[$arch]])"
            Assert-Equal 1 @($refusals[$arch] | Where-Object { $_ -ceq $line }).Count "$($language.Name)'s line in the $arch branch"
        }
    }
}

Test-Case 'each_refusal_sentence_states_its_branchs_minimum' {
    # The one message replaced per Setup serves a Windows below MinVersion
    # as well as the wrong processor, so its sentence names the minimum. A
    # MinVersion not in this table fails until the table and the sentence
    # follow it.
    $minimumText = @{ '19044' = '21H2'; '22000' = 'Windows 11' }
    $lines = Read-SourceLines $issPath
    $start = [Array]::IndexOf($lines, 'ArchitecturesAllowed=x64os')
    Assert-True ($start -gt 0 -and $lines[$start - 1] -eq '#if Arch == "x64"') 'the x64 rules follow #if Arch == "x64"'
    Assert-Equal '#elif Arch == "arm64"' $lines[$start + 3] 'the arm64 rules follow the x64 ones'
    $minimum = @{ 'x64' = $lines[$start + 2]; 'arm64' = $lines[$start + 6] }
    # Language name -> Arch -> sentence, as the generated lines carry them.
    $languages = Get-RealLanguages
    $refusals = Get-ArchRefusals (Get-RealInclude 'inno refusal minimum')
    $marker = '.WindowsVersionNotSupported='
    $sentences = @{}
    foreach ($arch in 'x64', 'arm64') {
        foreach ($line in $refusals[$arch]) {
            $at = $line.IndexOf($marker)
            $name = $line.Substring(0, $at)
            if (-not $sentences.ContainsKey($name)) { $sentences[$name] = @{} }
            $sentences[$name][$arch] = $line.Substring($at + $marker.Length)
        }
    }
    foreach ($arch in 'x64', 'arm64') {
        Assert-True ($minimum[$arch] -match '^MinVersion=10\.0\.(\d+)$') "the $arch MinVersion line: $($minimum[$arch])"
        $build = $Matches[1]
        Assert-True ($minimumText.ContainsKey($build)) "MinVersion 10.0.$build of $arch is not in this test's table"
        foreach ($language in $languages) {
            $sentence = $sentences[$language.Name][$arch]
            Assert-True ($sentence.Contains($minimumText[$build])) "$($language.Name) $arch does not name '$($minimumText[$build])': $sentence"
        }
    }
    # The processor and the width of Windows: marks every language keeps as
    # they are (without brackets, which a translation may write full-width);
    # 'Windows 10' so that "Windows 11 21H2" cannot pass for the x64 one.
    # Then the width in English and in Korean words.
    $named = New-Object Collections.Generic.List[object]
    foreach ($language in $languages) {
        foreach ($mark in 'x64', 'Windows 10') { $named.Add(@($language.Name, 'x64', $mark)) }
        $named.Add(@($language.Name, 'arm64', 'ARM64'))
    }
    $named.Add(@('en', 'x64', '64-bit'))
    $named.Add(@('ko', 'x64', ('64' + [char]0xBE44 + [char]0xD2B8)))
    foreach ($row in $named) {
        $sentence = $sentences[$row[0]][$row[1]]
        Assert-True ($sentence.Contains($row[2])) "$($row[0]) $($row[1]) does not name '$($row[2])': $sentence"
    }
    # And neither sentence names what the other Setup needs.
    foreach ($language in $languages) {
        foreach ($row in @(@('arm64', 'x64'), @('arm64', '21H2'), @('x64', 'ARM64'))) {
            $sentence = $sentences[$language.Name][$row[0]]
            Assert-True (-not $sentence.Contains($row[1])) "$($language.Name) $($row[0]) names '$($row[1])': $sentence"
        }
    }
}

Test-Case 'the_script_names_no_language' {
    # Setup's languages and every per-language line come from the generated
    # include; a language named here would escape the generator's checks.
    $all = Read-SourceLines $issPath
    # The second pattern holds over [Code] too: no line of garim.iss, Pascal
    # included, has the form X.Y= (an assignment is X.Y :=).
    foreach ($line in (Get-IssLines)) {
        Assert-True ($line -notmatch '^\s*Name:.*MessagesFile') "a [Languages] entry in garim.iss: $line"
        Assert-True ($line -cnotmatch '^\s*[A-Za-z]+\.[A-Za-z0-9]+\s*=') "a message for one language in garim.iss: $line"
        Assert-True (-not ($line.Contains('_en}') -or $line.Contains('_ko}'))) "a preprocessor string of one language in garim.iss: $line"
        # Inno Setup's section names are compared without regard to case.
        Assert-True (-not ($line.Trim() -eq '[Languages]' -or $line.Trim() -eq '[Messages]')) "a section the include carries, in garim.iss: $line"
    }
    foreach ($needed in '#include MessagesFile', 'UsePreviousLanguage=no', 'ShowLanguageDialog=no') {
        Assert-Equal 1 @($all | Where-Object { $_.Trim() -ceq $needed }).Count "lines '$needed'"
    }
    $setup = Get-IssSection (Get-IssLines) '[Setup]'
    foreach ($directive in 'UsePreviousLanguage=no', 'ShowLanguageDialog=no') {
        $found = @($setup | Where-Object { $_.Text -ceq $directive })
        Assert-True ($found.Count -eq 1 -and $found[0].Depth -eq 0) "$directive in [Setup], outside every #if"
    }
}

Test-Case 'no_code_line_begins_with_a_bracket' {
    # Inno Setup reads any line whose first non-blank character is [ as a
    # section tag, in [Code] too.
    $lines = Read-SourceLines $issPath
    $code = [Array]::IndexOf($lines, '[Code]')
    Assert-True ($code -gt 0) 'a [Code] section'
    for ($i = $code + 1; $i -lt $lines.Count; $i++) {
        Assert-True ($lines[$i] -notmatch '^\s*\[') "garim.iss:$($i + 1) begins with [: $($lines[$i])"
    }
}

# --- Garim Camera's class id and the registry keys named by it ---

Test-Case 'the_class_id_is_a_literal_equal_to_the_header_s' {
    # The script deletes registry keys named by this id, so it holds its own
    # copy (ADR-0021) and a build cannot hand it another.
    $all = Read-SourceLines $issPath
    $at = @(for ($i = 0; $i -lt $all.Count; $i++) { if ($all[$i] -match '^\s*#\s*define\s+Clsid\b') { $i } })
    Assert-Equal 1 $at.Count 'lines that define Clsid'
    $define = [regex]::Match($all[$at[0]], '^#define Clsid "(.*)"$')
    Assert-True $define.Success "the define is not '#define Clsid ""<text>""': $($all[$at[0]])"
    $literal = $define.Groups[1].Value
    $header = Read-SourceLines (Join-Path $repository 'platform\windows\src\garim_transport.h')
    Assert-Equal (Get-TransportClsid $header) $literal "garim.iss's class id against GARIM_CAMERA_CLSID_TEXT"
    Assert-True ($literal -cmatch '^\{[0-9A-F]{8}-[0-9A-F]{4}-[0-9A-F]{4}-[0-9A-F]{4}-[0-9A-F]{12}\}$') "the literal's form: $literal"
    # A build given Clsid is refused first; the define follows unconditionally.
    Assert-True ($at[0] -ge 3) 'the lines before the define'
    Assert-Equal '#ifdef Clsid' $all[$at[0] - 3] 'three lines before the define'
    Assert-True ($all[$at[0] - 2].Trim().StartsWith('#error Clsid is not a parameter')) "two lines before the define: $($all[$at[0] - 2])"
    Assert-Equal '#endif' $all[$at[0] - 1].Trim() 'the line before the define'
    Assert-Equal 0 @($all | Where-Object { $_ -match '^\s*#\s*ifndef\s+Clsid\b' }).Count '#ifndef Clsid lines'
    $uses = @($all | Where-Object { $_.Contains('{#Clsid}') })
    Assert-Equal 1 $uses.Count "lines that expand Clsid: $($uses -join ' | ')"
    Assert-Equal "ClassId = '{#Clsid}';" $uses[0].Trim() 'the one expansion'
}

Test-Case 'registry_keys_are_deleted_in_one_place_after_the_form_check' {
    $lines = Get-IssLines
    Assert-Equal 'DeleteCameraKeys' ((Get-FunctionsWith $lines '\bRegDeleteKeyIncludingSubkeys\(') -join ',') 'functions that delete a registry key'
    $delete = Get-IssFunction $lines 'procedure DeleteCameraKeys(RootKey: Integer);'
    $begin = [Array]::IndexOf($delete, 'begin')
    Assert-True ($begin -gt 0) 'the body of DeleteCameraKeys'
    Assert-Equal ("Id := CameraClassId;|if not IsClassId(Id) then begin|Log('garim: the class id is not one; no registry key is removed');|" +
        'Exit;|end;|RegDeleteKeyIncludingSubkeys(RootKey, ClassKeyPrefix + Id);|RegDeleteKeyIncludingSubkeys(RootKey, CategoryEntryPrefix + Id);|end;') `
        ($delete[($begin + 1)..($delete.Count - 1)] -join '|') 'the body of DeleteCameraKeys'
    # No other registry delete, and the one directory tree removed is the
    # run directory.
    $deletes = @($lines | Where-Object { $_ -match '(?i)\bReg\w*Delete|\bDelTree\b' } | ForEach-Object { $_.Trim() })
    Assert-Equal ('RegDeleteKeyIncludingSubkeys(RootKey, ClassKeyPrefix + Id);|RegDeleteKeyIncludingSubkeys(RootKey, CategoryEntryPrefix + Id);|' +
        'if DelTree(RunDir, True, True, True) then begin') ($deletes -join '|') 'the lines that delete a key or a tree'
    Assert-Equal 'RemoveCameraKeys,RemoveOwnCameraKeys' ((Get-FunctionsWith $lines '\bDeleteCameraKeys\(') -join ',') 'callers of DeleteCameraKeys'
    Assert-Equal 'procedure RemoveCameraKeys;|begin|DeleteCameraKeys(HKLM32);|DeleteCameraKeys(HKLM64);|end;' `
        ((Get-IssFunction $lines 'procedure RemoveCameraKeys;') -join '|') 'RemoveCameraKeys'
    $own = Get-IssFunction $lines 'procedure RemoveOwnCameraKeys(RootKey: Integer; const View: String);'
    $exit = [Array]::IndexOf($own, 'Exit;')
    Assert-True ($exit -gt 0 -and $own[$exit - 1] -ceq "if State = 'other' then") 'RemoveOwnCameraKeys keeps a foreign registration'
    $calls = @(for ($i = 0; $i -lt $own.Count; $i++) { if ($own[$i] -ceq 'DeleteCameraKeys(RootKey);') { $i } })
    Assert-True ($calls.Count -eq 1 -and $calls[0] -gt $exit -and $calls[0] -eq $own.Count - 2) 'RemoveOwnCameraKeys ends with one DeleteCameraKeys(RootKey) after its Exit'
}

Test-Case 'the_class_id_rule_is_the_registry_form' {
    # The lines are pinned here; what the rule answers is the device tests'.
    $rule = Get-IssFunction (Get-IssLines) 'function IsClassId(const S: String): Boolean;'
    foreach ($needed in @('Result := Length(S) = 38;', "1: Result := Result and (C = '{');", "38: Result := Result and (C = '}');",
            "10, 15, 20, 25: Result := Result and (C = '-');",
            "Result := Result and (((C >= '0') and (C <= '9')) or ((C >= 'a') and (C <= 'f')) or ((C >= 'A') and (C <= 'F')));")) {
        Assert-True ($rule -ccontains $needed) "IsClassId lacks: $needed"
    }
}

Test-Case 'the_keys_are_named_from_the_checked_id' {
    $lines = Get-IssLines
    foreach ($constant in "ClassKeyPrefix = 'SOFTWARE\Classes\CLSID\';",
        "CategoryEntryPrefix = 'SOFTWARE\Classes\CLSID\{860BB310-5D01-11d0-BD3B-00A0C911CE86}\Instance\';") {
        Assert-Equal 1 @($lines | Where-Object { $_.Trim() -ceq $constant }).Count "the constant $constant"
    }
    foreach ($pair in @(@('function ClassKey: String;', 'Result := ClassKeyPrefix + CameraClassId;'),
            @('function CategoryEntry: String;', 'Result := CategoryEntryPrefix + CameraClassId;'))) {
        $body = Get-IssFunction $lines $pair[0]
        $assignments = @($body | Where-Object { $_ -match ':=' })
        Assert-Equal $pair[1] ($assignments -join '|') "the assignments of $($pair[0])"
    }
    $body = Get-IssFunction $lines 'function CameraClassId: String;'
    $id = @($body | Where-Object { $_ -match ':=' })
    Assert-True ($id.Count -ge 1 -and $id[0] -ceq 'Result := ClassId;') "CameraClassId starts from ClassId: $($id -join ' | ')"
    # A test build's stand-in is taken only when it is no class id, so no
    # value can choose a real key to delete.
    $standIn = "if RegQueryStringValue(HKLM64, 'SOFTWARE\GarimTest', 'ClassIdIs', StandIn) and not IsClassId(StandIn) then"
    Assert-True ($body -ccontains $standIn) "CameraClassId lacks: $standIn"
    Assert-Equal 'Result := ClassId;|Result := StandIn;' ($id -join '|') 'the assignments of CameraClassId'
}

Test-Case 'the_stand_in_class_id_is_only_ever_1234' {
    # Under a test build the value ClassIdIs names the keys the build reads;
    # it removes nothing by them. The device tests set it only to a text that
    # is no class id.
    $lines = Read-SourceLines (Join-Path $PSScriptRoot 'installer.tests.ps1')
    $sets = @($lines | Where-Object { $_.Contains('ClassIdIs') })
    Assert-Equal 1 $sets.Count "lines of installer.tests.ps1 that name ClassIdIs: $($sets -join ' | ')"
    Assert-Equal "function Set-StandInClassId { Set-Value '64' 'SOFTWARE\GarimTest' 'ClassIdIs' '{1234}' 'String' }" $sets[0] 'the one line'
}

# The line of installer.tests.ps1 that records the release Setup's SHA-256.
$ReleaseHashLine = "[IO.File]::WriteAllText((Join-Path `$OutDir 'release-built.sha256'), (Get-FileHash -LiteralPath `$release.Setup -Algorithm SHA256).Hash.ToLowerInvariant(), (New-Object Text.UTF8Encoding `$false))"

# What is wrong in $Lines (installer.tests.ps1's) with that record, or ''
# when nothing is: the first code line after the one line that builds the
# release variant (blank and comment lines skipped) is exactly
# $ReleaseHashLine.
function Get-ReleaseHashFault([string[]]$Lines) {
    $built = @(for ($i = 0; $i -lt $Lines.Count; $i++) { if ($Lines[$i] -cmatch "^\s*\`$release = New-Variant 'release' ") { $i } })
    if ($built.Count -ne 1) { return "$($built.Count) lines build the release variant, not one" }
    for ($i = $built[0] + 1; $i -lt $Lines.Count; $i++) {
        $code = $Lines[$i].Trim()
        if ($code -eq '' -or $code.StartsWith('#')) { continue }
        if ($code -ceq $ReleaseHashLine) { return '' }
        return "line $($i + 1), the first code line after the release variant is built, is not the hash record: $code"
    }
    return 'no code line follows the release variant'
}

Test-Case 'the_release_setup_is_hashed_right_after_it_is_built' {
    # The release workflow's hash step (release.yml, setup_hash) requires
    # <OutDir>\release-built.sha256 to hold exactly the 64 lower-case hex
    # digits of the Setup it uploads, with no line end and no BOM. Each
    # planted text breaks that and must be found: the line after an
    # Invoke-Setup (the bytes hashed are no longer those built); another
    # variant's Setup; Set-Content (it adds a line end); no
    # ToLowerInvariant (Get-FileHash gives upper case); a path under
    # release\ (the directory the workflow uploads).
    $built = "    `$release = New-Variant 'release' `$Arch `$version"
    $line = "    $ReleaseHashLine"
    $setContent = "    Set-Content -LiteralPath (Join-Path `$OutDir 'release-built.sha256') -Value (Get-FileHash -LiteralPath `$release.Setup -Algorithm SHA256).Hash.ToLowerInvariant()"
    foreach ($planted in @(
            , @($built, '    Assert-ExitCode 0 (Invoke-Setup $release.Setup)', $line)
            , @($built, $line.Replace('$release.Setup', '$test.Setup'))
            , @($built, $setContent)
            , @($built, $line.Replace('.ToLowerInvariant()', ''))
            , @($built, $line.Replace("'release-built.sha256'", "'release\release-built.sha256'")))) {
        Assert-True ((Get-ReleaseHashFault $planted) -ne '') "a planted text passed: $($planted -join ' | ')"
    }
    Assert-Equal '' (Get-ReleaseHashFault @($built, '', '    # a comment', $line)) 'a blank and a comment line between'
    Assert-Equal '' (Get-ReleaseHashFault (Read-SourceLines (Join-Path $PSScriptRoot 'installer.tests.ps1'))) 'installer.tests.ps1'
}

# The addresses on a line that are not on $Allowed and not the loopback
# listener's. An address is every run that starts with the scheme http
# or https, its colon and two slashes, and goes on over the characters an
# address may hold, so two addresses
# joined by "|", or one in quotes or parentheses, are read apart.
function Get-ForeignAddresses([string]$Line, [string[]]$Allowed) {
    $foreign = New-Object Collections.Generic.List[string]
    foreach ($address in [regex]::Matches($Line, '(?i)https?://[A-Za-z0-9._~:/?#@!$&*+,;=%-]*')) {
        if (-not ($address.Value.StartsWith('http://127.0.0.1:') -or $Allowed -ccontains $address.Value)) { $foreign.Add($address.Value) }
    }
    return , $foreign.ToArray()
}

Test-Case 'the_gating_tests_fetch_nothing_from_the_internet' {
    # The names are joined here so that this file does not hold them.
    $fetchers = @(('Invoke-' + 'WebRequest'), ('Invoke-' + 'RestMethod'), ('Start-' + 'BitsTransfer'), ('cu' + 'rl'), ('Web' + 'Client'))
    # The loopback listener; the two permalinks, named for comparison; a
    # reserved name that never resolves (RFC 2606), given to package.ps1 as
    # the source address; the usage text's placeholder; the publisher's
    # address, named for comparison with garim.iss's AppPublisherURL (Setup
    # stores it in the uninstall entry; nothing requests it); and the
    # privacy statement's address, named for comparison with garim.iss's
    # PrivacyAddress (Setup shows it as text; nothing requests it).
    $allowed = @('https://aka.ms/vc14/vc_redist.x64.exe', 'https://aka.ms/vc14/vc_redist.arm64.exe', 'https://example.invalid/garim', 'https://...',
        'https://netwalk.me', 'https://github.com/ndotcom/garim/blob/main/docs/privacy.md')
    # The rule itself: a foreign address beside an allowed one, joined as
    # an expected list would be, is found and nothing else is; an allowed
    # address with more after it is foreign. The foreign name is joined so
    # that this file does not hold it.
    $foreignSample = 'https:' + '//example.com/x'
    $found = Get-ForeignAddresses "'$($allowed[0])|$foreignSample' (`"$($allowed[1])`")" $allowed
    Assert-Equal $foreignSample ($found -join ',') 'the rule on a sample line'
    Assert-Equal "$($allowed[0])x" ((Get-ForeignAddresses "'$($allowed[0])x'" $allowed) -join ',') 'the rule on a longer address'
    Assert-Equal "$($allowed[4])/x" ((Get-ForeignAddresses "'$($allowed[4])/x'" $allowed) -join ',') "the rule on a longer publisher's address"
    Assert-Equal 0 (Get-ForeignAddresses "'$($allowed[0])|$($allowed[1])' http://127.0.0.1:80/a" $allowed).Count 'the rule on allowed addresses'
    foreach ($name in 'installer.tests.ps1', 'installer_scripts.tests.ps1', 'listener.ps1') {
        $lines = Read-SourceLines (Join-Path $PSScriptRoot $name)
        for ($i = 0; $i -lt $lines.Count; $i++) {
            foreach ($word in $fetchers) {
                Assert-True ($lines[$i] -notmatch "(?i)\b$([regex]::Escape($word))\b") "${name}:$($i + 1) holds ${word}: $($lines[$i])"
            }
            $foreign = Get-ForeignAddresses $lines[$i] $allowed
            Assert-Equal 0 $foreign.Count "${name}:$($i + 1) holds the address(es) $($foreign -join ', ')"
        }
    }
}

Test-Case 'the_address_control_is_created_in_one_place' {
    # Every control the script creates, so that none that could carry or
    # open an address appears unnoticed. The memo is the read-only text of
    # the page that says what Setup does: it shows the privacy statement's
    # address and opens nothing.
    $lines = Get-IssLines
    $creations = @($lines | Where-Object { $_ -match '\.Create\(' } | ForEach-Object { $_.Trim() })
    Assert-Equal ('Result := TNewEdit.Create(WizardForm);|Result := TNewStaticText.Create(WizardForm);|RuntimeButton := TNewButton.Create(WizardForm);|' +
        'Memo := TNewMemo.Create(WizardForm);') ($creations -join '|') 'controls created'
    $edit = Get-IssFunction $lines 'function NewAddressEdit(Parent: TWinControl): TNewEdit;'
    Assert-True ($edit -contains 'Result.Text := RuntimeAddress;') 'the address box holds the constant'
    Assert-True ($edit -contains 'Result.ReadOnly := True;') 'the address box is read-only'
    $memo = Get-IssFunction $lines 'procedure CreateDoesPage;'
    Assert-True ($memo -ccontains 'Memo.Text := DoesText(#13#10);') "the memo holds the page's text"
    Assert-True ($memo -ccontains 'Memo.ReadOnly := True;') 'the memo is read-only'
}

Test-Case 'no_program_is_closed_or_shut_down' {
    # The switches that ask Setup to close programs appear only where they
    # are refused (garim.iss), described (its README) and tried to prove
    # the refusal (the device tests); no script passes them to run Setup.
    $refusing = @('garim.iss', 'README.md', 'installer.tests.ps1')
    foreach ($directory in 'platform\windows\installer', 'platform\windows\scripts') {
        foreach ($file in @(Get-ChildItem -LiteralPath (Join-Path $repository $directory) -Recurse -File)) {
            if ($file.FullName -eq $PSCommandPath) { continue }
            $lines = Read-SourceLines $file.FullName
            $words = @('RmShutdown', 'CloseApplications=yes')
            if ($refusing -notcontains $file.Name) { $words += @('/CLOSEAPPLICATIONS', '/FORCECLOSEAPPLICATIONS') }
            foreach ($line in $lines) {
                foreach ($word in $words) {
                    Assert-True ($line.IndexOf($word, [StringComparison]::OrdinalIgnoreCase) -lt 0) "$word in $($file.Name): $line"
                }
            }
        }
    }
}

Test-Case 'the_filters_are_listed_first_x86_before_native' {
    # The copy walks [Files] in order, so a filter loaded between the
    # in-use check and the copy fails the run before the host and ONNX
    # Runtime are replaced; the registration order (x86 first) is what the
    # failed-first-install test relies on.
    $lines = Get-IssLines
    $start = [Array]::IndexOf($lines, '[Files]')
    Assert-True ($start -gt 0) 'a [Files] section'
    $sources = New-Object Collections.Generic.List[string]
    for ($i = $start + 1; $i -lt $lines.Count -and $lines[$i] -notmatch '^\s*\['; $i++) {
        if ($lines[$i] -match '^Source: "([^"]+)"') { $sources.Add($Matches[1]) }
    }
    Assert-Equal '{#StageDir}\filters\garim-camera-x86.dll|{#StageDir}\filters\{#NativeFilter}|{#StageDir}\*' ($sources -join '|') 'sources in order'
    Assert-True (@($lines | Where-Object { $_ -like 'Source: "{#StageDir}\*";*Excludes: "\filters\*";*' }).Count -eq 1) 'the stage entry leaves out the filters'
}

# A name the generated header garim_transport.h defines as a wide string.
function Get-HeaderWideName([string]$Name) {
    $header = Read-SourceLines (Join-Path $repository 'platform\windows\src\garim_transport.h')
    $pattern = '^#define GARIM_' + $Name + ' L"([^"\\]+)"$'
    $found = @($header | ForEach-Object { [regex]::Match($_, $pattern) } | Where-Object { $_.Success })
    if ($found.Count -ne 1) { throw "garim_transport.h defines GARIM_$Name $($found.Count) times" }
    return $found[0].Groups[1].Value
}

# The filter starts the host only from <Program Files>\<directory>\<filters>
# and only <Program Files>\<directory>\<host file> (host_start.h), with the
# generated header's names; Setup must install exactly there.
Test-Case 'setup_installs_where_the_filter_looks' {
    $why = 'a filter installed elsewhere than the filter''s names say does not start the host'
    $directory = Get-HeaderWideName 'INSTALL_DIRECTORY_NAME'
    $filters = Get-HeaderWideName 'FILTERS_DIRECTORY_NAME'
    $hostFile = Get-HeaderWideName 'HOST_FILE_NAME'
    $all = @((Read-SourceLines $issPath) | ForEach-Object { $_.Trim() })
    foreach ($line in @("DefaultDirName={commonpf64}\$directory", 'UsePreviousAppDir=no', 'DisableDirPage=yes')) {
        Assert-Equal 1 @($all | Where-Object { $_ -ceq $line }).Count "$line ($why)"
    }
    $named = @($all | ForEach-Object { [regex]::Match($_, "^HostFile = '([^']+)';") } | Where-Object { $_.Success })
    Assert-Equal 1 $named.Count "one HostFile constant ($why)"
    Assert-Equal $hostFile $named[0].Groups[1].Value "HostFile ($why)"
    Assert-Equal 1 @($all | Where-Object { $_ -clike 'Source: "{#StageDir}\`*"; DestDir: "{app}"; *' }).Count "the host's destination {app} ($why)"
    $expected = @(
        'Source: "{#StageDir}\<f>\garim-camera-x86.dll"; DestDir: "{app}\<f>"; Flags: ignoreversion regserver 32bit',
        'Source: "{#StageDir}\<f>\{#NativeFilter}"; DestDir: "{app}\<f>"; Flags: ignoreversion regserver 64bit',
        'Source: "{#StageDir}\*"; DestDir: "{app}"; Excludes: "\<f>\*"; Flags: ignoreversion recursesubdirs createallsubdirs',
        'Type: files; Name: "{app}\<f>\*.tmp"',
        "1: Result := GuardedDir + '\<f>\garim-camera-x86.dll';",
        "2: Result := GuardedDir + '\<f>\' + NativeFilter;",
        "Result := ExpandConstant('{app}\<f>\garim-camera-x86.dll')",
        "Result := ExpandConstant('{app}\<f>\') + NativeFilter;") | ForEach-Object { $_.Replace('<f>', $filters) }
    $spelled = @($all | Where-Object { $_.IndexOf('\' + $filters, [StringComparison]::OrdinalIgnoreCase) -ge 0 })
    Assert-Equal ($expected -join ' | ') ($spelled -join ' | ') "every line that spells the filters' directory ($why)"
    $fixed = Get-IssFunction (Read-SourceLines $issPath) 'function FixedDir: String;'
    Assert-Equal 1 @($fixed | Where-Object { $_ -ceq "Result := ExpandConstant('{commonpf64}\$directory');" }).Count `
        "FixedDir, which the refusal of another directory compares with ($why)"
}

Test-Case 'garim_is_recognised_by_the_hosts_staged_file_name' {
    $staged = @((Read-SourceLines (Join-Path $scripts 'package.ps1')) | ForEach-Object { [regex]::Match($_, "New-StageEntry \`$HostExe '([^']+)'") } |
            Where-Object { $_.Success } | ForEach-Object { $_.Groups[1].Value })
    Assert-Equal 1 $staged.Count 'one host entry in the stage list'
    $issLines = Get-IssLines
    $named = @($issLines | ForEach-Object { [regex]::Match($_, "^\s*HostFile = '([^']+)';") } |
            Where-Object { $_.Success } | ForEach-Object { $_.Groups[1].Value })
    Assert-Equal 1 $named.Count 'one HostFile constant in garim.iss'
    Assert-Equal $staged[0] $named[0] 'the host file garim.iss recognises and the one package.ps1 stages'
}

Test-Case 'garim_is_recognised_by_its_process_path' {
    $issLines = Get-IssLines
    $byName = @($issLines | Where-Object { $_ -match '(?<!Holder)IsGarim\(' })
    Assert-Equal 0 $byName.Count "lines that call IsGarim: $($byName -join ' | ')"
    # Two opens: a holder's, to read its path; Garim's in the update mode,
    # to wait for its end and read its path.
    $opens = @($issLines | Where-Object { $_ -match '\bOpenProcess\(' -and $_ -notmatch '^\s*function ' } | ForEach-Object { $_.Trim() })
    Assert-Equal ('Process := OpenProcess(ProcessQueryLimitedInformation, 0, Holder.ProcessId);|' +
        'Process := OpenProcess(ProcessSynchronize or ProcessQueryLimitedInformation, 0, HostId);') ($opens -join '|') 'the OpenProcess calls'
    Assert-Equal 'HolderIsGarim,AskHostToClose' ((Get-FunctionsWith $issLines '\bOpenProcess\(') -join ',') 'the functions that open a process'
    # One comparison of the path, which both use.
    Assert-Equal 'IsInstalledHost' ((Get-FunctionsWith $issLines '\bQueryFullProcessImageNameW\(') -join ',') 'the path is read in one place'
    Assert-Equal 'HolderIsGarim,AskHostToClose' ((Get-FunctionsWith $issLines '\bIsInstalledHost\(') -join ',') 'the callers of IsInstalledHost'
    $installed = Get-IssFunction $issLines 'function IsInstalledHost(Process: Cardinal): Boolean;'
    Assert-Equal 1 @($installed | Where-Object { $_ -ceq "Result := CompareText(Copy(Buffer, 1, Size), GuardedDir + '\' + HostFile) = 0;" }).Count 'the comparison with the installed host'
    $body = Get-IssFunction $issLines 'function HolderIsGarim(const Holder: THolder): Boolean;'
    $try = [Array]::IndexOf($body, 'try')
    $finally = [Array]::IndexOf($body, 'finally')
    Assert-True ($try -gt 0 -and $finally -gt $try) 'HolderIsGarim has a try..finally'
    Assert-Equal 'Result := IsInstalledHost(Process);' (@($body[($try + 1)..($finally - 1)]) -join '|') 'HolderIsGarim asks IsInstalledHost'
    $closes = @($body[($finally + 1)..($body.Count - 1)] | Where-Object { $_ -match '^CloseHandle\(' })
    Assert-Equal 1 $closes.Count 'CloseHandle calls after finally'
    foreach ($function in $body, $installed) {
        foreach ($word in '.Name', 'Log(') {
            $found = @($function | Where-Object { $_.Contains($word) })
            Assert-Equal 0 $found.Count "$($function[0]) lines with $word"
        }
    }
}

# The lines of AskHostToClose, the one function that asks Garim to close.
function Get-AskHostToClose {
    return , (Get-IssFunction (Get-IssLines) 'function AskHostToClose(const EventName: String; HostId: Cardinal): String;')
}

Test-Case 'the_event_is_only_opened_to_be_set' {
    $lines = Get-IssLines
    Assert-Equal 'AskHostToClose' ((Get-FunctionsWith $lines '\bOpenEventW\(') -join ',') 'the functions that open an event'
    Assert-Equal 'AskHostToClose' ((Get-FunctionsWith $lines '\bSetEvent\(') -join ',') 'the functions that set an event'
    $ask = Get-AskHostToClose
    $opens = @($ask | Where-Object { $_ -match '\bOpenEventW\(' })
    Assert-Equal 'Event := OpenEventW(EventModifyState, 0, EventName);' ($opens -join '|') 'the one open of the event'
    Assert-Equal 'UpdateAsked := SetEvent(Event);' (@($ask | Where-Object { $_ -match '\bSetEvent\(' }) -join '|') 'the one set of the event'
    foreach ($word in 'ResetEvent', 'PulseEvent', 'CreateEvent', 'WaitForMultipleObjects') {
        Assert-Equal 0 @($lines | Where-Object { $_.Contains($word) }).Count "garim.iss names $word"
    }
}

Test-Case 'asking_the_host_leaks_no_handle' {
    # No Exit anywhere in the function: each handle's try..finally runs to
    # its end, and the process is closed before the last probe.
    $ask = Get-AskHostToClose
    Assert-Equal 0 @($ask | Where-Object { $_ -match '\bExit\b' }).Count 'Exit in AskHostToClose'
    Assert-Equal 2 @($ask | Where-Object { $_ -ceq 'try' }).Count 'try in AskHostToClose'
    Assert-Equal 2 @($ask | Where-Object { $_ -ceq 'finally' }).Count 'finally in AskHostToClose'
    Assert-Equal 1 @($ask | Where-Object { $_ -ceq 'CloseHandle(Process);' }).Count 'CloseHandle(Process)'
    Assert-Equal 1 @($ask | Where-Object { $_ -ceq 'CloseHandle(Event);' }).Count 'CloseHandle(Event)'
    Assert-Equal 2 @($ask | Where-Object { $_ -match '\bCloseHandle\(' }).Count 'CloseHandle'
    # Each close is the first line of its finally.
    foreach ($at in @(for ($i = 0; $i -lt $ask.Count; $i++) { if ($ask[$i] -ceq 'finally') { $i } })) {
        Assert-True ($ask[$at + 1] -match '^CloseHandle\((Process|Event)\);$') "after a finally: $($ask[$at + 1])"
    }
}

Test-Case 'the_host_s_session_is_compared_before_it_is_opened' {
    # A program of another session is never opened (ADR-0027): the session
    # is asked before the open and again once the open handle holds the id.
    $ask = Get-AskHostToClose
    $queries = @(for ($i = 0; $i -lt $ask.Count; $i++) { if ($ask[$i] -match '\bProcessIdToSessionId\(HostId, HostSession\)') { $i } })
    $open = Get-OnlyIndex $ask 'Process := OpenProcess(ProcessSynchronize or ProcessQueryLimitedInformation, 0, HostId);'
    $path = @(for ($i = 0; $i -lt $ask.Count; $i++) { if ($ask[$i] -match '\bIsInstalledHost\(') { $i } })
    Assert-Equal 2 $queries.Count "the host's session is asked twice"
    Assert-True ($queries[0] -lt $open -and $open -lt $queries[1] -and $queries[1] -lt $path[0]) "session, open, session, path: $($queries -join ',') $open $($path -join ',')"
    $compares = @($ask | Where-Object { $_.Contains('(HostSession <> Mine)') })
    Assert-Equal 2 $compares.Count 'both answers are compared with Setup''s own session'
    Assert-Equal 1 @($ask | Where-Object { $_.Contains('SetupSession(Mine)') }).Count 'Setup''s own session'
    Assert-Equal 0 @($ask | Where-Object { $_.Contains('OwnSession(') }).Count 'OwnSession, which turns session 0 into unknown'
    $own = Get-IssFunction (Get-IssLines) 'function SetupSession(var Session: Cardinal): Boolean;'
    Assert-True (@($own | Where-Object { $_ -match ':=' })[0] -ceq 'Result := ProcessIdToSessionId(GetCurrentProcessId, Session);') 'SetupSession reads this process''s session'
}

Test-Case 'the_mode_s_own_refusals_say_garim_update' {
    $refusal = Get-IssFunction (Get-IssLines) 'function Refusal(var Token: String; Quiet: Boolean): String;'
    $texts = @($refusal | Where-Object { $_ -match "^Result := 'garim-update: " })
    Assert-Equal "Result := 'garim-update: update-arguments';|Result := 'garim-update: in-use';|Result := 'garim-update: ' + Asked;" `
        ($texts -join '|') 'the texts of the mode''s own refusals'
}

Test-Case 'garim_is_started_in_one_place_after_the_host_was_asked' {
    # Setup starts a program of Garim's only in the update mode, once it
    # has set Garim's event, through Inno Setup's non-elevated first
    # process (ExecAsOriginalUser); never by Exec (the one Exec is the
    # runtime installer's, the_runtime_installer_is_started_with_exec_from_the_run_directory)
    # nor from a [Run] section (setup_contacts_one_address_only).
    $lines = Get-IssLines
    Assert-Equal 'StartGarimAfterUpdate' ((Get-FunctionsWith $lines '\bExecAsOriginalUser\(') -join ',') 'the function that starts Garim'
    $start = Get-IssFunction $lines 'procedure StartGarimAfterUpdate;'
    $exec = @(for ($i = 0; $i -lt $start.Count; $i++) { if ($start[$i] -match '\bExecAsOriginalUser\(') { $i } })
    Assert-Equal 1 $exec.Count 'one ExecAsOriginalUser'
    Assert-Equal 'try' $start[$exec[0] - 1] 'the start is inside try'
    Assert-True ($start[$exec[0]] -ceq 'Started := ExecAsOriginalUser(GuardedDir + ''\'' + HostFile, UpdateOutcomeArgument + Token, GuardedDir, SW_SHOWNORMAL,') `
        "the program, its argument and its directory: $($start[$exec[0]])"
    Assert-Equal 'ewNoWait, Code);|except|Started := False;|end;|if not Started then|Log(''garim-update: start-failed'');' `
        ($start[($exec[0] + 1)..($exec[0] + 6)] -join '|') 'a start that raises or fails starts nothing and says so'
    $calls = @($lines | Where-Object { $_ -match '\bStartGarimAfterUpdate\b' -and $_ -notmatch '^procedure ' } | ForEach-Object { $_.Trim() })
    Assert-Equal 'StartGarimAfterUpdate;' ($calls -join '|') 'one call'
    $deinitialize = Get-IssFunction $lines 'procedure DeinitializeSetup;'
    $at = Get-OnlyIndex $deinitialize 'StartGarimAfterUpdate;'
    Assert-Equal 'if UpdateMode and UpdateAsked then' $deinitialize[$at - 1] 'the start only after the event was set'
    Assert-Equal 'end;' $deinitialize[$at + 1] 'the start is the last step of DeinitializeSetup'
    Assert-Equal 'UpdateAsked := SetEvent(Event);' (@($lines | Where-Object { $_ -match '\bUpdateAsked :=' } | ForEach-Object { $_.Trim() }) -join '|') 'UpdateAsked is set where the event is set'
}

Test-Case 'installed_means_the_install_step_completed' {
    $lines = Get-IssLines
    $done = @($lines | Where-Object { $_ -match '\bInstallDone :=' } | ForEach-Object { $_.Trim() })
    Assert-Equal 'InstallDone := True;' ($done -join '|') 'InstallDone is set once'
    $step = Get-IssFunction $lines 'procedure CurStepChanged(CurStep: TSetupStep);'
    $at = Get-OnlyIndex $step 'InstallDone := True;'
    Assert-Equal 'if CurStep = ssPostInstall then' $step[$at - 1] 'InstallDone after the install step'
    $start = Get-IssFunction $lines 'procedure StartGarimAfterUpdate;'
    Assert-Equal ('if InstallDone then|Token := ''installed''|else if UpdateHeldByGarim then|Token := ''held-by-garim''|' +
        'else if UpdateLastProbeHeld then|Token := ''in-use''|else|Token := ''failed'';') `
        (@($start | Where-Object { $_ -match "^(if InstallDone|else|Token := )" }) -join '|') 'the token'
    Assert-Equal 0 @($start | Where-Object { $_.Contains('CopyStarted') }).Count 'the token does not read CopyStarted'
}

Test-Case 'the_held_flags_are_set_only_at_the_last_probe_in_the_mode' {
    # The last probe's refusal is remembered for the end, in the mode only,
    # and whether its holder was Garim itself (ADR-0029's amendment).
    $lines = Get-IssLines
    $refusal = Get-IssFunction $lines 'function Refusal(var Token: String; Quiet: Boolean): String;'
    $last = Get-OnlyIndex $refusal 'if AnyHeld(0) then begin'
    $held = Get-OnlyIndex $refusal 'UpdateLastProbeHeld := True;'
    Assert-True ($held -gt $last) 'UpdateLastProbeHeld is set in the last probe''s refusal'
    Assert-Equal 'if UpdateMode then begin' $refusal[$held - 1] 'UpdateLastProbeHeld in the mode only'
    $byGarim = 'UpdateHeldByGarim := Holders = HolderGarim;'
    Assert-Equal 1 @($lines | Where-Object { $_.Trim() -ceq $byGarim }).Count 'UpdateHeldByGarim is set once in the script'
    Assert-Equal $byGarim $refusal[$held + 1] 'UpdateHeldByGarim directly below UpdateLastProbeHeld'
    # HolderGarim is the value HolderSentence gives for Garim: its literal
    # is spelled once, in the constant's line ('Garim' is another text).
    $constant = Get-OnlyIndex @($lines | ForEach-Object { $_.Trim() }) "HolderGarim = 'garim';"
    $spelled = @(for ($i = 0; $i -lt $lines.Count; $i++) { if ($lines[$i].IndexOf("'garim'", [StringComparison]::Ordinal) -ge 0) { $i } })
    Assert-Equal "$constant" ($spelled -join ',') 'the literal garim is spelled in the constant''s line only'
    $sentence = Get-IssFunction $lines 'function HolderSentence(var LogValue: String): String;'
    Assert-Equal 1 @($sentence | Where-Object { $_ -ceq 'LogValue := HolderGarim;' }).Count 'HolderSentence gives the constant for Garim'
}

Test-Case 'the_host_exit_bound_is_thirty_seconds_in_a_release_build' {
    $lines = Get-IssLines
    $bound = Get-IssFunction $lines 'function HostExitBound: Cardinal;'
    Assert-True (@($bound | Where-Object { $_ -match ':=' })[0] -ceq 'Result := HostExitBoundMs;') 'HostExitBound starts from the constant'
    $ask = Get-AskHostToClose
    $waits = @($ask | Where-Object { $_ -match '\bWaitForSingleObject\(' })
    Assert-Equal 'if WaitForSingleObject(Process, HostExitBound) <> WaitObject0 then' ($waits -join '|') 'the one wait for Garim''s end'
    $ended = Get-IssFunction $lines 'function HasEnded(Process: Cardinal): Boolean;'
    Assert-Equal 1 @($ended | Where-Object { $_ -ceq 'Result := WaitForSingleObject(Process, 0) = WaitObject0;' }).Count 'HasEnded waits not at all'
    Assert-Equal 'HasEnded,AskHostToClose' ((Get-FunctionsWith $lines '\bWaitForSingleObject\(') -join ',') 'the functions that wait'
}

Test-Case 'every_custom_message_the_script_reads_is_generated' {
    # CustomMessage with an unknown name fails only when Setup runs.
    # NeedsX64 and NeedsArm64 hold digits and are not matched here: nothing
    # reads them through CustomMessage (the generated [Messages] lines carry
    # their text).
    $issLines = Get-IssLines
    $used = @($issLines | ForEach-Object { [regex]::Matches($_, "CustomMessage\('([A-Za-z]+)'\)") } | ForEach-Object { $_.Groups[1].Value } |
            Sort-Object -Unique)
    foreach ($name in $used) {
        Assert-True (@($InstallerMessageNames.Values) -contains $name) "garim.iss reads $name, which installer_messages.ps1 does not write"
    }
    foreach ($name in 'InUseGarim', 'InUseNamed', 'InUseNamedMore', 'InUseOtherAccount', 'InUseGeneric', 'RuntimeMissing',
        'RuntimeDownloadButton', 'RuntimeDownloadNote', 'RuntimeDownloading', 'RuntimeInstalling', 'RuntimeDone',
        'RuntimeDoneRestart', 'RuntimeInstallerBusy', 'RuntimeFailed', 'RuntimeStillMissing', 'RuntimeStillMissingManual',
        'RuntimeMissingPage') {
        Assert-True ($used -contains $name) "garim.iss does not read $name"
    }
}

} finally {
    # Only the directory this run created above, by its exact path.
    Remove-Item -LiteralPath $scratch -Recurse -Force
}
if ($script:Failures -gt 0) {
    [Console]::Out.WriteLine("$($script:Failures) failed")
    exit 1
}
[Console]::Out.WriteLine('all passed')
exit 0
