# SPDX-License-Identifier: GPL-3.0-or-later
#
# Tests the parts of package.ps1 and installer_messages.ps1 that need no
# Visual Studio, no dumpbin and no Inno Setup: the stage list against a
# fake repository, the fluent reader, the import and runtime rules, the
# version and output names, and the CLSID reader. Runs under Windows
# PowerShell 5.1 and PowerShell 7, from anywhere:
#
#   powershell.exe -NoProfile -File platform\windows\scripts\tests\installer_scripts.tests.ps1
#   pwsh -NoProfile -File platform\windows\scripts\tests\installer_scripts.tests.ps1
#
# One line per test, ok or FAIL; exit 1 if any failed. The fake trees live
# in one fresh directory under the temporary directory, removed at the end.
Set-StrictMode -Version 2.0
$ErrorActionPreference = 'Stop'

$scripts = Split-Path -Parent $PSScriptRoot
$repository = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..\..\..'))
. (Join-Path $scripts 'package.ps1')
. (Join-Path $scripts 'installer_messages.ps1')

$script:Failures = 0
$scratch = Join-Path ([IO.Path]::GetTempPath()) ('garim-installer-tests-' + [guid]::NewGuid().ToString('N'))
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

# A fake repository and fake inputs under $scratch\<Name>; returns their paths.
function New-FakeTree([string]$Name) {
    $root = Join-Path $scratch $Name
    $repo = Join-Path $root 'repo'
    $files = @(
        'LICENSE', 'THIRD_PARTY.md', 'THIRD_PARTY_LICENSES.html',
        'models\MANIFEST.toml',
        'models\yunet\LICENSE', 'models\yunet\MODEL_CARD.md', 'models\yunet\yunet.onnx',
        'models\face\LICENSE', 'models\face\NOTICE', 'models\face\MODEL_CARD.md', 'models\face\face.onnx',
        'models\cache\downloaded.onnx', 'models\optional\extra.onnx',
        'assets\fonts\pretendard\OFL.txt', 'assets\fonts\pretendard\Pretendard.otf',
        'assets\covers\emoji\LICENSE', 'assets\covers\emoji\LICENSE-2.0.txt', 'assets\covers\emoji\mask.png',
        'assets\covers\health-mask\LICENSE', 'assets\covers\health-mask\LICENSE-2.0.txt'
    )
    foreach ($file in $files) { Write-TestFile (Join-Path $repo $file) $file }
    $hostExe = Join-Path $root 'build\garim-app.exe'
    $ort = Join-Path $root 'ort'
    $filters = Join-Path $root 'filters'
    $inno = Join-Path $root 'inno\license.txt'
    Write-TestFile $hostExe 'host'
    foreach ($file in 'onnxruntime.dll', 'LICENSE', 'ThirdPartyNotices.txt') { Write-TestFile (Join-Path $ort $file) $file }
    foreach ($file in 'garim-camera-x86.dll', 'garim-camera-x64.dll', 'garim-camera-arm64x.dll') {
        Write-TestFile (Join-Path $filters $file) $file
    }
    Write-TestFile $inno 'inno'
    return @{ Repo = $repo; Host = $hostExe; Ort = $ort; Filters = $filters; Inno = $inno }
}

