# SPDX-License-Identifier: GPL-3.0-or-later
#
# Tests the parts of package.ps1 and installer_messages.ps1 that need no
# Visual Studio, no dumpbin and no Inno Setup: the stage list against a
# fake repository, the copy and the list of installed files, the fluent
# reader, the import and runtime rules, the version, tag and output names,
# the PE header reader and the CLSID reader. Written for Windows PowerShell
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
        'assets\covers\health-mask\LICENSE', 'assets\covers\health-mask\LICENSE-2.0.txt'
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

# Two fake runtime files under the tree, as Get-RuntimeFiles describes them.
function New-FakeRuntimeFiles($Tree) {
    $files = New-Object Collections.Generic.List[object]
    foreach ($name in 'vcruntime140.dll', 'msvcp140.dll') {
        $source = Join-Path $Tree.Root "redist\$name"
        Write-TestFile $source $name
        $files.Add([pscustomobject]@{ Source = $source; Destination = $name; Version = '14.44.35211.0'; Redistributable = '14.44.35112' })
    }
    return , $files.ToArray()
}

function New-Linker([string]$Name, [int]$Major, [int]$Minor) {
    return [pscustomobject]@{ Name = $Name; Major = $Major; Minor = $Minor }
}

# The seven messages as fluent lines, joined by $Newline.
function Get-FluentText([string]$Newline, [string[]]$Skip = @()) {
    $lines = @('# a comment', '')
    foreach ($key in $InstallerMessageNames.Keys) {
        if ($Skip -contains $key) { continue }
        $lines += '# draft (test): not yet confirmed'
        $lines += "$key = Text of $key."
    }
    return ($lines -join $Newline) + $Newline
}

$expectedStage = @(
    'garim-app.exe', 'onnxruntime.dll', 'filters\garim-camera-x86.dll', 'filters\garim-camera-x64.dll',
    'models\MANIFEST.toml',
    'models\yunet\LICENSE', 'models\yunet\MODEL_CARD.md', 'models\yunet\yunet.onnx',
    'models\face\LICENSE', 'models\face\NOTICE', 'models\face\MODEL_CARD.md', 'models\face\face.onnx',
    'licenses\LICENSE', 'licenses\THIRD_PARTY.md', 'licenses\THIRD_PARTY_LICENSES.html',
    'licenses\assets\fonts\pretendard\OFL.txt',
    'licenses\assets\covers\emoji\LICENSE', 'licenses\assets\covers\emoji\LICENSE-2.0.txt',
    'licenses\assets\covers\health-mask\LICENSE', 'licenses\assets\covers\health-mask\LICENSE-2.0.txt',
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
}

Test-Case 'the_required_asset_licences_match_the_release_script' {
    $shell = Read-SourceLines (Join-Path $repository 'scripts\package_asset_licences.sh')
    $named = @($shell | ForEach-Object { [regex]::Matches($_, 'assets/[A-Za-z0-9._/-]+') } | ForEach-Object { $_.Value } |
            Sort-Object -Unique)
    Assert-Equal (@($RequiredAssetLicences | Sort-Object) -join '|') ($named -join '|') 'required asset licences'
}

