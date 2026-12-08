# SPDX-License-Identifier: GPL-3.0-or-later
#
# Checks what Garim's installer left on this machine. It changes nothing on
# the machine; the one file it writes is -Mode Unchanged's snapshot. It
# needs an elevated shell only to read the directory's security descriptor
# where an administrator owns it.
#
#   scripts/check_install.ps1 -Mode Installed -Arch x64|arm64 -Version <v> -FileList <file>
#   scripts/check_install.ps1 -Mode Absent -Arch x64|arm64
#   scripts/check_install.ps1 -Mode Unchanged -Arch x64|arm64 -Snapshot <file>
#
# Installed: C:\Program Files\Garim holds exactly the files of -FileList
#   (the <name>.files.txt package.ps1 wrote beside the installer) and the
#   uninstaller's unins000.exe and unins000.dat; Garim Camera's class key
#   and video-input category entry name the installed x86 filter in the
#   32-bit registry view and the native one in the 64-bit view;
#   HKLM\SOFTWARE\Garim does not exist (the host-path value is not written
#   yet); the uninstall entry is in the 64-bit view only, with -Version as
#   DisplayVersion; the Start-menu entry is the machine's, not a user's;
#   no compatibility layer asks Windows to raise the host; the directory
#   and every directory under it can be listed, is no reparse point, has
#   an allowed owner, no access rule of its own but deny entries, and grants
#   no one but administrators more than read and execute; Program Files
#   itself grants no more either and has an allowed owner.
# Absent: none of those exists.
# Unchanged: the first call writes -Snapshot (the files under the
#   directory with size and SHA-256, the directory's security descriptor,
#   and the registry values above); a later call with the same file
#   compares and reports every difference.
#
# One line per check, ok or FAIL; exit 1 after all were printed if any
# failed. The comparisons are functions of their inputs, tested on fake
# listings by scripts\tests\installer_scripts.tests.ps1.
param(
    [ValidateSet('Installed', 'Absent', 'Unchanged')][string]$Mode,
    [ValidateSet('x64', 'arm64')][string]$Arch,
    [string]$Version,
    [string]$FileList,
    [string]$Snapshot
)
$ErrorActionPreference = 'Stop'

# The installer's AppId (garim.iss); a test keeps the two equal.
$AppGuid = 'D2AD5225-D20E-4117-BE88-47D798DA7123'
$UninstallKey = "SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{$AppGuid}_is1"
$VideoInputCategory = '{860BB310-5D01-11d0-BD3B-00A0C911CE86}'
$TrustedInstallerSid = 'S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464'
$LayersKey = 'SOFTWARE\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Layers'

# The files expected in the directory: the list package.ps1 wrote and the
# uninstaller's two.
function Get-ExpectedFiles([string[]]$ListLines) {
    $names = @($ListLines | ForEach-Object { $_.TrimEnd("`r") } | Where-Object { $_ -ne '' })
    return , @($names + @('unins000.exe', 'unins000.dat'))
}

# The names in $Expected but not in $Actual (Missing) and the reverse
# (Extra), compared without case as Windows compares file names.
function Compare-FileSet([string[]]$Expected, [string[]]$Actual) {
    $want = @{}
    foreach ($name in $Expected) { $want[$name.ToLowerInvariant()] = $name }
    $have = @{}
    foreach ($name in $Actual) { $have[$name.ToLowerInvariant()] = $name }
    $missing = @($want.Keys | Where-Object { -not $have.ContainsKey($_) } | ForEach-Object { $want[$_] } | Sort-Object)
    $extra = @($have.Keys | Where-Object { -not $want.ContainsKey($_) } | ForEach-Object { $have[$_] } | Sort-Object)
    return [pscustomobject]@{ Missing = $missing; Extra = $extra }
}

# Whether an ACE's flags (pairs of letters: OI, CI, NP, IO, ID, SA, FA)
# hold the pair $Flag.
function Test-AceFlag([string]$Flags, [string]$Flag) {
    if ($Flags.Length % 2 -ne 0) { return $false }
    for ($i = 0; $i -lt $Flags.Length; $i += 2) {
        if ($Flags.Substring($i, 2) -ceq $Flag) { return $true }
    }
    return $false
}

