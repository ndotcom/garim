# SPDX-License-Identifier: GPL-3.0-or-later
#
# Turns the installer's sentences, i18n/<tag>/installer.ftl, into the Inno
# Setup include file that carries Setup's languages, written in UTF-8
# without a byte-order mark. Inno Setup's help, topic "Unicode Inno Setup"
# (ISHelp/isetup.xml at tag is-6_7_1): "Starting with Inno Setup 6.3, a BOM
# is no longer required". Called by package.ps1; by hand (relative paths are
# taken from PowerShell's current location):
#
#   scripts/installer_messages.ps1 -I18nDir <repository>\i18n
#   scripts/installer_messages.ps1 -I18nDir <repository>\i18n -InnoDir <dir> -Out <file>
#
# The first form reads and checks every installer.ftl and writes nothing.
# The second also checks the Inno Setup installation in -InnoDir (the
# directory that holds ISCC.exe, Default.isl and Languages\) and writes the
# include to -Out.
#
# Setup's languages are the directories under i18n/ whose tag is in
# $InstallerLanguages: Setup offers a language only where Inno Setup ships
# its own file for it, so that its buttons and its own messages are in the
# same language as Garim's sentences. A tag in $EnglishInSetup has
# sentences for the app, but Inno Setup ships no file for it, so Setup is
# English there. The build stops when a directory is in neither table, when
# an offered language's file is missing from the installed Inno Setup, and
# when a file for a language of $EnglishInSetup appears in it.
#
# The include holds, per offered language, in table order (English first,
# which is what a system language without an entry gets):
#   [Languages]        Name: "<name>"; MessagesFile: "compiler:<file>"
#   [CustomMessages]   <name>.<Name>=<text>, one per key of the table
#   [Messages]         <name>.ErrorRegSvr32Failed=<Inno Setup's own text>%n%n<installer-registration-failed>
#                      <name>.WindowsVersionNotSupported=<installer-needs-x64 or -arm64>, by Arch
# [Messages] takes no {cm:...} constant, so the two messages of Inno Setup's
# own are written whole here. ErrorRegSvr32Failed keeps Inno Setup's text,
# read from the installed file (it carries the exit code in the language's
# own words), and Garim's sentence follows as a paragraph of its own, which
# is how Inno Setup's own messages separate sentences (%n%n). Inno Setup
# shows one message, WindowsVersionNotSupported, both for a processor
# ArchitecturesAllowed does not allow and for a Windows below MinVersion,
# before any [Code] runs (Setup.MainFunc.pas L3662-3673 at tag is-6_7_1).
# Its own text speaks of the version only, so each Setup replaces it with
# Garim's sentence naming both what it needs. Arch is the compiler's define
# (/DArch=, passed by package.ps1), which garim.iss requires and checks
# before it includes this file.
#
# Only the simplest Fluent is accepted, so that nothing is half-translated:
# comment lines, blank lines and one-line `key = text` messages. A placeable
# ({ or }), an attribute, a continuation line, a control character (a tab,
# a lone carriage return), a percent sign (Inno Setup reads %1 and %n in a
# message), an unknown or repeated key, or a missing key is an error naming
# the file and line. A sentence that needs more is rewritten, not supported
# here. Every directory is held to this, also one of $EnglishInSetup, though
# nothing of it is written.
#
# One exception: each key of $PlaceableKeys must hold the placeable
# { $names } exactly once, and no other; it is written as %1, which
# garim.iss fills with FmtMessage (Inno Setup substitutes %1 once and does
# not read the names it puts in). The placeable in any other key is still
# an error.
#
# Every file must hold exactly the keys of $InstallerMessageNames, which maps
# each to the name garim.iss uses.
param(
    [string]$I18nDir,
    [string]$InnoDir,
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

# Tag -> the name Setup knows the language by (/LANG=, ActiveLanguage; never a
# hyphen) and Inno Setup's own file for it, relative to the compiler's
# directory. The order is the order of [Languages]: English first, which is
# what a system language without an entry gets.
$InstallerLanguages = [ordered]@{
    'en'    = @{ Name = 'en';   File = 'Default.isl' }
    'ko'    = @{ Name = 'ko';   File = 'Languages\Korean.isl' }
    'de'    = @{ Name = 'de';   File = 'Languages\German.isl' }
    'fr'    = @{ Name = 'fr';   File = 'Languages\French.isl' }
    'es'    = @{ Name = 'es';   File = 'Languages\Spanish.isl' }
    'pt-BR' = @{ Name = 'ptBR'; File = 'Languages\BrazilianPortuguese.isl' }
    'pl'    = @{ Name = 'pl';   File = 'Languages\Polish.isl' }
    'tr'    = @{ Name = 'tr';   File = 'Languages\Turkish.isl' }
    'ru'    = @{ Name = 'ru';   File = 'Languages\Russian.isl' }
    'uk'    = @{ Name = 'uk';   File = 'Languages\Ukrainian.isl' }
    'ja'    = @{ Name = 'ja';   File = 'Languages\Japanese.isl' }
}

# Tag -> the files whose arrival in the compiler's directory would mean Inno
# Setup ships the language. Setup is English for these. At tag is-6_7_1 they
# lie under Files\Languages\Unofficial\, which Inno Setup's own installer
# does not install (setup.iss L109); Hindi's is named .islu there.
$EnglishInSetup = [ordered]@{
    'id'      = @('Languages\Indonesian.isl')
    'vi'      = @('Languages\Vietnamese.isl')
    'hi'      = @('Languages\Hindi.isl', 'Languages\Hindi.islu')
    'zh-Hans' = @('Languages\ChineseSimplified.isl')
    'zh-Hant' = @('Languages\ChineseTraditional.isl')
}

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
        $messages[$key] = $text
    }
    return $messages
}

