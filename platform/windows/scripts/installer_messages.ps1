# SPDX-License-Identifier: GPL-3.0-or-later
#
# Turns the installer's sentences, i18n/en/installer.ftl and
# i18n/ko/installer.ftl, into an Inno Setup include file of
# [CustomMessages] lines (`en.<Name>=<text>`, `ko.<Name>=<text>`), written
# in UTF-8 without a byte-order mark. Inno Setup's help, topic "Unicode Inno
# Setup" (ISHelp/isetup.xml at tag is-6_7_1): "Starting with Inno Setup 6.3,
# a BOM is no longer required". Called by package.ps1; by hand (relative
# paths are taken from PowerShell's current location):
#
#   scripts/installer_messages.ps1 -I18nDir <repository>\i18n -Out <file>
#
# Only the simplest Fluent is accepted, so that nothing is half-translated:
# comment lines, blank lines and one-line `key = text` messages. A placeable
# ({ or }), an attribute, a continuation line, a control character (a tab,
# a lone carriage return), a percent sign (Inno Setup reads %1 and %n in a
# message), an unknown or repeated key, or a key that one language has and
# the other lacks is an error naming the file and line. A sentence that
# needs more is rewritten, not supported here.
#
# One exception: each key of $PlaceableKeys must hold the placeable
# { $names } exactly once, and no other; it is written as %1, which
# garim.iss fills with FmtMessage (Inno Setup substitutes %1 once and does
# not read the names it puts in). The placeable in any other key is still
# an error.
#
# Both files must hold exactly the keys of $InstallerMessageNames, which maps
# each to the name garim.iss uses.
#
# The keys of $PreprocessorKeys are also written as preprocessor strings,
# `#define <Name>_en "<text>"` and `#define <Name>_ko "<text>"`: garim.iss
# appends them to, or replaces with them, a message of Inno Setup's own in
# [Messages], whose values take no {cm:...} constant and are read only as
# written in the script (the preprocessor's file functions read text as
# ANSI, so they cannot take the sentence from the include's UTF-8 lines
# instead). Their text may not hold a double quote, which would end the
# string. They are also written as [CustomMessages] lines, which nothing
# reads.
param(
    [string]$I18nDir,
    [string]$Out
)
$ErrorActionPreference = 'Stop'

# Fluent key -> Inno Setup custom-message name. The one table of the keys.
$InstallerMessageNames = [ordered]@{
    'installer-no-close-applications'    = 'NoCloseApplications'
    'installer-in-use-garim'             = 'InUseGarim'
    'installer-in-use-named'             = 'InUseNamed'
    'installer-in-use-named-more'        = 'InUseNamedMore'
    'installer-in-use-other-account'     = 'InUseOtherAccount'
    'installer-in-use-generic'           = 'InUseGeneric'
    'installer-downgrade'                = 'Downgrade'
    'installer-wrong-directory'          = 'WrongDirectory'
    'installer-directory-not-safe'       = 'DirectoryNotSafe'
    'installer-needs-x64'                = 'NeedsX64'
    'installer-needs-arm64'              = 'NeedsArm64'
    'installer-registration-failed'      = 'RegistrationFailed'
    'installer-settings-left'            = 'SettingsLeft'
    'installer-finished-open-from-start' = 'FinishedOpenFromStart'
    'installer-runtime-missing'          = 'RuntimeMissing'
    'installer-runtime-download-button'  = 'RuntimeDownloadButton'
    'installer-runtime-download-note'    = 'RuntimeDownloadNote'
    'installer-runtime-downloading'      = 'RuntimeDownloading'
    'installer-runtime-installing'       = 'RuntimeInstalling'
    'installer-runtime-done'             = 'RuntimeDone'
    'installer-runtime-done-restart'     = 'RuntimeDoneRestart'
    'installer-runtime-busy'             = 'RuntimeInstallerBusy'
    'installer-runtime-failed'           = 'RuntimeFailed'
    'installer-runtime-still-missing'    = 'RuntimeStillMissing'
    'installer-runtime-still-missing-manual' = 'RuntimeStillMissingManual'
    'installer-runtime-missing-page'     = 'RuntimeMissingPage'
    'installer-does-title'               = 'DoesTitle'
    'installer-does-subtitle'            = 'DoesSubtitle'
    'installer-does-files'               = 'DoesFiles'
    'installer-does-camera'              = 'DoesCamera'
    'installer-does-remove'              = 'DoesRemove'
    'installer-does-update'              = 'DoesUpdate'
    'installer-does-privacy'             = 'DoesPrivacy'
}

$PreprocessorKeys = @('installer-registration-failed', 'installer-needs-x64', 'installer-needs-arm64')

# The keys whose text names the programs that hold Garim's files.
$PlaceableKeys = @('installer-in-use-named', 'installer-in-use-named-more')