# The rights a trustee other than Administrators, SYSTEM, TrustedInstaller
# (and CREATOR OWNER on an inherit-only entry) may hold: read and execute,
# as Windows writes them on a child of Program Files (0x1200a9 on the
# directory, GXGR inherit-only), or the generic or file letters alone or in
# the other order. Anything else (FA, GA, GW, FW, 0x1301bf or any other
# number, WD, WO, SD, DC, ...) can change the directory or what is in it.
$ReadAndExecute = @('GXGR', 'GRGX', 'FRFX', 'FXFR', 'GR', 'GX', 'FR', 'FX')
function Test-ReadAndExecute([string]$Rights) {
    return ($Rights -ieq '0x1200a9') -or ($ReadAndExecute -ccontains $Rights)
}

# Why one ACE (the text inside its parentheses) is not acceptable, or ''.
# A DACL's ACE types in SDDL (Microsoft, "ACE strings"): A, OA, XA, ZA
# (allow: plain, object, callback, callback object) and D, OD, XD (deny).
# A deny entry is always acceptable; a callback allow entry never (its
# condition is not read, and a child of Program Files carries none). Every
# other entry, of a type known or not, must be inherited when $Inheritance
# is set, and may grant only read and execute to anyone but
# Administrators, SYSTEM, TrustedInstaller and CREATOR OWNER on an
# inherit-only entry. A trustee is named only by a two-letter alias; a
# full SID could be a user's.
function Get-AceProblem([string]$Ace, [bool]$Inheritance = $true) {
    $fields = $Ace -split ';'
    if ($fields.Count -lt 6 -or $fields[5] -eq '') { return 'an entry cannot be read' }
    $type = $fields[0]
    $flags = $fields[1]
    $trustee = $fields[5]
    if (@('D', 'OD', 'XD') -ccontains $type) { return '' }
    if (@('XA', 'ZA') -ccontains $type) { return "a conditional allow entry (type $type)" }
    if ($Inheritance -and -not (Test-AceFlag $flags 'ID')) { return "an entry of type $type is not inherited" }
    if (@('BA', 'SY', $TrustedInstallerSid) -ccontains $trustee) { return '' }
    if ($trustee -ceq 'CO' -and (Test-AceFlag $flags 'IO')) { return '' }
    if (-not (Test-ReadAndExecute $fields[2])) {
        $name = if ($trustee.Length -eq 2) { $trustee } else { 'another account' }
        return "an entry grants $name more than read and execute"
    }
    return ''
}

# Why the DACL part of an SDDL text (from $DaclAt, the index of D:) is not
# acceptable, or '' (garim.iss, DaclProblem), in this order: the DACL's
# flags (the text between D: and the first entry) are not
# NO_ACCESS_CONTROL, nor protected when $Inheritance is set; no double
# quote (a condition's string; conditions are not read); every entry
# passes Get-AceProblem; the parentheses balance; there is at least one
# entry. The flags come first so that a protected DACL is reported as
# protected, whatever its entries. Entries are found by their parentheses,
# counting nested ones; a SACL part after the entries ends the DACL.
function Get-DaclProblem([string]$Sddl, [int]$DaclAt, [bool]$Inheritance) {
    $flags = $Sddl.Substring($DaclAt + 2)
    $firstEntry = $flags.IndexOf('(')
    if ($firstEntry -ge 0) { $flags = $flags.Substring(0, $firstEntry) }
    if ($flags.Contains('NO_ACCESS_CONTROL')) { return 'no DACL (NO_ACCESS_CONTROL): everyone has full access' }
    if ($Inheritance -and $flags.Contains('P')) { return "protected DACL ($flags)" }
    if ($Sddl.Substring($DaclAt).Contains('"')) { return 'a conditional entry holds a string' }
    $entries = 0
    $depth = 0
    $start = 0
    for ($i = $DaclAt + 2; $i -lt $Sddl.Length; $i++) {
        $c = $Sddl[$i]
        if ($c -eq '(') {
            if ($depth -eq 0) { $start = $i + 1 }
            $depth++
        } elseif ($c -eq ')') {
            $depth--
            if ($depth -lt 0) { return 'the DACL cannot be read' }
            if ($depth -eq 0) {
                $entries++
                $problem = Get-AceProblem $Sddl.Substring($start, $i - $start) $Inheritance
                if ($problem) { return $problem }
            }
        } elseif ($depth -eq 0 -and $entries -gt 0 -and $c -eq 'S' -and $i + 1 -lt $Sddl.Length -and $Sddl[$i + 1] -eq ':') {
            break
        }
    }
    if ($depth -ne 0) { return 'the DACL cannot be read' }
    if ($entries -eq 0) { return 'the DACL has no entries' }
    return ''
}