# Like the functions under test, this returns the array as ONE object (the
# leading comma), so callers assign it directly: wrapped in @(...) it would
# become a one-element array holding the list.
function Get-FakeStageList($Tree, [string]$Machine) {
    $list = Get-StageList $Tree.Repo $Machine $Tree.Host $Tree.Ort $Tree.Filters $Tree.Inno
    return , $list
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

try {

Test-Case 'stage_list_names_every_file_once' {
    $tree = New-FakeTree 'every-file'
    $list = Get-FakeStageList $tree 'x64'
    $expected = @(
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
    $actual = @($list | ForEach-Object { $_.Destination })
    Assert-Equal (@($expected | Sort-Object) -join '|') (@($actual | Sort-Object) -join '|') 'destinations'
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

Test-Case 'stage_list_fails_on_a_missing_licence' {
    $tree = New-FakeTree 'missing-asset'
    Remove-Item -LiteralPath (Join-Path $tree.Repo 'assets\covers\emoji\LICENSE-2.0.txt')
    Assert-Throws { Get-FakeStageList $tree 'x64' } 'assets/covers/emoji/LICENSE-2.0\.txt'

    $tree = New-FakeTree 'missing-model-card'
    Remove-Item -LiteralPath (Join-Path $tree.Repo 'models\yunet\MODEL_CARD.md')
    Assert-Throws { Get-FakeStageList $tree 'x64' } 'MODEL_CARD\.md'

    $tree = New-FakeTree 'missing-bundle'
    Remove-Item -LiteralPath (Join-Path $tree.Repo 'THIRD_PARTY_LICENSES.html')
    Assert-Throws { Get-FakeStageList $tree 'x64' } 'THIRD_PARTY_LICENSES\.html'

    $tree = New-FakeTree 'missing-runtime-notice'
    Remove-Item -LiteralPath (Join-Path $tree.Ort 'ThirdPartyNotices.txt')
    Assert-Throws { Get-FakeStageList $tree 'x64' } 'ThirdPartyNotices\.txt'
}

Test-Case 'the_required_asset_licences_match_the_release_script' {
    $shell = Read-SourceLines (Join-Path $repository 'scripts\package_asset_licences.sh')
    $named = @($shell | ForEach-Object { [regex]::Matches($_, 'assets/[A-Za-z0-9._/-]+') } | ForEach-Object { $_.Value } |
            Sort-Object -Unique)
    Assert-Equal (@($RequiredAssetLicences | Sort-Object) -join '|') ($named -join '|') 'required asset licences'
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

Test-Case 'imports_outside_the_stage_and_windows_fail' {
    $imports = @('KERNEL32.dll', 'onnxruntime.dll', 'VCRUNTIME140.dll', 'api-ms-win-crt-runtime-l1-1-0.dll',
        'ext-ms-win-ntuser-window-l1-1-0.dll', 'unknown.dll')
    $staged = @('onnxruntime.dll', 'vcruntime140.dll')
    Assert-Equal 'ext-ms-win-ntuser-window-l1-1-0.dll,unknown.dll' ((Get-ImportOffenders $imports $staged $false) -join ',') 'offenders'
    Assert-Equal '' ((Get-ImportOffenders @('kernel32.dll', 'onnxruntime.dll') $staged $false) -join ',') 'clean'
    Assert-Equal 'onnxruntime.dll' ((Get-ImportOffenders @('onnxruntime.dll') @() $false) -join ',') 'not staged'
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
    $older = Get-OlderRuntimeFiles @{ 'vcruntime140.dll' = '14.40.33810.0'; 'msvcp140.dll' = '14.42.34433.0' } 14 41
    Assert-Equal 1 $older.Count 'older files'
    Assert-True ($older[0] -match '^vcruntime140\.dll 14\.40\.33810\.0 is older than the linker 14\.41') $older[0]
    Assert-True ($older[0] -match 'major\.minor') 'the message says major.minor'
    Assert-Equal 0 (Get-OlderRuntimeFiles @{ 'a.dll' = '14.41.0.0'; 'b.dll' = '15.0.0.0' } 14 41).Count 'same or newer'
    Assert-Equal 1 (Get-OlderRuntimeFiles @{ 'a.dll' = '13.99.0.0' } 14 0).Count 'older major'
}

Test-Case 'test_hooks_change_the_version_and_the_name' {
    $release = Get-SetupNames '0.1.0' 'x64' $false
    Assert-Equal '0.1.0' $release.Version 'release version'
    Assert-Equal 'garim-0.1.0-windows-x64-setup' $release.OutputBaseName 'release name'
    $test = Get-SetupNames '0.1.0' 'arm64' $true
    Assert-Equal '0.1.0-test' $test.Version 'test version'
    Assert-Equal 'garim-0.1.0-test-windows-arm64-setup-testhooks' $test.OutputBaseName 'test name'
    Assert-Throws { Get-SetupNames '0.1' 'x64' $false } 'not of the form'
    Assert-Throws { Get-SetupNames '0.1.0-test' 'x64' $true } 'not of the form'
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