# Throws, naming $File, unless $Messages holds every key of the table.
function Assert-EveryMessage($Messages, [string]$File) {
    foreach ($key in $InstallerMessageNames.Keys) {
        if (-not $Messages.Contains($key)) { throw "${File}: key $key is missing" }
    }
}

# Every language Setup offers that has a directory under $Directory, in
# table order, as (Tag, Name, File, Messages). Every directory is read and
# checked, also one of $EnglishInSetup. Tags are compared case-sensitively.
# Returned as ONE object, the array.
function Get-InstallerLanguages([string]$Directory) {
    $read = @{}
    foreach ($child in @(Get-ChildItem -LiteralPath $Directory -Directory)) {
        $tag = $child.Name
        if (-not (@($InstallerLanguages.Keys) -ccontains $tag) -and -not (@($EnglishInSetup.Keys) -ccontains $tag)) {
            throw "$($child.FullName): Setup does not know the language $tag; add it to `$InstallerLanguages or `$EnglishInSetup in installer_messages.ps1"
        }
        $file = Join-Path $child.FullName 'installer.ftl'
        if (-not (Test-Path -LiteralPath $file -PathType Leaf)) { throw "$file is missing: every language directory needs it" }
        $messages = Read-InstallerMessages (Read-SourceLines $file) $file
        Assert-EveryMessage $messages $file
        $read[$tag] = $messages
    }
    $languages = New-Object Collections.Generic.List[object]
    foreach ($tag in $InstallerLanguages.Keys) {
        if (-not $read.ContainsKey($tag)) { continue }
        $entry = $InstallerLanguages[$tag]
        $languages.Add([pscustomobject]@{ Tag = $tag; Name = $entry.Name; File = $entry.File; Messages = $read[$tag] })
    }
    if ($languages.Count -eq 0 -or $languages[0].Tag -cne 'en') {
        throw "${Directory}: no en directory; English is Setup's first language, the one a system language without an entry gets"
    }
    return , $languages.ToArray()
}

# The text after "$Name=" in the [Messages] section of Inno Setup's language
# file $Path, as it stands: it is written back into a [Messages] line, where
# Inno Setup reads it as it read it from the file. Exactly one such line with
# a text is required.
function Read-InnoMessage([string]$Path, [string]$Name) {
    $section = ''
    $found = @()
    foreach ($line in (Read-SourceLines $Path)) {
        if ($line -match '^\s*\[([^\]]*)\]\s*$') { $section = $Matches[1]; continue }
        if ($section -eq 'Messages' -and $line.StartsWith("$Name=", [StringComparison]::Ordinal)) {
            $found += $line.Substring($Name.Length + 1)
        }
    }
    if ($found.Count -ne 1) { throw "${Path}: $($found.Count) lines $Name= in [Messages], not one" }
    if ($found[0] -eq '') { throw "${Path}: $Name= in [Messages] has no text" }
    return $found[0]
}