# Why a directory's security descriptor (SDDL text with owner and DACL, and
# a group as Get-Acl gives it) is not one only administrators could have
# made, or '' (garim.iss, AclProblem): the owner is Administrators, SYSTEM
# or TrustedInstaller, and Get-DaclProblem with the inheritance rule.
# Written separately from Setup's Pascal, so the two check each other.
function Get-AclProblem([string]$Sddl) {
    $problem = Get-OwnerProblem $Sddl
    if ($problem) { return $problem }
    return Get-DaclProblem $Sddl $Sddl.IndexOf('D:') $true
}

# Why the owner is not Administrators, SYSTEM or TrustedInstaller (any
# other owner could rewrite the DACL), or why there is no DACL part; ''
# otherwise.
function Get-OwnerProblem([string]$Sddl) {
    if ($Sddl -notmatch '^O:([^:]+?)(?:G:|D:|S:|$)') { return "no owner in '$Sddl'" }
    $owner = $Matches[1]
    if (@('BA', 'SY', $TrustedInstallerSid) -cnotcontains $owner) { return "owner $owner" }
    if ($Sddl.IndexOf('D:') -lt 0) { return 'no DACL part' }
    return ''
}

# The rule for Program Files itself (garim.iss, ProgramFilesProblem): the
# owner as for Garim's directories, then only what its entries grant,
# whatever their flags; its DACL is protected.
function Get-ProgramFilesProblem([string]$Sddl) {
    $problem = Get-OwnerProblem $Sddl
    if ($problem) { return $problem }
    return Get-DaclProblem $Sddl $Sddl.IndexOf('D:') $false
}