Test-Case 'copy_stage_writes_the_records_and_refuses_an_existing_directory' {
    $tree = New-FakeTree 'copy'
    $list = Get-FakeStageList $tree 'x64'
    $runtime = New-FakeRuntimeFiles $tree
    $stage = Join-Path $tree.Root 'out dir\stage\Garim'
    Copy-Stage $stage $list $runtime (Get-SourceNotice 'https://example.org/garim' 'v0.1.0' $false)
    $record = [IO.File]::ReadAllText((Join-Path $stage 'licenses\RUNTIME.txt'))
    Assert-True ($record.Contains('vcruntime140.dll 14.44.35211.0')) "RUNTIME.txt: $record"
    Assert-True ($record.Contains('14.44.35112')) "RUNTIME.txt names the redistributable: $record"
    Assert-True (-not $record.Contains($tree.Root)) "RUNTIME.txt holds no build-machine path: $record"
    Assert-Equal "Source code of this version of Garim: https://example.org/garim, tag v0.1.0`r`n" `
        ([IO.File]::ReadAllText((Join-Path $stage 'licenses\SOURCE.txt'))) 'SOURCE.txt'
    Assert-Throws { Copy-Stage $stage $list $runtime 'x' } 'exists'
}

Test-Case 'the_installed_list_is_ordinal_and_names_every_staged_file' {
    $tree = New-FakeTree 'installed list'
    $list = Get-FakeStageList $tree 'x64'
    $runtime = New-FakeRuntimeFiles $tree
    $stage = Join-Path $tree.Root 'out dir\stage\Garim'
    Copy-Stage $stage $list $runtime 'source'
    $listFile = Join-Path $tree.Root 'out dir\garim-0.1.0-windows-x64-setup.files.txt'
    $returned = Write-InstalledList $stage $listFile
    [string[]]$expected = @($expectedStage) + @('vcruntime140.dll', 'msvcp140.dll', 'licenses\RUNTIME.txt', 'licenses\SOURCE.txt')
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
}

Test-Case 'the_source_notice_names_the_repository_and_the_tag' {
    Assert-Equal "Source code of this version of Garim: https://example.org/garim, tag v0.1.0`r`n" `
        (Get-SourceNotice 'https://example.org/garim' 'v0.1.0' $false) 'release'
    $test = Get-SourceNotice 'https://example.org/garim' 'v0.1.0' $true
    Assert-True ($test.Contains('test build')) "says it is a test build: $test"
    Assert-True ($test.Contains('https://example.org/garim') -and $test.Contains('tag v0.1.0')) "names the place: $test"
    Assert-True (-not $test.Contains('-test')) "the tag has no suffix: $test"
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
    Assert-Throws { ConvertTo-InnoMessages $english $korean 'en.ftl' 'ko.ftl' } '^ko\.ftl: key installer-settings-left is missing'
    Assert-Throws { ConvertTo-InnoMessages $korean $english 'en.ftl' 'ko.ftl' } '^en\.ftl: key installer-settings-left is missing'
    $extra = @((Get-FluentText "`n") -split "`n") + 'installer-something-else = More.'
    Assert-Throws { Read-InstallerMessages $extra 'ko.ftl' } '^ko\.ftl:\d+: unknown key installer-something-else'
    $twice = @((Get-FluentText "`n") -split "`n") + 'installer-in-use = Again.'
    Assert-Throws { Read-InstallerMessages $twice 'ko.ftl' } 'appears twice'
}

Test-Case 'messages_refuse_a_placeable' {
    Assert-Throws { Read-InstallerMessages @('# c', 'installer-in-use = { $app } is open.') 'en.ftl' } '^en\.ftl:2: a placeable'
    Assert-Throws { Read-InstallerMessages @('installer-in-use = closing } brace') 'en.ftl' } '^en\.ftl:1: a placeable'
    Assert-Throws { Read-InstallerMessages @('installer-in-use = Text', '    .title = Title') 'en.ftl' } '^en\.ftl:2: a continuation or attribute'
    Assert-Throws { Read-InstallerMessages @('installer-in-use =', '    Text on the next line') 'en.ftl' } '^en\.ftl:1: not a one-line'
    Assert-Throws { Read-InstallerMessages @('installer-in-use = 100% sure') 'en.ftl' } '^en\.ftl:1: a percent sign'
    Assert-Throws { Read-InstallerMessages @('-term = Garim') 'en.ftl' } '^en\.ftl:1: not a one-line'
}

Test-Case 'messages_refuse_a_control_character' {
    Assert-Throws { Read-InstallerMessages @("installer-in-use = Close it`rand try again.") 'en.ftl' } '^en\.ftl:1: a control character'
    Assert-Throws { Read-InstallerMessages @("installer-in-use = Close it`tand try again.") 'en.ftl' } '^en\.ftl:1: a control character'
    Assert-Throws { Read-InstallerMessages @('# c', "installer-in-use = Trailing carriage return`r") 'en.ftl' } '^en\.ftl:2: a control character'
}

Test-Case 'messages_refuse_a_tab_indented_line' {
    Assert-Throws { Read-InstallerMessages @('installer-in-use = Text', "`t.title = Title") 'en.ftl' } '^en\.ftl:2: a continuation or attribute'
}