# $Text of $Key with its one { $names } written as %1, for a key of
# $PlaceableKeys; else $Text as it is. Throws, prefixed with $Where, on a
# placeable or a percent sign the key may not hold.
function ConvertFrom-Placeable([string]$Key, [string]$Text, [string]$Where) {
    if ($Text.Contains('%')) { throw "${Where}: a percent sign is not allowed (Inno Setup reads it)" }
    if ($PlaceableKeys -contains $Key) {
        $found = [regex]::Matches($Text, '\{\s*\$names\s*\}')
        if ($found.Count -ne 1) { throw "${Where}: $Key needs exactly one { `$names }" }
        $Text = $Text.Remove($found[0].Index, $found[0].Length).Insert($found[0].Index, '%1')
    }
    if ($Text.IndexOfAny([char[]]'{}') -ge 0) { throw "${Where}: a placeable ({ or }) is not allowed" }
    return $Text
}

# A file's lines, the same whether it was checked out with LF or CRLF.
function Read-SourceLines([string]$Path) {
    $text = [IO.File]::ReadAllText($Path, (New-Object Text.UTF8Encoding($false)))
    return , @($text -split '\r?\n')
}

# The messages of one file as an ordered key -> text map. $File only names
# the file in errors.
function Read-InstallerMessages([string[]]$Lines, [string]$File) {
    $messages = [ordered]@{}
    for ($i = 0; $i -lt $Lines.Count; $i++) {
        $line = $Lines[$i]
        $where = "${File}:$($i + 1)"
        if ($line.Trim() -eq '' -or $line.StartsWith('#')) { continue }
        if ($line -match '^\s') { throw "${where}: a continuation or attribute line; only one-line messages are allowed" }
        if ($line -match '\p{Cc}') { throw "${where}: a control character (a tab or a carriage return) is not allowed" }
        if ($line -cnotmatch '^([a-z][a-z0-9-]*) *= *(\S.*)$') {
            throw "${where}: not a one-line 'key = text' message"
        }
        $key = $Matches[1]
        $text = ConvertFrom-Placeable $key $Matches[2].TrimEnd(' ') $where
        if (-not $InstallerMessageNames.Contains($key)) { throw "${where}: unknown key $key" }
        if ($messages.Contains($key)) { throw "${where}: key $key appears twice" }
        if ($PreprocessorKeys -contains $key -and $text.Contains('"')) {
            throw "${where}: a double quote is not allowed in $key (it becomes a preprocessor string)"
        }
        $messages[$key] = $text
    }
    return $messages
}

# The include file's text from the two languages' messages; both must hold
# every key of the table.
function ConvertTo-InnoMessages($English, $Korean, [string]$EnglishFile, [string]$KoreanFile) {
    foreach ($pair in @(@($EnglishFile, $English), @($KoreanFile, $Korean))) {
        foreach ($key in $InstallerMessageNames.Keys) {
            if (-not $pair[1].Contains($key)) { throw "$($pair[0]): key $key is missing" }
        }
    }
    $lines = New-Object Collections.Generic.List[string]
    $lines.Add('; Generated by platform/windows/scripts/installer_messages.ps1 from i18n/*/installer.ftl; do not edit.')
    $lines.Add('[CustomMessages]')
    foreach ($language in @(@('en', $English), @('ko', $Korean))) {
        foreach ($key in $InstallerMessageNames.Keys) {
            $lines.Add("$($language[0]).$($InstallerMessageNames[$key])=$($language[1][$key])")
        }
    }
    foreach ($language in @(@('en', $English), @('ko', $Korean))) {
        foreach ($key in $PreprocessorKeys) {
            $lines.Add("#define $($InstallerMessageNames[$key])_$($language[0]) `"$($language[1][$key])`"")
        }
    }
    return ($lines -join "`r`n") + "`r`n"
}

# Reads both files under $Directory and returns the include file's text.
function Get-InstallerMessagesInclude([string]$Directory) {
    $english = Join-Path (Join-Path $Directory 'en') 'installer.ftl'
    $korean = Join-Path (Join-Path $Directory 'ko') 'installer.ftl'
    $englishMessages = Read-InstallerMessages (Read-SourceLines $english) $english
    $koreanMessages = Read-InstallerMessages (Read-SourceLines $korean) $korean
    return ConvertTo-InnoMessages $englishMessages $koreanMessages $english $korean
}

# Dot-sourced (by package.ps1 or the tests): define the functions only.
if ($MyInvocation.InvocationName -eq '.') { return }

if (-not $I18nDir -or -not $Out) { throw 'usage: installer_messages.ps1 -I18nDir <dir> -Out <file>' }
# Made absolute against PowerShell's current location once, here: [IO.File]
# would otherwise read a relative path against the process's own directory.
$directory = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($I18nDir)
$target = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Out)
$include = Get-InstallerMessagesInclude $directory
[IO.File]::WriteAllText($target, $include, (New-Object Text.UTF8Encoding($false)))
Write-Output "installer_messages: wrote $target"