# Why a directory and every directory under it would not pass Setup's
# check, or '': a reparse point (a junction or a link) anywhere, a
# directory that cannot be listed or read, or an access-rule problem
# (Get-AclProblem). A reparse point is not entered.
function Get-TreeProblem([string]$Directory) {
    try {
        $item = Get-Item -LiteralPath $Directory -Force
        if (($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) { return "$Directory is a reparse point" }
        $problem = Get-AclProblem (Get-Acl -LiteralPath $Directory).Sddl
        if ($problem) { return "${Directory}: $problem" }
        $children = @(Get-ChildItem -LiteralPath $Directory -Directory -Force -ErrorAction Stop)
    } catch {
        return "${Directory} cannot be listed or read: $($_.Exception.Message)"
    }
    foreach ($child in $children) {
        $problem = Get-TreeProblem $child.FullName
        if ($problem) { return $problem }
    }
    return ''
}

# The lines of $After that differ from $Before, as '- old' and '+ new'.
function Compare-Snapshot([string[]]$Before, [string[]]$After) {
    $differences = New-Object Collections.Generic.List[string]
    foreach ($line in $Before) { if ($After -cnotcontains $line) { $differences.Add("- $line") } }
    foreach ($line in $After) { if ($Before -cnotcontains $line) { $differences.Add("+ $line") } }
    return , $differences.ToArray()
}

function Get-InstallDir {
    $key = Open-Key '64' 'SOFTWARE\Microsoft\Windows\CurrentVersion'
    $programFiles = $key.GetValue('ProgramFilesDir')
    $key.Dispose()
    return Join-Path $programFiles 'Garim'
}

function Get-NativeFilterName([string]$Arch) {
    if ($Arch -eq 'arm64') { return 'garim-camera-arm64x.dll' }
    return 'garim-camera-x64.dll'
}

# HKLM\$Path in the 32- or 64-bit registry view, or $null.
function Open-Key([string]$View, [string]$Path, [Microsoft.Win32.RegistryHive]$Hive = 'LocalMachine') {
    $registryView = if ($View -eq '32') { [Microsoft.Win32.RegistryView]::Registry32 } else { [Microsoft.Win32.RegistryView]::Registry64 }
    $base = [Microsoft.Win32.RegistryKey]::OpenBaseKey($Hive, $registryView)
    try { return $base.OpenSubKey($Path) } finally { $base.Dispose() }
}

function Get-Clsid {
    $header = Join-Path $PSScriptRoot '..\src\garim_transport.h'
    foreach ($line in [IO.File]::ReadAllLines($header)) {
        if ($line.TrimEnd("`r") -match '^#define GARIM_CAMERA_CLSID_TEXT L"(\{[0-9A-F-]{36}\})"$') { return $Matches[1] }
    }
    throw "GARIM_CAMERA_CLSID_TEXT not found in $header"
}

# The registration of one view: the class key's InprocServer32 default
# value (or $null) and whether the category entry exists.
function Get-Registration([string]$View, [string]$Clsid) {
    $server = Open-Key $View "SOFTWARE\Classes\CLSID\$Clsid\InprocServer32"
    $path = $null
    if ($server) { $path = $server.GetValue(''); $server.Dispose() }
    $classKey = Open-Key $View "SOFTWARE\Classes\CLSID\$Clsid"
    $category = Open-Key $View "SOFTWARE\Classes\CLSID\$VideoInputCategory\Instance\$Clsid"
    $result = [pscustomobject]@{ ClassKey = [bool]$classKey; Server = $path; Category = [bool]$category }
    if ($classKey) { $classKey.Dispose() }
    if ($category) { $category.Dispose() }
    return $result
}

function Get-DisplayVersion([string]$View) {
    $key = Open-Key $View $UninstallKey
    if (-not $key) { return $null }
    try { return [string]$key.GetValue('DisplayVersion') } finally { $key.Dispose() }
}

function Test-KeyExists([string]$View, [string]$Path) {
    $key = Open-Key $View $Path
    if ($key) { $key.Dispose(); return $true }
    return $false
}

function Get-RelativeFileNames([string]$Directory) {
    $full = (Get-Item -LiteralPath $Directory -Force).FullName.TrimEnd('\')
    return , @(Get-ChildItem -LiteralPath $full -Recurse -File -Force |
            ForEach-Object { $_.FullName.Substring($full.Length + 1) })
}

$script:Failed = 0
function Write-Check([bool]$Passed, [string]$What) {
    if ($Passed) { [Console]::Out.WriteLine("ok   $What") } else { $script:Failed++; [Console]::Out.WriteLine("FAIL $What") }
}

$CommonStartMenu = Join-Path $env:ProgramData 'Microsoft\Windows\Start Menu\Programs\Garim.lnk'
$UserStartMenu = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs\Garim.lnk'

function Test-Installed([string]$Dir, [string]$Clsid) {
    $expected = Get-ExpectedFiles ([IO.File]::ReadAllLines((Resolve-Path -LiteralPath $FileList).Path))
    $actual = if (Test-Path -LiteralPath $Dir) { Get-RelativeFileNames $Dir } else { @() }
    $set = Compare-FileSet $expected $actual
    Write-Check ($set.Missing.Count -eq 0) "no file missing in $Dir $(if ($set.Missing.Count) { '(' + ($set.Missing -join ', ') + ')' })"
    Write-Check ($set.Extra.Count -eq 0) "no file extra in $Dir $(if ($set.Extra.Count) { '(' + ($set.Extra -join ', ') + ')' })"
    foreach ($pair in @(@('32', 'garim-camera-x86.dll'), @('64', (Get-NativeFilterName $Arch)))) {
        $registration = Get-Registration $pair[0] $Clsid
        $want = Join-Path $Dir "filters\$($pair[1])"
        Write-Check ($registration.Server -and $registration.Server -ieq $want) "$($pair[0])-bit view: InprocServer32 is $want (found '$($registration.Server)')"
        Write-Check $registration.Category "$($pair[0])-bit view: video-input category entry exists"
    }
    foreach ($view in '32', '64') { Write-Check (-not (Test-KeyExists $view 'SOFTWARE\Garim')) "$view-bit view: HKLM\SOFTWARE\Garim absent" }
    $displayVersion = Get-DisplayVersion '64'
    Write-Check ($displayVersion -ceq $Version) "uninstall entry (64-bit view): DisplayVersion $Version (found '$displayVersion')"
    Write-Check ($null -eq (Get-DisplayVersion '32')) 'no uninstall entry in the 32-bit view'
    Write-Check (Test-Path -LiteralPath $CommonStartMenu) "Start-menu entry $CommonStartMenu"
    Write-Check (-not (Test-Path -LiteralPath $UserStartMenu)) "no per-user Start-menu entry $UserStartMenu"
    $hostPath = Join-Path $Dir 'garim-app.exe'
    foreach ($hive in 'LocalMachine', 'CurrentUser') {
        $layers = Open-Key '64' $LayersKey $hive
        $layer = $null
        if ($layers) { $layer = $layers.GetValue($hostPath); $layers.Dispose() }
        Write-Check (-not ("$layer" -match 'RUNASADMIN')) "no RUNASADMIN layer for the host in $hive"
    }
    $programFiles = Split-Path -Parent $Dir
    $problem = Get-ProgramFilesProblem (Get-Acl -LiteralPath $programFiles).Sddl
    Write-Check ($problem -eq '') "$programFiles grants no one but administrators more than read and execute $(if ($problem) { "($problem)" })"
    $problem = if (Test-Path -LiteralPath $Dir) { Get-TreeProblem $Dir } else { 'missing' }
    Write-Check ($problem -eq '') "no reparse point under $Dir, access rules inherited, owner allowed $(if ($problem) { "($problem)" })"
}

function Test-Absent([string]$Dir, [string]$Clsid) {
    Write-Check (-not (Test-Path -LiteralPath $Dir)) "no directory $Dir"
    foreach ($view in '32', '64') {
        $registration = Get-Registration $view $Clsid
        Write-Check (-not $registration.ClassKey) "$view-bit view: no class key"
        Write-Check (-not $registration.Category) "$view-bit view: no category entry"
        Write-Check (-not (Test-KeyExists $view 'SOFTWARE\Garim')) "$view-bit view: HKLM\SOFTWARE\Garim absent"
        Write-Check ($null -eq (Get-DisplayVersion $view)) "$view-bit view: no uninstall entry"
    }
    Write-Check (-not (Test-Path -LiteralPath $CommonStartMenu)) "no Start-menu entry $CommonStartMenu"
}

# What Unchanged compares, one line per fact, sorted.
function Get-SnapshotLines([string]$Dir, [string]$Clsid) {
    $lines = New-Object Collections.Generic.List[string]
    if (Test-Path -LiteralPath $Dir) {
        $lines.Add("acl $Dir $((Get-Acl -LiteralPath $Dir).Sddl)")
        foreach ($name in (Get-RelativeFileNames $Dir)) {
            $file = Get-Item -LiteralPath (Join-Path $Dir $name) -Force
            $lines.Add("file $name $($file.Length) $((Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash)")
        }
    } else {
        $lines.Add("no directory $Dir")
    }
    foreach ($view in '32', '64') {
        $registration = Get-Registration $view $Clsid
        $lines.Add("$view class key $($registration.ClassKey) server '$($registration.Server)' category $($registration.Category)")
        $lines.Add("$view SOFTWARE\Garim $(Test-KeyExists $view 'SOFTWARE\Garim')")
        $lines.Add("$view uninstall '$(Get-DisplayVersion $view)'")
    }
    $lines.Add("start menu $(Test-Path -LiteralPath $CommonStartMenu)")
    [string[]]$sorted = $lines.ToArray()
    [Array]::Sort($sorted, [StringComparer]::Ordinal)
    return , $sorted
}

function Test-Unchanged([string]$Dir, [string]$Clsid) {
    $now = Get-SnapshotLines $Dir $Clsid
    if (-not (Test-Path -LiteralPath $Snapshot)) {
        [IO.File]::WriteAllLines($Snapshot, $now)
        [Console]::Out.WriteLine("snapshot written to $Snapshot ($($now.Count) lines)")
        return
    }
    $differences = Compare-Snapshot ([IO.File]::ReadAllLines($Snapshot)) $now
    foreach ($difference in $differences) { [Console]::Out.WriteLine("  $difference") }
    Write-Check ($differences.Count -eq 0) "unchanged since $Snapshot"
}

# Dot-sourced (by the tests): define the functions only.
if ($MyInvocation.InvocationName -eq '.') { return }

if (-not $Mode -or -not $Arch) { throw 'usage: check_install.ps1 -Mode Installed|Absent|Unchanged -Arch x64|arm64 [-Version <v> -FileList <file>] [-Snapshot <file>]' }
if ($Mode -eq 'Installed' -and (-not $Version -or -not $FileList)) { throw '-Mode Installed needs -Version and -FileList' }
if ($Mode -eq 'Unchanged' -and -not $Snapshot) { throw '-Mode Unchanged needs -Snapshot' }
$installDir = Get-InstallDir
$clsid = Get-Clsid
switch ($Mode) {
    'Installed' { Test-Installed $installDir $clsid }
    'Absent' { Test-Absent $installDir $clsid }
    'Unchanged' { Test-Unchanged $installDir $clsid }
}
if ($script:Failed -gt 0) {
    [Console]::Out.WriteLine("$($script:Failed) check(s) failed")
    exit 1
}
exit 0