Test-Case 'messages_read_crlf_and_lf_alike' {
    $lf = Join-Path $scratch 'lf.ftl'
    $crlf = Join-Path $scratch 'crlf.ftl'
    [IO.File]::WriteAllText($lf, (Get-FluentText "`n"), $utf8)
    [IO.File]::WriteAllText($crlf, (Get-FluentText "`r`n"), $utf8)
    $fromLf = Read-InstallerMessages (Read-SourceLines $lf) $lf
    $fromCrlf = Read-InstallerMessages (Read-SourceLines $crlf) $crlf
    Assert-Equal 7 $fromLf.Count 'messages from LF'
    foreach ($key in $InstallerMessageNames.Keys) {
        Assert-Equal $fromLf[$key] $fromCrlf[$key] $key
        Assert-Equal "Text of $key." $fromCrlf[$key] "$key from CRLF"
    }
}

Test-Case 'messages_read_a_file_that_starts_with_a_byte_order_mark' {
    $path = Join-Path $scratch 'bom.ftl'
    # The first line is a message, so a mark left in the text would break it.
    $text = "installer-in-use = First.`r`n" + (Get-FluentText "`r`n" @('installer-in-use'))
    [IO.File]::WriteAllText($path, $text, (New-Object Text.UTF8Encoding($true)))
    Assert-Equal 0xEF ([IO.File]::ReadAllBytes($path)[0]) 'the file starts with the mark'
    $messages = Read-InstallerMessages (Read-SourceLines $path) $path
    Assert-Equal 'First.' $messages['installer-in-use'] 'first message'
    Assert-Equal 7 $messages.Count 'messages'
}

Test-Case 'a_relative_out_lands_under_the_current_location' {
    $here = Join-Path $scratch 'current location'
    New-Item -ItemType Directory -Path $here | Out-Null
    Push-Location -LiteralPath $here
    try {
        & (Join-Path $scripts 'installer_messages.ps1') -I18nDir (Join-Path $repository 'i18n') -Out 'relative out.iss.inc' | Out-Null
    } finally {
        Pop-Location
    }
    Assert-True (Test-Path -LiteralPath (Join-Path $here 'relative out.iss.inc')) 'the include file under the current location'
}

Test-Case 'the_real_fluent_files_produce_seven_messages_each' {
    $include = Get-InstallerMessagesInclude (Join-Path $repository 'i18n')
    $lines = @($include -split '\r?\n')
    Assert-True ($lines -contains '[CustomMessages]') 'a [CustomMessages] section'
    foreach ($language in 'en', 'ko') {
        $own = @($lines | Where-Object { $_ -match "^$language\.[A-Za-z]+=\S" })
        Assert-Equal 7 $own.Count "$language messages"
        foreach ($name in $InstallerMessageNames.Values) {
            Assert-True (@($own | Where-Object { $_.StartsWith("$language.$name=") }).Count -eq 1) "$language.$name once"
        }
    }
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
    Assert-Equal 'WINSPOOL.DRV' ((Get-ImportOffenders (Get-DependentNames $text) @('helper.exe') $false) -join ',') 'an unlisted .drv fails'
}

Test-Case 'the_names_beside_the_host_are_the_top_level_dlls_and_the_runtime' {
    $tree = New-FakeTree 'beside host'
    $list = Get-FakeStageList $tree 'x64'
    $runtime = New-FakeRuntimeFiles $tree
    Assert-Equal 'onnxruntime.dll,vcruntime140.dll,msvcp140.dll' ((Get-NamesBesideHost $list $runtime) -join ',') 'names'
}

Test-Case 'imports_outside_the_stage_and_windows_fail' {
    $imports = @('KERNEL32.dll', 'onnxruntime.dll', 'VCRUNTIME140.dll', 'api-ms-win-crt-runtime-l1-1-0.dll',
        'ext-ms-win-ntuser-window-l1-1-0.dll', 'unknown.dll')
    $staged = @('onnxruntime.dll', 'vcruntime140.dll')
    Assert-Equal 'ext-ms-win-ntuser-window-l1-1-0.dll,unknown.dll' ((Get-ImportOffenders $imports $staged $false) -join ',') 'offenders'
    Assert-Equal '' ((Get-ImportOffenders @('kernel32.dll', 'onnxruntime.dll') $staged $false) -join ',') 'clean'
    Assert-Equal 'onnxruntime.dll' ((Get-ImportOffenders @('onnxruntime.dll') @() $false) -join ',') 'not staged'
}