# Throws unless the Inno Setup in $InnoDir ships a file for every language of
# $Languages and none for a language of $EnglishInSetup.
function Assert-InnoLanguages($Languages, [string]$InnoDir) {
    foreach ($language in $Languages) {
        $path = Join-Path $InnoDir $language.File
        if (-not (Test-Path -LiteralPath $path -PathType Leaf)) {
            throw "$path is missing: this Inno Setup does not ship $($language.Tag) (looked in $InnoDir, which must be the directory that holds ISCC.exe and Default.isl)"
        }
    }
    foreach ($tag in $EnglishInSetup.Keys) {
        foreach ($file in $EnglishInSetup[$tag]) {
            $path = Join-Path $InnoDir $file
            if (Test-Path -LiteralPath $path) {
                throw ("${path}: Inno Setup, or you, added a file for $tag to its Languages folder. If Inno Setup now ships it: " +
                    "move $tag to `$InstallerLanguages in installer_messages.ps1, and have the buttons quoted in i18n/$tag/installer.ftl " +
                    "and in crates/garim-app/src/i18n.rs corrected (they quote the English Setup). If the file is your own copy, remove it.")
            }
        }
    }
}

# The include file's text for $Languages (Get-InstallerLanguages), with Inno
# Setup's own ErrorRegSvr32Failed read from each language's file under
# $InnoDir.
function ConvertTo-InnoMessages($Languages, [string]$InnoDir) {
    $lines = New-Object Collections.Generic.List[string]
    $lines.Add('; Generated by platform/windows/scripts/installer_messages.ps1 from i18n/*/installer.ftl; do not edit.')
    $lines.Add('[Languages]')
    foreach ($language in $Languages) {
        $lines.Add("Name: `"$($language.Name)`"; MessagesFile: `"compiler:$($language.File)`"")
    }
    $lines.Add('[CustomMessages]')
    foreach ($language in $Languages) {
        foreach ($key in $InstallerMessageNames.Keys) {
            $lines.Add("$($language.Name).$($InstallerMessageNames[$key])=$($language.Messages[$key])")
        }
    }
    $lines.Add('[Messages]')
    foreach ($language in $Languages) {
        $path = Join-Path $InnoDir $language.File
        $inno = Read-InnoMessage $path 'ErrorRegSvr32Failed'
        if ([regex]::Matches($inno, '%1').Count -ne 1) { throw "${path}: ErrorRegSvr32Failed does not hold %1 exactly once: $inno" }
        $lines.Add("$($language.Name).ErrorRegSvr32Failed=$inno%n%n$($language.Messages['installer-registration-failed'])")
    }
    foreach ($branch in @(@('#if Arch == "x64"', 'installer-needs-x64'), @('#elif Arch == "arm64"', 'installer-needs-arm64'))) {
        $lines.Add($branch[0])
        foreach ($language in $Languages) {
            $lines.Add("$($language.Name).WindowsVersionNotSupported=$($language.Messages[$branch[1]])")
        }
    }
    $lines.Add('#endif')
    return ($lines -join "`r`n") + "`r`n"
}

# Reads every file under $Directory, checks the Inno Setup in $InnoDir, and
# returns the include file's text.
function Get-InstallerMessagesInclude([string]$Directory, [string]$InnoDir) {
    $languages = Get-InstallerLanguages $Directory
    Assert-InnoLanguages $languages $InnoDir
    return ConvertTo-InnoMessages $languages $InnoDir
}

# Dot-sourced (by package.ps1 or the tests): define the functions only.
if ($MyInvocation.InvocationName -eq '.') { return }

if (-not $I18nDir -or ([bool]$InnoDir -ne [bool]$Out)) {
    throw 'usage: installer_messages.ps1 -I18nDir <dir> [-InnoDir <dir> -Out <file>]'
}
# Made absolute against PowerShell's current location once, here: [IO.File]
# would otherwise read a relative path against the process's own directory.
$directory = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($I18nDir)
if (-not $Out) {
    $languages = Get-InstallerLanguages $directory
    Write-Output "installer_messages: checked $directory; Setup's languages: $(@($languages | ForEach-Object { $_.Tag }) -join ', ')"
    return
}
$inno = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($InnoDir)
$target = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Out)
$include = Get-InstallerMessagesInclude $directory $inno
[IO.File]::WriteAllText($target, $include, (New-Object Text.UTF8Encoding($false)))
Write-Output "installer_messages: wrote $target"