Test-Case 'an_unlisted_api_set_fails' {
    $imports = @('api-ms-win-core-synch-l1-2-0.dll', 'api-ms-win-core-winrt-l1-1-0.dll')
    Assert-Equal 'api-ms-win-core-winrt-l1-1-0.dll' ((Get-ImportOffenders $imports @() $false) -join ',') 'host offenders'
    Assert-Equal 'api-ms-win-core-winrt-l1-1-0.dll' ((Get-ImportOffenders $imports @() $true) -join ',') 'filter offenders'
}

Test-Case 'a_networking_import_fails' {
    $imports = @('KERNEL32.dll', 'WS2_32.dll', 'USER32.dll')
    Assert-Equal 'WS2_32.dll' ((Get-ImportOffenders $imports @('onnxruntime.dll') $false) -join ',') 'host offenders'
    Assert-Equal 'WS2_32.dll' ((Get-ImportOffenders $imports @() $true) -join ',') 'filter offenders'
}

Test-Case 'a_filter_importing_the_runtime_fails' {
    $imports = @('KERNEL32.dll', 'VCRUNTIME140.dll', 'MSVCP140.dll', 'api-ms-win-crt-heap-l1-1-0.dll', 'ole32.dll')
    $staged = @('vcruntime140.dll', 'msvcp140.dll')
    $offenders = Get-ImportOffenders $imports $staged $true
    Assert-Equal 'VCRUNTIME140.dll,MSVCP140.dll,api-ms-win-crt-heap-l1-1-0.dll' ($offenders -join ',') 'offenders'
    Assert-Equal '' ((Get-ImportOffenders @('KERNEL32.dll', 'ole32.dll', 'ADVAPI32.dll') $staged $true) -join ',') 'clean'
    Assert-Equal 'onnxruntime.dll' ((Get-ImportOffenders @('onnxruntime.dll') @('onnxruntime.dll') $true) -join ',') 'staged is not beside a filter'
}

Test-Case 'an_older_runtime_than_onnxruntime_fails' {
    $linkers = @((New-Linker 'garim-app.exe' 14 30), (New-Linker 'onnxruntime.dll' 14 41))
    $older = Get-OlderRuntimeFiles @{ 'vcruntime140.dll' = '14.40.33810.0'; 'msvcp140.dll' = '14.42.34433.0' } $linkers
    Assert-Equal 1 $older.Count 'older files'
    Assert-True ($older[0] -match '^vcruntime140\.dll 14\.40\.33810\.0 is older than linker 14\.41 of onnxruntime\.dll') $older[0]
    foreach ($number in 'garim-app.exe 14.30', 'onnxruntime.dll 14.41', 'msvcp140.dll 14.42.34433.0', 'major.minor') {
        Assert-True ($older[0].Contains($number)) "the message names $number : $($older[0])"
    }
    Assert-Equal 0 (Get-OlderRuntimeFiles @{ 'a.dll' = '14.41.0.0'; 'b.dll' = '15.0.0.0' } $linkers).Count 'same or newer'
    Assert-Equal 1 (Get-OlderRuntimeFiles @{ 'a.dll' = '13.99.0.0' } @((New-Linker 'x.dll' 14 0))).Count 'older major'
}

Test-Case 'the_stricter_linker_decides' {
    $runtime = @{ 'vcruntime140.dll' = '14.42.34433.0' }
    foreach ($linkers in @(@((New-Linker 'garim-app.exe' 14 44), (New-Linker 'onnxruntime.dll' 14 41)),
            @((New-Linker 'onnxruntime.dll' 14 41), (New-Linker 'garim-app.exe' 14 44)))) {
        $older = Get-OlderRuntimeFiles $runtime $linkers
        Assert-Equal 1 $older.Count 'older files'
        Assert-True ($older[0].Contains('older than linker 14.44 of garim-app.exe')) $older[0]
    }
}

Test-Case 'the_linker_version_is_read_only_from_a_pe_file' {
    $bytes = New-Object byte[] 0x9C
    $bytes[0] = 0x4D; $bytes[1] = 0x5A
    $bytes[0x3C] = 0x80
    $bytes[0x80] = 0x50; $bytes[0x81] = 0x45
    $bytes[0x98] = 0x0B; $bytes[0x99] = 0x02
    $bytes[0x9A] = 14; $bytes[0x9B] = 41
    $pe = Join-Path $scratch 'fake pe.dll'
    [IO.File]::WriteAllBytes($pe, $bytes)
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
