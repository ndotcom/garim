# SPDX-License-Identifier: GPL-3.0-or-later
#
# Builds Garim's installer and runs it on this machine: installs, refuses,
# upgrades and uninstalls, checking the machine with scripts\check_install.ps1
# after each step. Needs an elevated shell, Inno Setup 6.7.1 to 6.7.4, and
# PowerShell 7 for package.ps1's runtime check. Windows PowerShell 5.1 and
# PowerShell 7, from platform\windows or anywhere:
#
#   scripts/tests/installer.tests.ps1 -Arch x64|arm64 -Only RuntimeOnRunner [-OutDir <dir>]
#   scripts/tests/installer.tests.ps1 -Arch x64|arm64 -Only Compile [-OutDir <dir>]
#   scripts/tests/installer.tests.ps1 -Arch x64|arm64 -Only RuntimeAddress [-OutDir <dir>]
#   scripts/tests/installer.tests.ps1 -Arch x64|arm64 -Only RuntimeRule -RuntimePackage <file> [-OutDir <dir>]
#       [-OnnxRuntime <dir>]
#   scripts/tests/installer.tests.ps1 -Arch x64|arm64 -SourceUrl <https://...> [-OutDir <dir>]
#       [-HostExe <garim-app.exe>] [-OnnxRuntime <dir>] [-FiltersBuild <dir>] [-TestHost <section_host.exe>]
#
# -OutDir defaults to $env:RUNNER_TEMP\garim-installer when that variable
# exists. The other paths default to what CI builds: the release host and the
# test host under <repository>\target, the filters under
# platform\windows\build\<tree>\Release, ONNX Runtime from
# $env:GARIM_INSTALLER_ORT_DIR.
#
# -Only RuntimeOnRunner prints the Microsoft C++ runtime's registry keys and
#   fails when this machine's architecture has none of 14.40 or later: the
#   tests need a machine (a runner image) with Microsoft's C++ runtime. It
#   installs nothing and fetches nothing.
# -Only Compile compiles installer\garim.iss against a stage of stand-in
#   files, then requires the compile to fail for each missing or spoiled
#   define, and checks the generated ErrorRegSvr32Failed lines against
#   this machine's Inno Setup files. It also compiles the other
#   architecture's Setup and runs it silently once in each of Setup's
#   languages: each run must be refused
#   with Garim's sentence and install nothing. That needs an elevated shell
#   and a machine with no Garim (it refuses otherwise and never removes one).
#   On a machine of the other architecture this one check is skipped.
# -Only RuntimeAddress prints one line, "garim-runtime-address: <address>":
#   the address installer\garim.iss fetches Microsoft's C++ runtime package
#   from on -Arch. It changes nothing on the machine but its work directory
#   (-OutDir, created as by every mode).
# -Only RuntimeRule applies Setup's rule for Microsoft's package to the file
#   -RuntimePackage names: a test Setup compiled from stand-in files must
#   accept it, and must refuse it by the signer's name when another name is
#   expected. Microsoft's address serves whatever version is current; the
#   mode is for a run that downloads that package and applies Setup's rule
#   to it. The runtime minimum compiled in is onnxruntime.dll's (-OnnxRuntime
#   or $env:GARIM_INSTALLER_ORT_DIR), else 14.40, which is not the shipped
#   Setup's. It needs an elevated shell and a machine with no Garim (it
#   refuses otherwise and never removes one), starts the test Setup twice,
#   and removes HKLM\SOFTWARE\GarimTest before, between and after; the
#   package itself is never started.
# Without -Only it builds every variant with package.ps1, each into its own
# directory under -OutDir, and runs the tests. Before each test the machine
# is forced to the state where no Garim is installed; this removes C:\Program
# Files\Garim, Garim Camera's registration in both registry views (and the
# keys the tests plant for the stand-in class id {1234}),
# HKLM\SOFTWARE\Garim, Garim's uninstall entry, its Start-menu entry and the
# tests' HKLM\SOFTWARE\GarimTest, so run it only on a test machine. The
# in-use tests start the test holders the filter build makes
# (garim-test-holder*.exe, tests/holder.cpp) and release them, and only
# them, before the next test. The update tests start the update stand-in
# (garim-update-stand-in.exe, tests/update_stand_in.cpp) installed as
# garim-app.exe, end those they started, and only them, before the next
# test, and remove the folders under %PUBLIC% they made for its records. The runtime tests apply Setup's rule for
# Microsoft's package to files already on the machine and download
# nothing; on a runner GitHub hosts only ($env:GITHUB_ACTIONS is true and
# $env:RUNNER_ENVIRONMENT is github-hosted) one of them adds a test root to
# the machine's trusted roots and removes it again.
#
# Every Setup and uninstaller is started with one command line,
# /VERYSILENT /SUPPRESSMSGBOXES /NORESTART /LOG="<file>" (and /LANG= where
# a test reads the sentence of a refused Setup or the length of the text
# of the page that says what Setup does), and waited for
# with a limit; after an uninstaller the script also waits for the copy of
# it that does the work (_unins.tmp) to end. Each test prints ::group::
# lines for CI, ok or FAIL; a summary follows, and the exit code is 1 if any
# failed.
param(
    [ValidateSet('x64', 'arm64')][string]$Arch,
    [string]$SourceUrl,
    [string]$OutDir,
    [ValidateSet('RuntimeOnRunner', 'Compile', 'RuntimeAddress', 'RuntimeRule')][string]$Only,
    [string]$HostExe,
    [string]$OnnxRuntime,
    [string]$FiltersBuild,
    [string]$TestHost,
    [string]$RuntimePackage
)
Set-StrictMode -Version 2.0
$ErrorActionPreference = 'Stop'

# Printed at once, never part of a function's return value.
function Say([string]$Text) { [Console]::Out.WriteLine($Text) }

$Repository = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..\..\..'))
$Scripts = Split-Path -Parent $PSScriptRoot
$WindowsDir = Split-Path -Parent $Scripts
$Package = Join-Path $Scripts 'package.ps1'
$CheckInstall = Join-Path $Scripts 'check_install.ps1'
. (Join-Path $PSScriptRoot 'listener.ps1')
$Iss = Join-Path $WindowsDir 'installer\garim.iss'
# package.ps1's functions, in a module of their own so that its parameters
# do not replace this script's.
Import-Module (New-Module -Name GarimPackage -ScriptBlock { param($Path) . $Path; Export-ModuleMember -Function * } -ArgumentList $Package) -Force
# installer_messages.ps1's reader of the fluent files, the same way.
Import-Module (New-Module -Name GarimInstallerMessages -ScriptBlock { param($Path) . $Path; Export-ModuleMember -Function * } `
        -ArgumentList (Join-Path $Scripts 'installer_messages.ps1')) -Force
if (-not $Arch) {
    throw ('usage: installer.tests.ps1 -Arch x64|arm64 (-Only RuntimeOnRunner|Compile|RuntimeAddress | ' +
        '-Only RuntimeRule -RuntimePackage <file> | -SourceUrl <https://...>)')
}
if ($RuntimePackage -and $Only -ne 'RuntimeRule') { throw '-RuntimePackage is used only with -Only RuntimeRule' }
if ($Only -eq 'RuntimeRule' -and -not $RuntimePackage) { throw 'usage: installer.tests.ps1 -Arch x64|arm64 -Only RuntimeRule -RuntimePackage <file>' }
if (-not $OutDir) {
    if (-not $env:RUNNER_TEMP) { throw '-OutDir is required when RUNNER_TEMP is not set' }
    $OutDir = Join-Path $env:RUNNER_TEMP 'garim-installer'
}
$OutDir = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutDir)
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null

# Limits, in milliseconds.
$SetupLimit = 5 * 60 * 1000
$CopyLimit = 2 * 60 * 1000
$ProbeLimit = 10 * 60 * 1000

$TrustedRuntimeFloor = @{ Major = 14; Minor = 40 }
$RealRuntimePrefix = 'SOFTWARE\Microsoft\VisualStudio\14.0\VC\Runtimes'

# --- Registry helpers (HKLM, one view) ---

function Open-View([string]$View) {
    $registryView = if ($View -eq '32') { [Microsoft.Win32.RegistryView]::Registry32 } else { [Microsoft.Win32.RegistryView]::Registry64 }
    return [Microsoft.Win32.RegistryKey]::OpenBaseKey([Microsoft.Win32.RegistryHive]::LocalMachine, $registryView)
}

# Whether $Path may be deleted with its subkeys: not empty, no trailing
# backslash, no empty segment, and its last segment is neither CLSID
# nor Instance (compared ignoring case, as the registry does): the two
# keys whose subkeys are every class and every video input device.
function Test-DeletableKeyPath([string]$Path) {
    # An empty path and a trailing backslash are empty segments too.
    $segments = $Path.Split('\')
    if ($segments -contains '') { return $false }
    return $segments[-1] -notin 'CLSID', 'Instance'
}

function Remove-Key([string]$View, [string]$Path) {
    if (-not (Test-DeletableKeyPath $Path)) { throw "Remove-Key refuses $Path" }
    $base = Open-View $View
    try { $base.DeleteSubKeyTree($Path, $false) } finally { $base.Dispose() }
}

# Throws unless Test-DeletableKeyPath answers each case as expected and
# Remove-Key refuses a path the rule refuses. It calls the predicate, and
# Remove-Key once with such a path, chosen so that even a Remove-Key
# without the rule would delete nothing: the key does not exist and its
# parent is the tests' own.
function Assert-DeletableKeyPathRule {
    $category = 'SOFTWARE\Classes\CLSID\{860BB310-5D01-11d0-BD3B-00A0C911CE86}'
    $refused = @('', 'SOFTWARE\Classes\CLSID', 'SOFTWARE\Classes\CLSID\', 'software\classes\clsid', "$category\Instance",
        "$category\INSTANCE", "$category\Instance\", 'SOFTWARE\\Garim')
    $allowed = @('SOFTWARE\Garim', 'SOFTWARE\GarimTest', 'SOFTWARE\GarimTest\Runtimes', 'SOFTWARE\Classes\CLSID\{1234}',
        "$category\Instance\{1234}")
    foreach ($path in $refused) {
        if (Test-DeletableKeyPath $path) { throw "Test-DeletableKeyPath allows '$path'" }
    }
    foreach ($path in $allowed) {
        if (-not (Test-DeletableKeyPath $path)) { throw "Test-DeletableKeyPath refuses '$path'" }
    }
    $message = $null
    try { Remove-Key '64' 'SOFTWARE\GarimTest\Instance' } catch { $message = $_.Exception.Message }
    if (-not $message -or -not $message.StartsWith('Remove-Key refuses')) {
        throw "Remove-Key did not refuse a path the rule refuses (got: '$message')"
    }
}

function Add-Key([string]$View, [string]$Path) {
    $base = Open-View $View
    try { $base.CreateSubKey($Path).Dispose() } finally { $base.Dispose() }
}

function Test-Key([string]$View, [string]$Path) {
    $base = Open-View $View
    try {
        $key = $base.OpenSubKey($Path)
        if ($key) { $key.Dispose(); return $true }
        return $false
    } finally { $base.Dispose() }
}

# Sets one value; $Kind is DWord or String.
function Set-Value([string]$View, [string]$Path, [string]$Name, $Data, [string]$Kind = 'DWord') {
    $base = Open-View $View
    try {
        $key = $base.CreateSubKey($Path)
        $key.SetValue($Name, $Data, [Microsoft.Win32.RegistryValueKind]$Kind)
        $key.Dispose()
    } finally { $base.Dispose() }
}

function Get-Values([string]$View, [string]$Path) {
    $base = Open-View $View
    try {
        $key = $base.OpenSubKey($Path)
        if (-not $key) { return '(absent)' }
        $text = @($key.GetValueNames() | ForEach-Object { "$_=$($key.GetValue($_)) ($($key.GetValueKind($_)))" }) -join ', '
        $key.Dispose()
        return $text
    } finally { $base.Dispose() }
}

function Get-DwordValue([string]$View, [string]$Path, [string]$Name) {
    $base = Open-View $View
    try {
        $key = $base.OpenSubKey($Path)
        if (-not $key) { return $null }
        try {
            if (@($key.GetValueNames()) -notcontains $Name -or $key.GetValueKind($Name) -ne 'DWord') { return $null }
            return [int]$key.GetValue($Name)
        } finally { $key.Dispose() }
    } finally { $base.Dispose() }
}

# --- The runtime on this machine ---

function Show-RuntimeKeys {
    foreach ($name in 'x64', 'arm64', 'x86') {
        foreach ($view in '32', '64') {
            Say "  runtime key $name, $view-bit view: $(Get-Values $view "$RealRuntimePrefix\$name")"
        }
    }
}

function Test-RuntimeQualifies([string]$Prefix, [string]$Name, [int]$Major, [int]$Minor) {
    foreach ($view in '32', '64') {
        $foundMajor = Get-DwordValue $view "$Prefix\$Name" 'Major'
        $foundMinor = Get-DwordValue $view "$Prefix\$Name" 'Minor'
        if ($null -ne $foundMajor -and $null -ne $foundMinor -and
            ($foundMajor -gt $Major -or ($foundMajor -eq $Major -and $foundMinor -ge $Minor))) { return $true }
    }
    return $false
}

function Invoke-RuntimeOnRunner {
    Say 'The Microsoft C++ runtime keys on this machine:'
    Show-RuntimeKeys
    # 14.40 here: the real minimum comes from onnxruntime.dll, which this
    # step runs before.
    if (-not (Test-RuntimeQualifies $RealRuntimePrefix $Arch $TrustedRuntimeFloor.Major $TrustedRuntimeFloor.Minor)) {
        throw ("no $RealRuntimePrefix\$Arch with Major and Minor of $($TrustedRuntimeFloor.Major).$($TrustedRuntimeFloor.Minor) or " +
            "later in either registry view: the installer tests need a machine image with Microsoft's C++ runtime for $Arch")
    }
    Say "runtime on this machine: $Arch, $($TrustedRuntimeFloor.Major).$($TrustedRuntimeFloor.Minor) or later"
}

# --- Processes ---

# Starts $File and waits at most $Limit ms; kills it and throws on timeout.
# Returns the exit code.
function Wait-Process2([string]$File, [string[]]$Arguments, [int]$Limit, [string]$What) {
    $process = Start-Process -FilePath $File -ArgumentList $Arguments -PassThru -NoNewWindow
    $null = $process.Handle # keeps the exit code readable after the exit
    if (-not $process.WaitForExit($Limit)) {
        $process | Stop-Process -Force
        throw "$What did not end within $($Limit / 1000) s and was killed"
    }
    return $process.ExitCode
}

# The quiet switches, $Quiet in place of the usual three when given, then
# /LOG when $Log is given.
function Get-SilentArguments([string]$Log, [string[]]$Quiet = @()) {
    $arguments = @('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART')
    if ($Quiet.Count -gt 0) { $arguments = @($Quiet) }
    if ($Log) { $arguments += "/LOG=`"$Log`"" }
    return , $arguments
}

$script:LogNumber = 0
function New-LogPath([string]$What) {
    $script:LogNumber++
    $logs = Join-Path $OutDir 'logs'
    New-Item -ItemType Directory -Force -Path $logs | Out-Null
    return Join-Path $logs ('{0:D3}-{1}.log' -f $script:LogNumber, $What)
}

# Runs a setup program silently; returns (ExitCode, Log). -Quiet replaces
# the quiet switches (Get-SilentArguments).
function Invoke-Setup([string]$Setup, [string[]]$Extra = @(), [switch]$NoLog, [string[]]$Quiet = @()) {
    $log = if ($NoLog) { '' } else { New-LogPath 'setup' }
    $arguments = @(Get-SilentArguments $log $Quiet) + $Extra
    $exit = Wait-Process2 $Setup $arguments $SetupLimit "Setup $(Split-Path -Leaf $Setup)"
    Say "Setup $(Split-Path -Leaf $Setup) $($Extra -join ' '): exit $exit$(if ($log) { ", log $log" })"
    return [pscustomobject]@{ ExitCode = $exit; Log = $log }
}

function Get-InstallDir {
    $base = Open-View '64'
    try {
        $key = $base.OpenSubKey('SOFTWARE\Microsoft\Windows\CurrentVersion')
        return Join-Path ([string]$key.GetValue('ProgramFilesDir')) 'Garim'
    } finally { $base.Dispose() }
}
$InstallDir = Get-InstallDir

# The ids of the uninstallers this script started: only their copies are
# ever stopped.
$script:UninstallerIds = New-Object Collections.Generic.List[int]

# Waits, at most $CopyLimit, until the working copy of the uninstaller with
# id $ParentId has ended AND $Uninstaller is gone. Inno Setup's uninstaller
# (at tag is-6_7_1, Setup.Uninstall.pas, RunFirstPhase) copies itself to
# _unins.tmp in a new directory under the temporary directory and runs the
# copy, which does the work; the first process ends when the copy tells it
# to, before the copy has finished. Not finding the copy is therefore no
# proof it has ended: the uninstaller's own file must be gone too.
function Wait-UninstallCopy([int]$ParentId, [string]$Uninstaller) {
    $deadline = [DateTime]::UtcNow.AddMilliseconds($CopyLimit)
    while ($true) {
        $copies = @(Get-CimInstance Win32_Process -Filter "Name = '_unins.tmp' AND ParentProcessId = $ParentId")
        $left = Test-Path -LiteralPath $Uninstaller
        if ($copies.Count -eq 0 -and -not $left) { return }
        if ([DateTime]::UtcNow -gt $deadline) {
            throw "after $($CopyLimit / 1000) s the uninstaller's copy is $(if ($copies.Count) { 'still running' } else { 'gone' }) and unins000.exe is $(if ($left) { 'still there' } else { 'gone' })"
        }
        Start-Sleep -Milliseconds 250
    }
}

# Runs the installed uninstaller silently and waits for its copy; returns
# (ExitCode, Log). With -ExpectRefusal it returns when the uninstaller's
# process ends: a refusal leaves unins000.exe in place, and that process
# ends only after the copy that refused has ended (RunFirstPhase waits for
# it). A silent uninstall that showed a box would wait for a click; the
# time limit here is what fails it.
# -Quiet runs it as Windows' quiet uninstall command does, /SILENT without
# /SUPPRESSMSGBOXES (Inno Setup's QuietUninstallString, Setup.Install.pas
# L310 at is-6_7_1), so a box it showed would not be answered.
function Invoke-Uninstall([switch]$NoLog, [switch]$ExpectRefusal, [switch]$Quiet) {
    $uninstaller = Join-Path $InstallDir 'unins000.exe'
    if (-not (Test-Path -LiteralPath $uninstaller)) { throw "no uninstaller at $uninstaller" }
    $log = if ($NoLog) { '' } else { New-LogPath 'uninstall' }
    $arguments = Get-SilentArguments $log
    if ($Quiet) {
        $arguments = @('/SILENT')
        if ($log) { $arguments += "/LOG=`"$log`"" }
    }
    $process = Start-Process -FilePath $uninstaller -ArgumentList $arguments -PassThru -NoNewWindow
    $null = $process.Handle
    $processId = $process.Id
    $script:UninstallerIds.Add($processId)
    if (-not $process.WaitForExit($SetupLimit)) {
        $process | Stop-Process -Force
        throw "the uninstaller did not end within $($SetupLimit / 1000) s and was killed"
    }
    if (-not $ExpectRefusal) { Wait-UninstallCopy $processId $uninstaller }
    Say "uninstaller: exit $($process.ExitCode)$(if ($log) { ", log $log" })"
    return [pscustomobject]@{ ExitCode = $process.ExitCode; Log = $log }
}

# Starts a setup program silently without waiting; returns (Process, Log).
function Start-Setup([string]$Setup) {
    $log = New-LogPath 'setup'
    $process = Start-Process -FilePath $Setup -ArgumentList (Get-SilentArguments $log) -PassThru -NoNewWindow
    $null = $process.Handle
    return [pscustomobject]@{ Process = $process; Log = $log }
}

# Waits for a Setup from Start-Setup; returns (ExitCode, Log).
function Wait-Setup($Started) {
    if (-not $Started.Process.WaitForExit($SetupLimit)) {
        $Started.Process | Stop-Process -Force
        throw "Setup did not end within $($SetupLimit / 1000) s and was killed"
    }
    Say "Setup: exit $($Started.Process.ExitCode), log $($Started.Log)"
    return [pscustomobject]@{ ExitCode = $Started.Process.ExitCode; Log = $Started.Log }
}

# A file another process is still writing (a running Setup's log): opened
# for reading, sharing write with that process.
function Read-SharedText([string]$Path) {
    $stream = New-Object IO.FileStream($Path, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::ReadWrite)
    try {
        $reader = New-Object IO.StreamReader($stream)
        return $reader.ReadToEnd()
    } finally { $stream.Dispose() }
}

# The first line of a running Setup's log that matches $Pattern, waited for
# at most $SetupLimit; throws when Setup ends or the time passes first.
function Wait-LogLine([string]$Log, [string]$Pattern, $Process) {
    $deadline = [DateTime]::UtcNow.AddMilliseconds($SetupLimit)
    while ($true) {
        $ended = $Process.HasExited
        if (Test-Path -LiteralPath $Log) {
            $lines = @((Read-SharedText $Log) -split '\r?\n')
            $found = @($lines | Where-Object { $_ -match $Pattern })
            if ($found.Count -gt 0) { return $found[0] }
        }
        if ($ended) { throw "Setup ended without a line matching '$Pattern' in $Log" }
        if ([DateTime]::UtcNow -gt $deadline) { throw "no line matching '$Pattern' in $Log within $($SetupLimit / 1000) s" }
        Start-Sleep -Milliseconds 100
    }
}

# --- Holders (platform/windows/tests/holder.cpp) ---

# The holders this script started, each with the event that releases it:
# only these are ever stopped.
$script:Holders = New-Object Collections.Generic.List[object]
$HolderLimit = 30 * 1000

# Starts a holder and returns its process once it has printed "ready", that
# is once it holds the file.
function Start-Holder([string]$Exe, [string]$Mode, [string]$Path, [int]$Seconds = 0) {
    $name = 'garim-test-holder-' + [guid]::NewGuid().ToString('N')
    $event = New-Object Threading.EventWaitHandle($false, ([Threading.EventResetMode]::ManualReset), $name)
    $arguments = "$Mode `"$Path`" $name"
    if ($Seconds -gt 0) { $arguments += " $Seconds" }
    $info = New-Object Diagnostics.ProcessStartInfo($Exe, $arguments)
    $info.UseShellExecute = $false
    $info.RedirectStandardOutput = $true
    $process = [Diagnostics.Process]::Start($info)
    $script:Holders.Add([pscustomobject]@{ Process = $process; Event = $event })
    $line = $process.StandardOutput.ReadLineAsync()
    if (-not $line.Wait($HolderLimit)) { throw "holder $Mode ${Path}: not ready within $($HolderLimit / 1000) s" }
    if ($line.Result -ne 'ready') { throw "holder $Mode ${Path}: '$($line.Result)' instead of ready" }
    Say "  holder $(Split-Path -Leaf $Exe) ${Mode}: process $($process.Id), session $($process.SessionId)"
    return $process
}

# Releases every holder this script started, and kills one that does not
# end within the limit (by its own process object, never by a looked-up id).
function Stop-Holders {
    foreach ($holder in $script:Holders) {
        $holder.Event.Set() | Out-Null
        if (-not $holder.Process.WaitForExit($HolderLimit)) {
            $holder.Process.Kill()
            $holder.Process.WaitForExit($HolderLimit) | Out-Null
        }
        $holder.Event.Dispose()
        $holder.Process.Dispose()
    }
    $script:Holders.Clear()
}

# --- The update stand-in (platform/windows/tests/update_stand_in.cpp) ---

# The stand-ins this script started: only these are ever ended.
$script:StandIns = New-Object Collections.Generic.List[object]
# The folders the update records are written to, each made by this script.
$script:RecordDirs = New-Object Collections.Generic.List[string]

# A new name of the form Setup's update mode takes: the prefix, then 32
# lowercase hexadecimal digits.
function New-UpdateEventName { return 'Local\me.netwalk.garim.update-' + [guid]::NewGuid().ToString('N') }

# Starts the stand-in $Exe waiting for a new event; returns (Process, Event)
# once it has printed "ready", that is once the event exists. With $Child
# (the stand-in's "--child" arguments, for example '10000' or
# '60000 --child-first') it also starts a child from its own file, which
# stands for a capture process (ADR-0032), and returns it as Child.
function Start-StandIn([string]$Exe, [switch]$Stay, [string]$Child) {
    $eventName = New-UpdateEventName
    $arguments = "--event $eventName"
    if ($Stay) { $arguments += ' --stay' }
    if ($Child) { $arguments += " --child $Child" }
    $info = New-Object Diagnostics.ProcessStartInfo($Exe, $arguments)
    $info.UseShellExecute = $false
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardInput = $true
    $process = [Diagnostics.Process]::Start($info)
    $null = $process.Handle # keeps the exit code readable after the exit
    $script:StandIns.Add($process)
    $line = $process.StandardOutput.ReadLineAsync()
    if (-not $line.Wait($HolderLimit)) { throw "stand-in ${Exe}: not ready within $($HolderLimit / 1000) s" }
    if ($line.Result -ne 'ready') { throw "stand-in ${Exe}: '$($line.Result)' instead of ready" }
    Say "  stand-in $(Split-Path -Leaf $Exe): process $($process.Id), session $($process.SessionId)"
    $result = [pscustomobject]@{ Process = $process; Event = $eventName; Child = $null }
    if ($Child) { $result.Child = Open-StandInChild $Exe $process }
    return $result
}

# Reads the stand-in's "child <pid>" line and returns that process, tracked
# in $script:StandIns, only when it is the child: it runs from $Exe and did
# not start before its host. The host keeps its child's handle until it
# exits, so the id is the child's while the line is read; the check is a
# second, independent confirmation before a process found by id is ever
# tracked, since the tests never end a process on an id alone.
function Open-StandInChild([string]$Exe, $Parent) {
    $line = $Parent.StandardOutput.ReadLineAsync()
    if (-not $line.Wait($HolderLimit)) { throw "stand-in ${Exe}: no child line within $($HolderLimit / 1000) s" }
    if ($line.Result -notmatch '^child (\d+)$') { throw "stand-in ${Exe}: '$($line.Result)' instead of child <pid>" }
    $id = [int]$Matches[1]
    $child = $null
    try {
        $child = [Diagnostics.Process]::GetProcessById($id)
        $null = $child.Handle # keeps the exit code readable after the exit
        $isChild = [string]::Equals($child.Path, $Exe, [StringComparison]::OrdinalIgnoreCase) -and
        $child.StartTime -ge $Parent.StartTime
    } catch { $isChild = $false }
    if (-not $isChild) {
        if ($child) { $child.Dispose() }
        throw "stand-in ${Exe}: its child $id is not running from it"
    }
    $script:StandIns.Add($child)
    Say "  its child: process $id"
    return $child
}

# Throws unless the stand-in's child has ended within $Within milliseconds
# with exit $Code (0: it lingered and left by itself; 6: its host ended it).
function Assert-ChildEnded($StandIn, [int]$Within, [int]$Code) {
    if (-not $StandIn.Child.WaitForExit($Within)) { throw "the stand-in's child still runs after $Within ms" }
    if ($StandIn.Child.ExitCode -ne $Code) { throw "the stand-in's child ended with exit $($StandIn.Child.ExitCode), not $Code" }
}

# Throws unless the stand-in printed "signalled" (Setup set its event).
function Assert-Signalled($StandIn) {
    $line = $StandIn.Process.StandardOutput.ReadLineAsync()
    if (-not $line.Wait($HolderLimit)) { throw 'the stand-in printed nothing after ready: not signalled' }
    if ($line.Result -ne 'signalled') { throw "the stand-in printed '$($line.Result)' instead of signalled" }
}

# Throws unless the stand-in's event exists and is not set, and the
# stand-in still runs: Setup asked nothing of it.
function Assert-NotSignalled($StandIn) {
    $event = [Threading.EventWaitHandle]::OpenExisting($StandIn.Event)
    try { if ($event.WaitOne(0)) { throw 'the stand-in''s event is set' } } finally { $event.Dispose() }
    if ($StandIn.Process.HasExited) { throw "the stand-in ended (exit $($StandIn.Process.ExitCode))" }
}

# Throws unless the stand-in has ended (within the limit) with exit 0.
function Assert-Ended($StandIn) {
    if (-not $StandIn.Process.WaitForExit($HolderLimit)) { throw 'the stand-in still runs' }
    if ($StandIn.Process.ExitCode -ne 0) { throw "the stand-in ended with exit $($StandIn.Process.ExitCode)" }
}

# Closes every stand-in's input (a --stay stand-in then ends) and ends one
# still running (by its own process object, never by a looked-up id).
function Stop-StandIns {
    foreach ($process in $script:StandIns) {
        if (-not $process.HasExited) {
            try { $process.StandardInput.Close() } catch { Say "  (closing a stand-in's input: $($_.Exception.Message))" }
            if (-not $process.WaitForExit(2000)) {
                $process.Kill()
                $process.WaitForExit($HolderLimit) | Out-Null
            }
        }
        $process.Dispose()
    }
    $script:StandIns.Clear()
}

# A folder of this script's own under %PUBLIC%, in which Users may write (a
# stand-in started at the level of a non-elevated caller writes there), and
# the test value UpdateRecord naming a file in it, which the stand-in
# started with --update-outcome writes. Returns the file's path.
function New-UpdateRecord {
    $dir = Join-Path $env:PUBLIC ('garim-update-record-' + [guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Path $dir | Out-Null
    $script:RecordDirs.Add($dir)
    & icacls.exe $dir /grant '*S-1-5-32-545:(OI)(CI)M' | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "icacls /grant on $dir failed ($LASTEXITCODE)" }
    $file = Join-Path $dir 'record.txt'
    Set-Value '64' 'SOFTWARE\GarimTest' 'UpdateRecord' $file 'String'
    return $file
}

# The record the stand-in wrote, waited for at most 10 s, then the end of
# the process that wrote it; returns (Argument, User, Integrity).
function Wait-UpdateRecord([string]$File) {
    $deadline = [DateTime]::UtcNow.AddSeconds(10)
    $text = ''
    while (-not $text.EndsWith("`r`n")) {
        if ([DateTime]::UtcNow -gt $deadline) { throw "no record in $File within 10 s" }
        Start-Sleep -Milliseconds 100
        if (Test-Path -LiteralPath $File) { $text = Read-SharedText $File }
    }
    Say "  record: $($text.Trim())"
    if ($text.Trim() -notmatch '^argument=(\S+) user=(.+) integrity=(\S+) pid=(\d+)$') { throw "the record cannot be read: $text" }
    $record = [pscustomobject]@{ Argument = $Matches[1]; User = $Matches[2]; Integrity = $Matches[3] }
    $writer = Get-Process -Id ([int]$Matches[4]) -ErrorAction SilentlyContinue
    if ($writer) {
        try { if (-not $writer.WaitForExit(10000)) { throw 'the recorded process still runs after 10 s' } } finally { $writer.Dispose() }
    }
    return $record
}

# Removes the record folders this script made, each by its own path.
function Remove-UpdateRecords {
    foreach ($dir in $script:RecordDirs) { if (Test-Path -LiteralPath $dir) { Remove-Item -LiteralPath $dir -Recurse -Force } }
    $script:RecordDirs.Clear()
}

# One RM_PROCESS_INFO record's values for Set-HolderRecords. Process id 0
# by default: Setup then never opens a process to read its path, so a
# record stands for another program whatever runs on the machine.
function New-HolderRecord([string]$Name, [uint32]$Session, [uint32]$Type = 5, [uint32]$ProcessId = 0) {
    return [pscustomobject]@{ Name = $Name; Session = $Session; Type = $Type; ProcessId = $ProcessId; Status = 1; Restartable = 0 }
}

# Writes the test build's HolderRecords value: the records as Restart
# Manager returns them, laid out here from Microsoft's RM_PROCESS_INFO
# (restartmanager.h), not by the script's parser: the process id and a
# start time (12 bytes), 256 UTF-16 characters of name, 64 of service
# name, then four 32-bit values, type at 652, status at 656, session at
# 660, restartable at 664; 668 bytes a record.
function Set-HolderRecords([object[]]$Records) {
    $bytes = New-Object byte[] (668 * $Records.Count)
    for ($i = 0; $i -lt $Records.Count; $i++) {
        $record = $Records[$i]
        $at = 668 * $i
        $name = [Text.Encoding]::Unicode.GetBytes($record.Name)
        if ($name.Length -gt 510) { throw 'a record name is longer than 255 characters' }
        [BitConverter]::GetBytes([uint32]$record.ProcessId).CopyTo($bytes, $at)
        $name.CopyTo($bytes, $at + 12)
        [BitConverter]::GetBytes([uint32]$record.Type).CopyTo($bytes, $at + 652)
        [BitConverter]::GetBytes([uint32]$record.Status).CopyTo($bytes, $at + 656)
        [BitConverter]::GetBytes([uint32]$record.Session).CopyTo($bytes, $at + 660)
        [BitConverter]::GetBytes([uint32]$record.Restartable).CopyTo($bytes, $at + 664)
    }
    Set-Value '64' 'SOFTWARE\GarimTest' 'HolderRecords' $bytes 'Binary'
}

# The value of a run's one "garim-holders:" line.
function Get-HoldersValue($Run) {
    $messages = Get-LogMessages $Run.Log
    $values = @($messages | ForEach-Object { if ($_ -match '^garim-holders: (.*)$') { $Matches[1] } })
    if ($values.Count -ne 1) { throw "expected one garim-holders line in $($Run.Log), found $($values.Count)" }
    return $values[0]
}

function Assert-Holders($Run, [string]$Expected) {
    $value = Get-HoldersValue $Run
    if ($value -cne $Expected) { throw "garim-holders: expected '$Expected', got '$value'" }
}

# The test build's "garim-test-record:" lines of a run, printed and parsed.
function Get-HolderRecords($Run) {
    $records = New-Object Collections.Generic.List[object]
    $messages = Get-LogMessages $Run.Log
    foreach ($line in $messages) {
        if ($line -match '^garim-test-record: pid=(\d+) type=(\d+) status=(\d+) session=(\d+) restartable=(\d+)$') {
            Say "  record: $line"
            $records.Add([pscustomobject]@{ ProcessId = [uint64]$Matches[1]; Type = [uint64]$Matches[2]; Status = [uint64]$Matches[3]
                    Session = [uint64]$Matches[4]; Restartable = [uint64]$Matches[5] })
        }
    }
    return , $records.ToArray()
}

# --- The machine's state ---

$Clsid = Get-TransportClsid (Read-TextLines (Join-Path $WindowsDir 'src\garim_transport.h'))
$CategoryEntry = "SOFTWARE\Classes\CLSID\{860BB310-5D01-11d0-BD3B-00A0C911CE86}\Instance\$Clsid"
# The keys of the stand-in class id {1234} (Set-StandInClassId), which the
# tests plant and a test build must leave: {1234} is no class id.
$StandInClassKey = 'SOFTWARE\Classes\CLSID\{1234}'
$StandInCategoryEntry = 'SOFTWARE\Classes\CLSID\{860BB310-5D01-11d0-BD3B-00A0C911CE86}\Instance\{1234}'
$AppGuid = & { . $CheckInstall; $AppGuid }
$UninstallKey = "SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{$AppGuid}_is1"
$StartMenuEntry = Join-Path $env:ProgramData 'Microsoft\Windows\Start Menu\Programs\Garim.lnk'

# The junctions this script made: the only reparse points it removes, and
# it removes each as a link, never what it points to.
$script:MadeJunctions = New-Object Collections.Generic.List[string]

# Removes $Path if it is a reparse point this script made (the link alone:
# RemoveDirectory on a junction leaves its target as it is); throws if it is
# one the script did not make, before anything would follow it.
function Remove-OwnReparsePoint([string]$Path) {
    $item = Get-Item -LiteralPath $Path -Force
    if (($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -eq 0) { return }
    if (-not $script:MadeJunctions.Contains($Path)) {
        throw "reset: $Path is a reparse point this script did not make; remove it by hand"
    }
    [IO.Directory]::Delete($Path, $false)
    $script:MadeJunctions.Remove($Path) | Out-Null
}

# Walks $Path's tree without entering a reparse point: removes each one this
# script made, as a link, and throws on any other (Remove-OwnReparsePoint);
# gives every directory the Administrators group as owner and its inherited
# rules back BEFORE listing it, so a directory a test left unlistable,
# foreign-owned or protected can be walked. Afterwards nothing below $Path
# leads elsewhere, so a recursive delete cannot follow a junction (Windows
# PowerShell 5.1 would).
function Clear-TreeForRemoval([string]$Path) {
    $item = Get-Item -LiteralPath $Path -Force
    if (($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
        Remove-OwnReparsePoint $Path
        return
    }
    if (-not $item.PSIsContainer) { return }
    & takeown.exe /F $Path /A | Out-Null
    & icacls.exe $Path /reset /C /Q | Out-Null
    foreach ($child in @(Get-ChildItem -LiteralPath $Path -Force)) { Clear-TreeForRemoval $child.FullName }
}

# Forces the machine to the state with no Garim, whatever an earlier test
# left: releases the holders and ends the stand-ins this script started
# (first, so nothing it removes is held), removes its record folders, ends
# leftover copies of the uninstallers this script started, makes the
# directory's tree safe to remove, runs an installed uninstaller, then
# removes what remains directly.
function Reset-Machine {
    Stop-Holders
    Stop-StandIns
    Remove-UpdateRecords
    foreach ($parent in $script:UninstallerIds) {
        Get-CimInstance Win32_Process -Filter "Name = '_unins.tmp' AND ParentProcessId = $parent" | ForEach-Object {
            Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue
        }
    }
    if (Test-Path -LiteralPath $InstallDir) { Clear-TreeForRemoval $InstallDir }
    if (Test-Path -LiteralPath (Join-Path $InstallDir 'unins000.exe')) {
        try { Invoke-Uninstall | Out-Null } catch { Say "  (reset: the uninstaller failed: $($_.Exception.Message))" }
    }
    if (Test-Path -LiteralPath $InstallDir) { Remove-Item -LiteralPath $InstallDir -Recurse -Force }
    foreach ($view in '32', '64') {
        Remove-Key $view "SOFTWARE\Classes\CLSID\$Clsid"
        Remove-Key $view $CategoryEntry
        Remove-Key $view $StandInClassKey
        Remove-Key $view $StandInCategoryEntry
        Remove-Key $view 'SOFTWARE\Garim'
        Remove-Key $view $UninstallKey
        Remove-Key $view 'SOFTWARE\GarimTest'
    }
    if (Test-Path -LiteralPath $StartMenuEntry) { Remove-Item -LiteralPath $StartMenuEntry -Force }
}

function Assert-State([string]$Mode, [string]$Version = '', [string]$FileList = '', [string]$Snapshot = '') {
    $arguments = @{ Mode = $Mode; Arch = $Arch }
    if ($Version) { $arguments.Version = $Version }
    if ($FileList) { $arguments.FileList = $FileList }
    if ($Snapshot) { $arguments.Snapshot = $Snapshot }
    & $CheckInstall @arguments | ForEach-Object { Say "$_" }
    if ($LASTEXITCODE -ne 0) { throw "check_install -Mode $Mode failed" }
}

function Assert-ExitCode([int]$Expected, $Run) {
    if ($Run.ExitCode -ne $Expected) { throw "expected exit $Expected, got $($Run.ExitCode)" }
}

# Each line's message, without Inno Setup's time stamp, so that a token is
# matched only where a message begins and never inside another program's
# name further along a line.
function Get-LogMessages([string]$Log) {
    return , @(Get-Content -LiteralPath $Log | ForEach-Object { $_ -replace '^\d{4}-\d\d-\d\d \d\d:\d\d:\d\d\.\d{3}\s+', '' })
}

# The token line "garim-refusal: <token>" at the start of a message.
function Assert-Token([string]$Token, $Run) {
    $messages = Get-LogMessages $Run.Log
    $lines = @($messages | Where-Object { $_.StartsWith('garim-refusal: ') })
    if (@($lines | Where-Object { $_ -match "^garim-refusal: $([regex]::Escape($Token))(\s|$)" }).Count -eq 0) {
        throw "no 'garim-refusal: $Token' in $($Run.Log) (found: $($lines -join ' | '))"
    }
}

# Exit 7 and the token line in the log.
function Assert-Refused([string]$Token, $Run) {
    Assert-ExitCode 7 $Run
    Assert-Token $Token $Run
}

# A failure during installation, rolled back: exit 5, or 4 for an error
# raised by the script (installer\README.md).
function Assert-FailedDuringInstall($Run) {
    if (@(4, 5) -notcontains $Run.ExitCode) { throw "expected exit 4 or 5, got $($Run.ExitCode)" }
}

# The InprocServer32 value of Garim Camera's class in one view, or $null.
function Get-ServerValue([string]$View) {
    $base = Open-View $View
    try {
        $key = $base.OpenSubKey("SOFTWARE\Classes\CLSID\$Clsid\InprocServer32")
        if (-not $key) { return $null }
        try { return [string]$key.GetValue('') } finally { $key.Dispose() }
    } finally { $base.Dispose() }
}

function Test-CategoryEntry([string]$View) {
    $base = Open-View $View
    try {
        $key = $base.OpenSubKey($CategoryEntry)
        if ($key) { $key.Dispose(); return $true }
        return $false
    } finally { $base.Dispose() }
}

# Every path of $Planted is still there in both views, and Garim Camera's own
# keys are in neither.
function Assert-StandInKeysKept([string[]]$Planted) {
    foreach ($view in '32', '64') {
        foreach ($path in $Planted) {
            if (-not (Test-Key $view $path)) { throw "the $view-bit view lost $path" }
        }
        if ((Test-Key $view "SOFTWARE\Classes\CLSID\$Clsid") -or (Test-CategoryEntry $view)) {
            throw "the $view-bit view still has Garim Camera's keys"
        }
    }
}

# The entries of an SDDL text's DACL part, each with its parentheses, found
# by the top-level parentheses after D: and sorted ordinally, so two DACLs
# with the same entries in another order give the same list.
function Get-DaclEntries([string]$Sddl) {
    $entries = New-Object Collections.Generic.List[string]
    $depth = 0
    $start = 0
    for ($i = $Sddl.IndexOf('D:'); $i -ge 0 -and $i -lt $Sddl.Length; $i++) {
        if ($Sddl[$i] -eq '(') {
            if ($depth -eq 0) { $start = $i }
            $depth++
        } elseif ($Sddl[$i] -eq ')') {
            $depth--
            if ($depth -eq 0) { $entries.Add($Sddl.Substring($start, $i - $start + 1)) }
        } elseif ($depth -eq 0 -and $entries.Count -gt 0 -and $Sddl[$i] -eq 'S' -and $i + 1 -lt $Sddl.Length -and $Sddl[$i + 1] -eq ':') {
            break
        }
    }
    [string[]]$sorted = $entries.ToArray()
    [Array]::Sort($sorted, [StringComparer]::Ordinal)
    return , $sorted
}

# Sets a directory's DACL exactly as the SDDL text gives it, with
# SetFileSecurityW, which applies no inheritance (so a DACL that is missing
# altogether, NO_ACCESS_CONTROL, or a callback entry can be set; Set-Acl
# would turn the first into an entry for everyone).
function Set-DirectoryDacl([string]$Path, [string]$Sddl) {
    if (-not ('GarimTest.FileSecurity' -as [type])) {
        Add-Type -TypeDefinition @'
using System;
using System.ComponentModel;
using System.Runtime.InteropServices;
namespace GarimTest {
    public static class FileSecurity {
        [DllImport("advapi32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
        static extern bool ConvertStringSecurityDescriptorToSecurityDescriptorW(string text, uint revision, out IntPtr descriptor, IntPtr size);
        [DllImport("advapi32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
        static extern bool SetFileSecurityW(string path, uint information, IntPtr descriptor);
        [DllImport("kernel32.dll")]
        static extern IntPtr LocalFree(IntPtr memory);
        public static void SetDacl(string path, string sddl) {
            IntPtr descriptor;
            if (!ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl, 1, out descriptor, IntPtr.Zero)) throw new Win32Exception();
            try {
                // 4: DACL_SECURITY_INFORMATION.
                if (!SetFileSecurityW(path, 4, descriptor)) throw new Win32Exception();
            } finally {
                LocalFree(descriptor);
            }
        }
    }
}
'@
    }
    [GarimTest.FileSecurity]::SetDacl($Path, $Sddl)
}

# Whether this process holds SeBackupPrivilege enabled; a Setup it starts
# inherits its token. whoami's CSV columns are name, description, state.
function Test-BackupPrivilegeEnabled {
    $rows = @(& whoami.exe /priv /fo csv /nh | ConvertFrom-Csv -Header Name, Description, State)
    return @($rows | Where-Object { $_.Name -eq 'SeBackupPrivilege' -and $_.State -eq 'Enabled' }).Count -gt 0
}

function Assert-LogHas([string]$Log, [string]$Pattern) {
    if (-not (Select-String -LiteralPath $Log -Pattern $Pattern -Quiet)) { throw "no line matching '$Pattern' in $Log" }
}

# The icon groups (RT_GROUP_ICON) of a program or library, loaded as data
# only (nothing of it runs): each group's name ("#<id>" for a number,
# "name:<text>" for a string), in the order of the file's resource
# directory, which lists named entries first, sorted, then numbered ones;
# and for the first group, the one the shell shows (build_icon_res.rs cites
# the rule), its languages, its bytes, and the bytes of each icon (RT_ICON)
# it names by id (null when there is no such icon). Every byte is copied
# before the file is freed.
function Read-IconResources([string]$File) {
    if (-not ('GarimTest.IconResources' -as [type])) {
        Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.Runtime.InteropServices;
namespace GarimTest {
    public class IconResources {
        public List<string> Groups = new List<string>();
        public List<ushort> Languages = new List<ushort>();
        public byte[] Group;
        public Dictionary<int, byte[]> Icons = new Dictionary<int, byte[]>();

        delegate bool NameProc(IntPtr module, IntPtr type, IntPtr name, IntPtr param);
        delegate bool LanguageProc(IntPtr module, IntPtr type, IntPtr name, ushort language, IntPtr param);
        [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
        static extern IntPtr LoadLibraryExW(string path, IntPtr file, uint flags);
        [DllImport("kernel32.dll")]
        static extern bool FreeLibrary(IntPtr module);
        [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
        static extern bool EnumResourceNamesW(IntPtr module, IntPtr type, NameProc proc, IntPtr param);
        [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
        static extern bool EnumResourceLanguagesW(IntPtr module, IntPtr type, IntPtr name, LanguageProc proc, IntPtr param);
        [DllImport("kernel32.dll", CharSet = CharSet.Unicode)]
        static extern IntPtr FindResourceW(IntPtr module, IntPtr name, IntPtr type);
        [DllImport("kernel32.dll")]
        static extern IntPtr LoadResource(IntPtr module, IntPtr resource);
        [DllImport("kernel32.dll")]
        static extern IntPtr LockResource(IntPtr data);
        [DllImport("kernel32.dll")]
        static extern uint SizeofResource(IntPtr module, IntPtr resource);

        static readonly IntPtr RtIcon = (IntPtr)3;
        static readonly IntPtr RtGroupIcon = (IntPtr)14;

        // IS_INTRESOURCE: a name below 0x10000 is a number, not a pointer.
        static bool IsNumber(IntPtr name) { return (name.ToInt64() >> 16) == 0; }

        static byte[] Copy(IntPtr module, IntPtr name, IntPtr type) {
            IntPtr found = FindResourceW(module, name, type);
            if (found == IntPtr.Zero) return null;
            IntPtr loaded = LoadResource(module, found);
            IntPtr data = loaded == IntPtr.Zero ? IntPtr.Zero : LockResource(loaded);
            if (data == IntPtr.Zero) return null;
            byte[] bytes = new byte[SizeofResource(module, found)];
            Marshal.Copy(data, bytes, 0, bytes.Length);
            return bytes;
        }

        public static IconResources Read(string path) {
            // LOAD_LIBRARY_AS_DATAFILE | LOAD_LIBRARY_AS_IMAGE_RESOURCE.
            IntPtr module = LoadLibraryExW(path, IntPtr.Zero, 0x2 | 0x20);
            if (module == IntPtr.Zero) throw new Win32Exception();
            IconResources read = new IconResources();
            try {
                // A name pointer is valid only inside the callback, so the
                // first group is read there. Nothing in it throws.
                NameProc names = delegate(IntPtr m, IntPtr t, IntPtr name, IntPtr p) {
                    read.Groups.Add(IsNumber(name) ? "#" + name.ToInt64() : "name:" + Marshal.PtrToStringUni(name));
                    if (read.Groups.Count == 1) {
                        LanguageProc languages = delegate(IntPtr m2, IntPtr t2, IntPtr n2, ushort language, IntPtr p2) {
                            read.Languages.Add(language);
                            return true;
                        };
                        EnumResourceLanguagesW(module, RtGroupIcon, name, languages, IntPtr.Zero);
                        GC.KeepAlive(languages);
                        read.Group = Copy(module, name, RtGroupIcon);
                    }
                    return true;
                };
                if (!EnumResourceNamesW(module, RtGroupIcon, names, IntPtr.Zero)) {
                    int error = Marshal.GetLastWin32Error();
                    // 1812, 1813: no resources at all, no icon group.
                    if (error != 1812 && error != 1813) throw new Win32Exception(error);
                }
                GC.KeepAlive(names);
                if (read.Group != null && read.Group.Length >= 6) {
                    int count = BitConverter.ToUInt16(read.Group, 4);
                    for (int i = 0; i < count && 6 + 14 * (i + 1) <= read.Group.Length; i++) {
                        int id = BitConverter.ToUInt16(read.Group, 6 + 14 * i + 12);
                        read.Icons[id] = Copy(module, (IntPtr)id, RtIcon);
                    }
                }
            } finally {
                FreeLibrary(module);
            }
            return read;
        }
    }
}
'@
    }
    return [GarimTest.IconResources]::Read($File)
}

# '' when $File carries the icon of the .ico file $Ico as the one icon group,
# number 1, in language 0x0409 alone, whose entries are the .ico's directory
# entries in order (their first 12 bytes) and whose icons are the .ico's
# images byte for byte; otherwise one sentence saying what differs. With
# -MainIconSizesOnly (Setup's own programs): the group the shell shows is
# the one named MAINICON, and its entries have the .ico's widths and heights
# in some order; other groups may exist. Inno Setup 6.7.1's Setup and
# uninstaller hold the groups MAINICON, Z_GROUPICON and Z_GROUPICON_DARK,
# and SetupIconFile replaces MAINICON's images with its own encoding.
function Get-IconProblem([string]$File, [string]$Ico, [switch]$MainIconSizesOnly) {
    $read = Read-IconResources $File
    $icoBytes = [IO.File]::ReadAllBytes($Ico)
    $count = [BitConverter]::ToUInt16($icoBytes, 4)
    $groups = $read.Groups -join ', '
    if ($read.Groups.Count -eq 0) { return 'no icon group' }
    if ($MainIconSizesOnly) {
        if ($read.Groups[0] -cne 'name:MAINICON') { return "the icon group the shell shows is $($read.Groups[0]), not name:MAINICON (groups: $groups)" }
    } elseif ($read.Groups.Count -ne 1 -or $read.Groups[0] -cne '#1') {
        return "$($read.Groups.Count) icon groups: $groups, not #1 alone"
    }
    $group = $read.Group
    if ($null -eq $group -or $group.Length -lt 6) { return 'the icon group cannot be read' }
    $groupCount = [BitConverter]::ToUInt16($group, 4)
    if ($groupCount -eq 0) { return 'the icon group has no entries' }
    if ($group.Length -lt 6 + 14 * $groupCount) { return "the icon group is $($group.Length) bytes for $groupCount entries" }
    if ($MainIconSizesOnly) {
        $want = @(0..($count - 1) | ForEach-Object { "$($icoBytes[6 + 16 * $_])x$($icoBytes[7 + 16 * $_])" } | Sort-Object) -join ' '
        $have = @(0..($groupCount - 1) | ForEach-Object { "$($group[6 + 14 * $_])x$($group[7 + 14 * $_])" } | Sort-Object) -join ' '
        if ($have -ne $want) { return "the icon group's sizes are '$have', the .ico's '$want'" }
        return ''
    }
    if ($read.Languages.Count -ne 1 -or $read.Languages[0] -ne 0x0409) { return "the icon group's languages are $($read.Languages -join ', '), not 1033 alone" }
    if ($groupCount -ne $count) { return "the icon group has $groupCount entries, the .ico $count" }
    for ($i = 0; $i -lt $count; $i++) {
        if ([Convert]::ToBase64String($group, 6 + 14 * $i, 12) -ne [Convert]::ToBase64String($icoBytes, 6 + 16 * $i, 12)) {
            return "the icon group's entry $i differs from the .ico's"
        }
        $id = [int][BitConverter]::ToUInt16($group, 6 + 14 * $i + 12)
        $icon = if ($read.Icons.ContainsKey($id)) { $read.Icons[$id] } else { $null }
        if ($null -eq $icon) { return "no icon $id for the group's entry $i" }
        $size = [int][BitConverter]::ToUInt32($icoBytes, 6 + 16 * $i + 8)
        $offset = [int][BitConverter]::ToUInt32($icoBytes, 6 + 16 * $i + 12)
        if ([Convert]::ToBase64String($icon) -ne [Convert]::ToBase64String($icoBytes, $offset, $size)) {
            return "icon $id differs from the .ico's image $i"
        }
    }
    return ''
}

# --- Tests ---

$script:Results = New-Object Collections.Generic.List[object]
# Runs one test; the machine is reset first unless -NoReset (the compile
# tests change nothing on the machine; the one that runs refused Setups
# checks that it holds no Garim before and after, and never resets it).
function Invoke-Test([string]$Name, [scriptblock]$Body, [switch]$NoReset) {
    Say "::group::$Name"
    $outcome = 'ok'
    $detail = ''
    try {
        if (-not $NoReset) { Reset-Machine }
        & $Body | ForEach-Object { Say "$_" }
    } catch {
        $outcome = 'FAIL'
        $detail = $_.Exception.Message
        Say "  $detail"
    }
    Say '::endgroup::'
    Say "$outcome $Name$(if ($detail) { " : $detail" })"
    $script:Results.Add([pscustomobject]@{ Name = $Name; Outcome = $outcome; Detail = $detail })
}

function Skip-Test([string]$Name, [string]$Why) {
    Say "::warning::$Name skipped: $Why"
    $script:Results.Add([pscustomobject]@{ Name = $Name; Outcome = 'skip'; Detail = $Why })
}

function Write-Summary {
    Say ''
    Say 'Summary:'
    foreach ($result in $script:Results) { Say "  $($result.Outcome.PadRight(4)) $($result.Name)" }
    $failed = @($script:Results | Where-Object { $_.Outcome -eq 'FAIL' }).Count
    Say "$($script:Results.Count) tests, $failed failed"
    return $failed
}

# --- Compile ---

# Compiles garim.iss with $Defines into $Out; returns (ExitCode, Output):
# ISCC's exit code and every line it wrote. Prints the last lines.
function Invoke-Compile([string[]]$Defines, [string]$Out, [string]$Name) {
    $iscc = Find-Iscc
    # ISCC writes its errors to standard error, which must not stop the script.
    $ErrorActionPreference = 'Continue'
    $output = @(& $iscc /Q @Defines "/O$Out" "/F$Name" $Iss 2>&1 | ForEach-Object { "$_" })
    $exit = $LASTEXITCODE
    $ErrorActionPreference = 'Stop'
    $output | Select-Object -Last 4 | ForEach-Object { Say "  iscc: $_" }
    return [pscustomobject]@{ ExitCode = $exit; Output = $output }
}

# A stage ISCC can compile garim.iss against without a build: under $Root
# (removed first), stage\Garim with an empty file wherever package.ps1 would
# copy a real one for $ForArch (by default -Arch), and messages.iss.inc
# generated from the fluent files and this machine's Inno Setup.
# Returns one object, (Stage, Messages); nothing else reaches the pipeline.
function New-StandInStage([string]$Root, [string]$ForArch = $Arch) {
    if (Test-Path -LiteralPath $Root) { Remove-Item -LiteralPath $Root -Recurse -Force }
    $stage = Join-Path $Root 'stage\Garim'
    $native = Get-NativeFilterName $ForArch
    foreach ($name in 'garim-app.exe', 'onnxruntime.dll', 'filters\garim-camera-x86.dll', "filters\$native",
        'licenses\LICENSE', 'licenses\SOURCE.txt') {
        $path = Join-Path $stage $name
        New-Item -ItemType Directory -Force -Path (Split-Path -Parent $path) | Out-Null
        [IO.File]::WriteAllText($path, '')
    }
    $messages = Join-Path $Root 'messages.iss.inc'
    & (Join-Path $Scripts 'installer_messages.ps1') -I18nDir (Join-Path $Repository 'i18n') `
        -InnoDir (Split-Path -Parent (Find-Iscc)) -Out $messages | Out-Null
    return [pscustomobject]@{ Stage = $stage; Messages = $messages }
}

# The text of the one message box a silent run with /SUPPRESSMSGBOXES
# answered, read from its log: Inno Setup logs a line ending "Defaulting to
# OK for suppressed message box (OK):" and the box's text on the next line,
# indented (Setup.MainFunc.pas L2653-2654, Setup.LoggingFunc.pas L146-162
# at tag is-6_7_1). The log is UTF-8 with a byte order mark
# (Setup.LoggingFunc.pas L136), read here with that encoding named rather
# than left to Get-Content's guess; ReadAllLines drops the mark.
function Get-SuppressedBoxText([string]$Log) {
    if (-not (Test-Path -LiteralPath $Log)) { throw "Setup wrote no log at $Log" }
    $lines = [IO.File]::ReadAllLines($Log, [Text.UTF8Encoding]::new($false))
    $at = @(for ($i = 0; $i -lt $lines.Count; $i++) { if ($lines[$i] -match 'Defaulting to OK for suppressed message box') { $i } })
    if ($at.Count -ne 1) { throw "$($at.Count) suppressed message boxes in $Log, not one" }
    if ($at[0] + 1 -ge $lines.Count) { throw "no line after the suppressed message box in $Log" }
    return $lines[$at[0] + 1].Trim()
}

# Setup's languages, read from the repository's i18n tree by the generator
# (Tag, Name, File, Messages), as one object.
function Get-SetupLanguages {
    $languages = Get-InstallerLanguages (Join-Path $Repository 'i18n')
    return , $languages
}

# Throws unless the box that $Run, which wrote $Log, answered is the
# sentence of $Language's fluent file (an entry of Get-SetupLanguages) for a
# Setup of $ForArch, as the generator reads it. Every message starts with
# the run's exit code, so a run that was not refused says how it ended.
function Assert-RefusalSentence($Run, [string]$Log, [string]$ForArch, $Language) {
    $expected = $Language.Messages["installer-needs-$ForArch"]
    try { $shown = Get-SuppressedBoxText $Log } catch { throw "exit $($Run.ExitCode): $($_.Exception.Message)" }
    if ($shown -cne $expected) {
        throw "exit $($Run.ExitCode): the $($Language.Name) box of the $ForArch Setup: expected '$expected', got '$shown'"
    }
}

# This machine's architecture, x64 or arm64. No script here has a helper
# for it. PROCESSOR_ARCHITECTURE names the shell's own process instead.
# Windows PowerShell 5.1 has OSArchitecture from .NET Framework 4.7.1. The
# CI legs run a shell of the machine's own architecture; what it reports
# under an emulated shell has not been checked.
function Get-MachineArch {
    $os = [Runtime.InteropServices.RuntimeInformation]::OSArchitecture
    if ($os -eq [Runtime.InteropServices.Architecture]::Arm64) { return 'arm64' }
    if ($os -eq [Runtime.InteropServices.Architecture]::X64) { return 'x64' }
    throw "this machine's architecture is $os, neither x64 nor arm64"
}

# Compiles the release Setup of $ForArch, the architecture this machine is
# not, from stand-in files (a refused Setup unpacks nothing), and runs it
# silently in each of Setup's languages. Inno Setup refuses it before any
# [Code] runs, with exit code 1 and the message garim.iss puts in place of
# WindowsVersionNotSupported (Setup.MainFunc.pas L3662-3673 at tag
# is-6_7_1); that text must be the fluent file's sentence, as the generator
# reads it. Setup asks for administrator rights before it checks the
# machine (L3486-3498), so a shell without them is refused here rather than
# left at a prompt. -Arch names the build, not the machine, so a machine
# of $ForArch is refused here as well as by the caller, which skips the
# test there: that Setup would install, not refuse. It
# never resets the machine: one with Garim installed is refused before
# anything runs, and the machine is checked again after the runs, whatever
# they did.
function Test-OtherArchitectureRefused([string]$ForArch) {
    $principal = New-Object Security.Principal.WindowsPrincipal([Security.Principal.WindowsIdentity]::GetCurrent())
    if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
        throw 'this needs an elevated shell: Setup asks for administrator rights before it refuses the machine'
    }
    $machine = Get-MachineArch
    if ($machine -eq $ForArch) { throw "this machine is ${machine}: its Setup would install, not refuse" }
    try { Assert-State Absent } catch {
        throw "the machine is not in the state this check needs (no Garim installed; it never resets a machine): $($_.Exception.Message)"
    }
    $root = Join-Path $OutDir "refused-$ForArch"
    $standIn = New-StandInStage $root -ForArch $ForArch
    $defines = Get-IsccDefines '0.0.0' $ForArch $standIn.Stage 14 44 $standIn.Messages $false
    $out = Join-Path $root 'out'
    $exit = (Invoke-Compile $defines $out 'refused').ExitCode
    if ($exit -ne 0) { throw "ISCC exit $exit compiling the $ForArch Setup" }
    $setup = Join-Path $out 'refused.exe'
    # A throw inside finally would replace the runs' own error, so it is
    # kept and joined to a failed check of the machine.
    $failure = $null
    try {
        foreach ($language in (Get-SetupLanguages)) {
            $log = New-LogPath "refused-$ForArch-$($language.Name)"
            # This script's own log path, left by an earlier run into the same
            # -OutDir: the sentence must come from this run.
            if (Test-Path -LiteralPath $log) { Remove-Item -LiteralPath $log }
            $run = Invoke-Setup $setup -NoLog -Extra @("/LOG=`"$log`"", "/LANG=$($language.Name)")
            # The box first: its failure carries the exit code and what the
            # log holds in the box's place.
            Assert-RefusalSentence $run $log $ForArch $language
            Assert-ExitCode 1 $run
        }
    } catch { $failure = $_.Exception.Message }
    try { Assert-State Absent } catch {
        if ($null -ne $failure) { throw "$failure; and after the runs: $($_.Exception.Message)" }
        throw
    }
    if ($null -ne $failure) { throw $failure }
}

function Invoke-CompileTests {
    $root = Join-Path $OutDir 'compile'
    $standIn = New-StandInStage $root
    $release = Get-IsccDefines '0.0.0' $Arch $standIn.Stage 14 44 $standIn.Messages $false
    $out = Join-Path $root 'out'

    Invoke-Test 'the_installer_script_compiles' -NoReset {
        $exit = (Invoke-Compile $release $out 'compiled').ExitCode
        if ($exit -ne 0) { throw "ISCC exit $exit" }
    }
    # The code inside #ifdef TestHooks, which a release build leaves out.
    Invoke-Test 'the_test_build_compiles' -NoReset {
        $test = Get-IsccDefines '0.0.0-test' $Arch $standIn.Stage 14 44 $standIn.Messages $true
        $exit = (Invoke-Compile $test $out 'compiled-test').ExitCode
        if ($exit -ne 0) { throw "ISCC exit $exit" }
    }
    # The one test that reads this machine's own Inno Setup files: each
    # language's ErrorRegSvr32Failed line is the installed file's text, a
    # blank line (%n%n) and Garim's sentence. The installed text is read here
    # by a reader of its own, not the generator's.
    Invoke-Test 'the_generated_registration_lines_are_innos_text_then_garims' -NoReset {
        $inno = Split-Path -Parent (Find-Iscc)
        $include = [IO.File]::ReadAllLines($standIn.Messages, [Text.UTF8Encoding]::new($false))
        foreach ($language in (Get-SetupLanguages)) {
            $file = Join-Path $inno $language.File
            $own = @([IO.File]::ReadAllLines($file, [Text.UTF8Encoding]::new($false)) |
                    Where-Object { $_.StartsWith('ErrorRegSvr32Failed=', [StringComparison]::Ordinal) })
            if ($own.Count -ne 1) { throw "$($own.Count) lines ErrorRegSvr32Failed= in $file, not one" }
            $text = $own[0].Substring('ErrorRegSvr32Failed='.Length)
            if ($text -eq '') { throw "ErrorRegSvr32Failed= in $file has no text" }
            $expected = "$($language.Name).ErrorRegSvr32Failed=$text%n%n$($language.Messages['installer-registration-failed'])"
            $found = @($include | Where-Object { $_ -ceq $expected })
            if ($found.Count -ne 1) { throw "the include holds '$expected' $($found.Count) times, not once" }
        }
    }
    $spoiled = [ordered]@{
        'a_missing_runtime_major_fails_to_compile'     = @($release | Where-Object { $_ -notlike '/DRuntimeMinMajor=*' })
        'an_empty_runtime_major_fails_to_compile'      = @($release | ForEach-Object { if ($_ -like '/DRuntimeMinMajor=*') { '/DRuntimeMinMajor=' } else { $_ } })
        'a_non_numeric_runtime_major_fails_to_compile' = @($release | ForEach-Object { if ($_ -like '/DRuntimeMinMajor=*') { '/DRuntimeMinMajor=abc' } else { $_ } })
        'a_missing_runtime_minor_fails_to_compile'     = @($release | Where-Object { $_ -notlike '/DRuntimeMinMinor=*' })
        'an_empty_runtime_minor_fails_to_compile'      = @($release | ForEach-Object { if ($_ -like '/DRuntimeMinMinor=*') { '/DRuntimeMinMinor=' } else { $_ } })
        'a_non_numeric_runtime_minor_fails_to_compile' = @($release | ForEach-Object { if ($_ -like '/DRuntimeMinMinor=*') { '/DRuntimeMinMinor=abc' } else { $_ } })
        'test_hooks_with_a_release_version_fail_to_compile' = @($release + '/DTestHooks=1')
    }
    foreach ($name in $spoiled.Keys) {
        $defines = $spoiled[$name]
        Invoke-Test $name -NoReset {
            $exit = (Invoke-Compile $defines $out 'spoiled').ExitCode
            if ($exit -ne 2) { throw "expected ISCC exit 2 (a compile error), got $exit" }
        }
    }
    # garim.iss holds Garim Camera's class id and deletes registry keys named
    # by it: a build given one, in any form, is refused by the script's own
    # #error.
    $given = [ordered]@{
        'a_build_given_an_empty_class_id_is_refused'    = '/DClsid='
        'a_build_given_a_valueless_class_id_is_refused' = '/DClsid'
        'a_build_given_a_short_class_id_is_refused'     = '/DClsid={1234}'
        'a_build_given_the_real_class_id_is_refused'    = "/DClsid=$Clsid"
    }
    foreach ($name in $given.Keys) {
        $defines = @($release + $given[$name])
        Invoke-Test $name -NoReset {
            $compile = Invoke-Compile $defines $out 'given-class-id'
            if ($compile.ExitCode -ne 2) { throw "expected ISCC exit 2 (a compile error), got $($compile.ExitCode)" }
            if (@($compile.Output | Where-Object { $_.Contains('Clsid is not a parameter') }).Count -eq 0) {
                throw "ISCC's output has no line with 'Clsid is not a parameter'"
            }
        }
    }
    $other = if ($Arch -eq 'x64') { 'arm64' } else { 'x64' }
    $machine = Get-MachineArch
    if ($machine -eq $other) {
        Skip-Test 'the_other_architectures_setup_is_refused_with_garims_sentence' `
            "this machine is ${machine}: the $other Setup would install here, not refuse"
    } else {
        Invoke-Test 'the_other_architectures_setup_is_refused_with_garims_sentence' -NoReset {
            Test-OtherArchitectureRefused $other
        }
    }
}

# --- Setup's rule for Microsoft's runtime package ---
#
# A test build of Setup with the VerifyOnly value set copies the file it
# names into a run directory through the same code the runtime page's
# button uses, applies the same rule there, logs the outcome, removes the
# run directory and ends without installing or starting anything
# (installer\garim.iss, VerifyOnly). The full run's rows and the
# RuntimeRule mode both run it through these functions.

function Assert-LogLacks([string]$Log, [string]$Text) {
    if (Select-String -LiteralPath $Log -SimpleMatch -Pattern $Text -Quiet) { throw "'$Text' is in $Log" }
}

# The names of the run directories in Program Files.
function Get-RunDirNames {
    $names = @(Get-ChildItem -LiteralPath (Split-Path -Parent $InstallDir) -Directory -Force |
            Where-Object { $_.Name -match '^Garim Setup [0-9A-Fa-f]{16}$' } | ForEach-Object { $_.Name })
    return , $names
}

# Runs the test build $Setup with VerifyOnly set to $File (and the other
# GarimTest values in $Values) and returns (Run, Lines): the runtime lines
# of its log, printed. The run must have written a log, removed its run
# directory, started nothing, downloaded nothing and installed nothing.
# Callers pass $Setup by name and $File first: a Setup bound by position
# could be the file under test, which would then be started. A missing
# $Setup throws rather than being Mandatory, which would prompt and hang a
# session that is not non-interactive.
function Invoke-VerifyOnly([string]$File, [hashtable]$Values = @{},
    [string]$Setup = $(throw 'Invoke-VerifyOnly: -Setup is required')) {
    Set-Value '64' 'SOFTWARE\GarimTest' 'VerifyOnly' $File 'String'
    foreach ($name in $Values.Keys) {
        $kind = if ($Values[$name] -is [string]) { 'String' } else { 'DWord' }
        Set-Value '64' 'SOFTWARE\GarimTest' $name $Values[$name] $kind
    }
    $before = Get-RunDirNames
    $run = Invoke-Setup $Setup
    # A Setup that refuses this machine (its architecture or its Windows)
    # still writes its log: exit 1 and the refusal's sentence after
    # "Defaulting to OK for suppressed message box".
    if (-not (Test-Path -LiteralPath $run.Log)) { throw "Setup wrote no log, exit $($run.ExitCode)" }
    $after = Get-RunDirNames
    $left = @($after | Where-Object { $before -notcontains $_ })
    if ($left.Count -gt 0) { throw "a run directory was left: $($left -join ', ')" }
    $messages = Get-LogMessages $run.Log
    $lines = @($messages | Where-Object { $_ -match '^garim-(runtime-|test-(run-dir|outcome))' })
    foreach ($line in $lines) { Say "  $line" }
    foreach ($line in $lines) {
        if ($line -match '^garim-test-run-dir-path: (.+)$' -and (Test-Path -LiteralPath $Matches[1])) {
            throw "the run directory is still there: $($Matches[1])"
        }
    }
    if (@($lines | Where-Object { $_ -match '^garim-runtime-(install|download)' }).Count -gt 0) { throw 'a VerifyOnly run downloaded or started something' }
    Assert-LogLacks $run.Log 'Downloading temporary file'
    Assert-State Absent
    return [pscustomobject]@{ Run = $run; Lines = $lines }
}

function Assert-RuntimeLine($Result, [string]$Pattern) {
    if (@($Result.Lines | Where-Object { $_ -match $Pattern }).Count -eq 0) {
        throw "no line matching '$Pattern' (found: $($Result.Lines -join ' | '))"
    }
}

function Get-SignerName([string]$File) {
    $signature = Get-AuthenticodeSignature -LiteralPath $File
    if (-not $signature.SignerCertificate) { return '' }
    return $signature.SignerCertificate.GetNameInfo([Security.Cryptography.X509Certificates.X509NameType]::SimpleName, $false)
}

# Applies Setup's rule for Microsoft's package to $Package with a test
# Setup compiled from stand-in files under $WorkDir, twice: as Setup
# would (the rule must accept it) and with another signer's name expected
# (the rule must refuse it by name, which shows the name comparison at
# work on this very file). Throws with what was read when either fails.
# $RuntimeMin (Major, Minor) is the runtime minimum compiled in. Writes
# nothing to the pipeline; prints what it read.
#
# It never resets the machine: on a machine with Garim installed it refuses
# before changing anything, where a reset would uninstall that Garim.
function Test-RuntimePackage([string]$Package, [string]$WorkDir, $RuntimeMin) {
    if (-not (Test-Path -LiteralPath $Package -PathType Leaf)) { throw "no such file: $Package" }
    $principal = New-Object Security.Principal.WindowsPrincipal([Security.Principal.WindowsIdentity]::GetCurrent())
    if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
        throw 'this needs an elevated shell: Setup writes HKLM and runs as an administrator'
    }
    try { Assert-State Absent } catch {
        throw "the machine is not in the state this check needs (no Garim installed; it never resets a machine): $($_.Exception.Message)"
    }
    try {
        # A value left by an interrupted run would be read as a hook.
        Remove-Key '64' 'SOFTWARE\GarimTest'
        $standIn = New-StandInStage $WorkDir
        $defines = Get-IsccDefines '0.0.0-test' $Arch $standIn.Stage $RuntimeMin.Major $RuntimeMin.Minor $standIn.Messages $true
        $out = Join-Path $WorkDir 'out'
        $exit = (Invoke-Compile $defines $out 'runtime-rule-setup').ExitCode
        if ($exit -ne 0) { throw "ISCC exit $exit compiling the test Setup" }
        $setup = Join-Path $out 'runtime-rule-setup.exe'
        Say "test Setup $setup, runtime minimum $($RuntimeMin.Major).$($RuntimeMin.Minor)"

        $item = Get-Item -LiteralPath $Package
        $hash = (Get-FileHash -LiteralPath $Package -Algorithm SHA256).Hash
        Say "package $Package"
        Say "  signer: $(Get-SignerName $Package)"
        Say "  file version: $($item.VersionInfo.FileVersion); product name: $($item.VersionInfo.ProductName)"
        Say "  size: $($item.Length) bytes; SHA-256: $hash"

        Say 'the rule, as Setup applies it:'
        $accept = Invoke-VerifyOnly $Package -Setup $setup
        if (@($accept.Lines | Where-Object { $_ -match '^garim-runtime-' }).Count -eq 0) {
            throw ("Setup logged no garim-runtime- line in $($accept.Run.Log): did it refuse to start because this machine " +
                "is not -Arch $Arch (ArchitecturesAllowed)?")
        }
        Assert-RuntimeLine $accept '^garim-runtime-copy: ok$'
        Assert-RuntimeLine $accept '^garim-runtime-signature: ok$'
        Assert-RuntimeLine $accept '^garim-runtime-identity: ok$'

        Remove-Key '64' 'SOFTWARE\GarimTest'
        Say "the rule, with another signer's name expected:"
        $control = Invoke-VerifyOnly $Package @{ ExpectedSigner = 'Not Microsoft' } -Setup $setup
        Assert-RuntimeLine $control '^garim-runtime-signature: not-microsoft \(the signer is not Microsoft Corporation\)$'
    } finally {
        Remove-Key '64' 'SOFTWARE\GarimTest'
    }
}

# The runtime minimum the RuntimeRule mode compiles in: onnxruntime.dll's
# when ONNX Runtime is given, as the shipped Setup has it, else the floor
# this script trusts. The difference matters only if ONNX Runtime were
# built with a toolset newer than the package Microsoft serves: the shipped
# Setup would then refuse Microsoft's own download, and only a run with the
# real minimum sees it.
function Get-RuleRuntimeMin {
    if ($OnnxRuntime) {
        $fromDll = Get-RequiredRuntime
        Say "runtime minimum: $($fromDll.Major).$($fromDll.Minor) (onnxruntime.dll in $OnnxRuntime)"
        return $fromDll
    }
    Say "runtime minimum: $($TrustedRuntimeFloor.Major).$($TrustedRuntimeFloor.Minor) (no ONNX Runtime given: not the shipped Setup's minimum)"
    return [pscustomobject]$TrustedRuntimeFloor
}

# --- The full run ---

# The value of one directive in garim.iss's [Setup], trimmed: the line of
# that section beginning "<Name>=".
function Get-SetupDirective([string]$Name) {
    $inSetup = $false
    foreach ($line in (Read-TextLines $Iss)) {
        if ($line -match '^\[') { $inSetup = $line.Trim() -eq '[Setup]'; continue }
        if ($inSetup -and $line.StartsWith("$Name=")) { return $line.Substring($Name.Length + 1).Trim() }
    }
    throw "no $Name= in [Setup] of garim.iss"
}

function Get-NativeTree([string]$ForArch) { if ($ForArch -eq 'arm64') { return 'arm64ec' } return 'x64' }

# The filters package.ps1 takes, gathered into one directory.
function New-FiltersDir([string]$ForArch) {
    $dir = Join-Path $OutDir "filters-$ForArch"
    if (Test-Path -LiteralPath $dir) { Remove-Item -LiteralPath $dir -Recurse -Force }
    New-Item -ItemType Directory -Path $dir | Out-Null
    $native = Get-NativeFilterName $ForArch
    Copy-Item -LiteralPath (Join-Path $FiltersBuild 'x86\Release\garim-camera-x86.dll') -Destination $dir
    Copy-Item -LiteralPath (Join-Path $FiltersBuild "$(Get-NativeTree $ForArch)\Release\$native") -Destination $dir
    return $dir
}

# Builds one variant into <OutDir>\<Name>; returns its setup program, file
# list and installed version.
function New-Variant([string]$Name, [string]$ForArch, [string]$Version, [switch]$TestHooks, [string]$ReplaceNative = '',
    [string]$WithHost = '') {
    $dir = Join-Path $OutDir $Name
    if (Test-Path -LiteralPath $dir) { Remove-Item -LiteralPath $dir -Recurse -Force }
    $hostFile = if ($WithHost) { $WithHost } else { $HostExe }
    $arguments = @{ Arch = $ForArch; Version = $Version; HostExe = $hostFile; OnnxRuntime = $OnnxRuntime
        Filters = (New-FiltersDir $ForArch); OutDir = $dir; SourceUrl = $SourceUrl }
    if ($TestHooks) { $arguments.TestHooks = $true }
    if ($ReplaceNative) { $arguments.ReplaceNative = $ReplaceNative }
    & $Package @arguments | ForEach-Object { Say "  package: $_" }
    $setup = @(Get-ChildItem -LiteralPath $dir -Filter '*.exe')[0].FullName
    $list = @(Get-ChildItem -LiteralPath $dir -Filter '*.files.txt')[0].FullName
    $installed = if ($TestHooks) { "$Version-test" } else { $Version }
    return [pscustomobject]@{ Setup = $setup; FileList = $list; Version = $installed }
}

function Set-RuntimePrefix([string]$Prefix) { Set-Value '64' 'SOFTWARE\GarimTest' 'RuntimeKeyPrefix' $Prefix 'String' }

# Makes a test build name Garim Camera's keys by the text {1234} instead of
# the class id (installer\garim.iss, CameraClassId). The build takes only a
# text that is no class id and removes nothing by it; the tests set no
# other.
function Set-StandInClassId { Set-Value '64' 'SOFTWARE\GarimTest' 'ClassIdIs' '{1234}' 'String' }

$TestRuntimePrefix = 'SOFTWARE\GarimTest\Runtimes'
function Set-TestRuntime([string]$View, [string]$Name, $Major, $Minor, [string]$Kind = 'DWord') {
    if ($null -ne $Major) { Set-Value $View "$TestRuntimePrefix\$Name" 'Major' $Major $Kind }
    if ($null -ne $Minor) { Set-Value $View "$TestRuntimePrefix\$Name" 'Minor' $Minor $Kind }
}

# The runtime the variants require: onnxruntime.dll's linker version.
function Get-RequiredRuntime { return Get-RuntimeMin (Join-Path $OnnxRuntime 'onnxruntime.dll') }

function Get-TempLogNames([string]$Pattern) {
    return , @(Get-ChildItem -LiteralPath ([IO.Path]::GetTempPath()) -Filter $Pattern -File -ErrorAction SilentlyContinue |
            ForEach-Object { $_.Name })
}

# The names of $Pattern in the temporary directory that are not in $Before.
# The list is assigned before it is filtered: piped straight from the call
# above it would arrive as one object, the whole array.
function Get-NewTempLogNames([string]$Pattern, [string[]]$Before) {
    $now = Get-TempLogNames $Pattern
    return , @($now | Where-Object { $Before -notcontains $_ })
}

function Invoke-FullRun {
    if (-not $SourceUrl) { throw '-SourceUrl is required for the full run' }
    if (-not $HostExe) { $script:HostExe = Join-Path $Repository 'target\release\garim-app.exe' }
    if (-not $OnnxRuntime) { $script:OnnxRuntime = $env:GARIM_INSTALLER_ORT_DIR }
    if (-not $OnnxRuntime) { throw '-OnnxRuntime or GARIM_INSTALLER_ORT_DIR is required for the full run' }
    if (-not $FiltersBuild) { $script:FiltersBuild = Join-Path $WindowsDir 'build' }
    if (-not $TestHost) { $script:TestHost = Join-Path $Repository 'target\debug\examples\section_host.exe' }

    $version = Get-WorkspaceVersion (Join-Path $Repository 'Cargo.toml')
    $required = Get-RequiredRuntime
    Say "workspace version $version; required runtime $($required.Major).$($required.Minor)"
    $other = if ($Arch -eq 'arm64') { 'x64' } else { 'arm64' }
    $nativeTree = if ($Arch -eq 'arm64') { 'arm64' } else { 'x64' }
    $textFile = Join-Path $OutDir 'not-a-dll.txt'
    [IO.File]::WriteAllText($textFile, 'This is not a DLL.')
    $stub = Join-Path $FiltersBuild "$nativeTree\Release\registers_nothing.dll"
    # The holders (CMakeLists.txt): the native ones of this machine's tree
    # and the x86 one; the one without a version resource stands in for the
    # host, so that it runs as {app}\garim-app.exe.
    $nativeHolder = Join-Path $FiltersBuild "$nativeTree\Release\garim-test-holder.exe"
    $blankHolder = Join-Path $FiltersBuild "$nativeTree\Release\garim-test-holder-blank.exe"
    $bareHolder = Join-Path $FiltersBuild "$nativeTree\Release\garim-test-holder-bare.exe"
    # The update stand-in (CMakeLists.txt), staged as the host.
    $updateStandIn = Join-Path $FiltersBuild "$nativeTree\Release\garim-update-stand-in.exe"
    $x86Holder = Join-Path $FiltersBuild 'x86\Release\garim-test-holder.exe'
    $nativeFilter = Join-Path $InstallDir "filters\$(Get-NativeFilterName $Arch)"
    $x86Filter = Join-Path $InstallDir 'filters\garim-camera-x86.dll'
    $installedHost = Join-Path $InstallDir 'garim-app.exe'
    $ownSession = [uint32](Get-Process -Id $PID).SessionId

    Say '::group::build the variants'
    $release = New-Variant 'release' $Arch $version
    # The release Setup's SHA-256 as built, before any test runs or touches
    # it: the release workflow's hash step (release.yml, setup_hash) compares
    # the Setup it uploads with this, so its bytes cannot change between the
    # build and the upload unseen. 64 lower-case hex bytes, no line end, no
    # BOM, beside release\ and not in it (that directory is uploaded).
    [IO.File]::WriteAllText((Join-Path $OutDir 'release-built.sha256'), (Get-FileHash -LiteralPath $release.Setup -Algorithm SHA256).Hash.ToLowerInvariant(), (New-Object Text.UTF8Encoding $false))
    $test = New-Variant 'test' $Arch $version -TestHooks
    $holderHost = New-Variant 'test-holder-host' $Arch $version -TestHooks -WithHost $bareHolder
    $lower = New-Variant 'test-lower' $Arch '0.9.0' -TestHooks
    $higher = New-Variant 'test-higher' $Arch '0.10.0' -TestHooks
    $failing = New-Variant 'test-failing-registration' $Arch $version -TestHooks -ReplaceNative $textFile
    $silent = New-Variant 'test-registers-nothing' $Arch $version -TestHooks -ReplaceNative $stub
    $otherNative = Join-Path $FiltersBuild "$(Get-NativeTree $other)\Release\$(Get-NativeFilterName $other)"
    $cross = if (Test-Path -LiteralPath $otherNative) { New-Variant 'cross' $other $version } else { $null }
    $standInLow = New-Variant 'test-stand-in-low' $Arch '0.9.0' -TestHooks -WithHost $updateStandIn
    $standInHigh = New-Variant 'test-stand-in-high' $Arch '0.10.0' -TestHooks -WithHost $updateStandIn
    $standInUnregistrable = New-Variant 'test-stand-in-high-unregistrable' $Arch '0.10.0' -TestHooks -WithHost $updateStandIn `
        -ReplaceNative $textFile
    Say '::endgroup::'

    Invoke-Test 'a_silent_install_is_installed' {
        Assert-ExitCode 0 (Invoke-Setup $release.Setup)
        Assert-State Installed $release.Version $release.FileList
    }

    Invoke-Test 'the_installed_host_carries_the_app_icon' {
        Assert-ExitCode 0 (Invoke-Setup $release.Setup)
        $ico = Join-Path $Repository 'assets\icon\garim.ico'
        $hostFile = Join-Path $InstallDir 'garim-app.exe'
        $problem = Get-IconProblem $hostFile $ico
        if ($problem) { throw "garim-app.exe: $problem" }
        'ok: the installed garim-app.exe carries the app icon as group 1'
        # The check can fail: a file without an icon is told apart.
        $problem = Get-IconProblem (Join-Path $InstallDir 'onnxruntime.dll') $ico
        if ($problem -ne 'no icon group') { throw "onnxruntime.dll: '$problem', not 'no icon group'" }
        'ok: the control onnxruntime.dll has no icon group'
        # garim-vcam's example, built by the installer job: a Rust program
        # this repository builds for Windows without the icon.
        $problem = Get-IconProblem $TestHost $ico
        if ($problem -ne 'no icon group') { throw "section_host.exe: '$problem', not 'no icon group'" }
        'ok: section_host.exe has no icon group'
        foreach ($file in $release.Setup, (Join-Path $InstallDir 'unins000.exe')) {
            $problem = Get-IconProblem $file $ico -MainIconSizesOnly
            if ($problem) { throw "$(Split-Path -Leaf $file): $problem" }
            "ok: $(Split-Path -Leaf $file) shows MAINICON with the app icon's sizes"
        }
        $base = Open-View '64'
        try {
            $key = $base.OpenSubKey($UninstallKey)
            if (-not $key) { throw "no uninstall key $UninstallKey" }
            try { $icon = [string]$key.GetValue('DisplayIcon') } finally { $key.Dispose() }
        } finally { $base.Dispose() }
        if ($icon -ne $hostFile) { throw "DisplayIcon is '$icon', not '$hostFile'" }
        "ok: DisplayIcon is $hostFile"
    }

    Invoke-Test 'the_installed_host_states_what_it_is' {
        Assert-ExitCode 0 (Invoke-Setup $release.Setup)
        $workspace = Get-WorkspaceVersion (Join-Path $Repository 'Cargo.toml')
        # The sign is built from its code point: this file is ASCII.
        $copyright = 'Copyright ' + [char]0x00A9 + ' 2026 Netwalk Studio. GPL-3.0-or-later.'
        # The build script writes the strings at their own length (no
        # placeholder to fill, unlike Setup's), so they are compared as
        # they are.
        $info = [Diagnostics.FileVersionInfo]::GetVersionInfo($installedHost)
        $expected = [ordered]@{
            CompanyName = 'Netwalk Studio'; FileDescription = 'Garim'; ProductName = 'Garim'; InternalName = 'garim-app'
            OriginalFilename = 'garim-app.exe'; LegalCopyright = $copyright; FileVersion = $workspace; ProductVersion = $workspace
        }
        foreach ($name in $expected.Keys) {
            $value = [string]$info.$name
            if ($value -cne $expected[$name]) { throw "garim-app.exe's $name is '$value', not '$($expected[$name])'" }
            "ok: garim-app.exe's $name is $value"
        }
        $file = @($info.FileMajorPart, $info.FileMinorPart, $info.FileBuildPart, $info.FilePrivatePart) -join '.'
        if ($file -cne "$workspace.0") { throw "garim-app.exe's file version is $file, not $workspace.0" }
        "ok: garim-app.exe's file version is $file"
        $product = @($info.ProductMajorPart, $info.ProductMinorPart, $info.ProductBuildPart, $info.ProductPrivatePart) -join '.'
        if ($product -cne "$workspace.0") { throw "garim-app.exe's product version is $product, not $workspace.0" }
        "ok: garim-app.exe's product version is $product"
    }

    # The release variant only: test-registers-nothing installs a stand-in
    # for the native filter, which states nothing.
    Invoke-Test 'the_installed_filters_state_what_they_are' {
        Assert-ExitCode 0 (Invoke-Setup $release.Setup)
        $workspace = Get-WorkspaceVersion (Join-Path $Repository 'Cargo.toml')
        # The sign is built from its code point: this file is ASCII.
        $copyright = 'Copyright ' + [char]0x00A9 + ' 2026 Netwalk Studio. GPL-3.0-or-later.'
        foreach ($filter in $x86Filter, $nativeFilter) {
            $leaf = Split-Path -Leaf $filter
            $info = [Diagnostics.FileVersionInfo]::GetVersionInfo($filter)
            $expected = [ordered]@{
                CompanyName = 'Netwalk Studio'; FileDescription = 'Garim Camera'; ProductName = 'Garim'
                InternalName = [IO.Path]::GetFileNameWithoutExtension($leaf); OriginalFilename = $leaf
                LegalCopyright = $copyright; FileVersion = $workspace; ProductVersion = $workspace
            }
            foreach ($name in $expected.Keys) {
                $value = [string]$info.$name
                if ($value -cne $expected[$name]) { throw "${leaf}'s $name is '$value', not '$($expected[$name])'" }
                "ok: ${leaf}'s $name is $value"
            }
            $file = @($info.FileMajorPart, $info.FileMinorPart, $info.FileBuildPart, $info.FilePrivatePart) -join '.'
            if ($file -cne "$workspace.0") { throw "${leaf}'s file version is $file, not $workspace.0" }
            $product = @($info.ProductMajorPart, $info.ProductMinorPart, $info.ProductBuildPart, $info.ProductPrivatePart) -join '.'
            if ($product -cne "$workspace.0") { throw "${leaf}'s product version is $product, not $workspace.0" }
            "ok: ${leaf}'s file and product versions are $file"
        }
    }

    Invoke-Test 'setup_and_the_uninstall_entry_name_the_publisher' {
        Assert-ExitCode 0 (Invoke-Setup $release.Setup)
        # The sign is built from its code point: this file is ASCII.
        $copyright = 'Copyright ' + [char]0x00A9 + ' 2026 Netwalk Studio. GPL-3.0-or-later.'
        # Inno Setup 6.7.1's Setup recreates the key at every install, with
        # Publisher and URLInfoAbout from AppPublisher and AppPublisherURL;
        # HelpLink and URLUpdateInfo are written only when their directives
        # are set.
        $base = Open-View '64'
        try {
            $key = $base.OpenSubKey($UninstallKey)
            if (-not $key) { throw "no uninstall key $UninstallKey" }
            try {
                $values = @{}
                foreach ($name in 'Publisher', 'URLInfoAbout', 'HelpLink', 'URLUpdateInfo') { $values[$name] = $key.GetValue($name) }
            } finally { $key.Dispose() }
        } finally { $base.Dispose() }
        if ($values['Publisher'] -cne 'Netwalk Studio') { throw "Publisher is '$($values['Publisher'])'" }
        'ok: Publisher is Netwalk Studio'
        # The address is read from the script under test, so that this file
        # holds none (the_gating_tests_fetch_nothing_from_the_internet);
        # setup_names_its_publisher_and_copyright_holder holds its value.
        $address = Get-SetupDirective 'AppPublisherURL'
        if ($values['URLInfoAbout'] -cne $address) { throw "URLInfoAbout is '$($values['URLInfoAbout'])', not '$address'" }
        "ok: URLInfoAbout is $address, garim.iss's AppPublisherURL"
        foreach ($name in 'HelpLink', 'URLUpdateInfo') {
            if ($null -ne $values[$name]) { throw "$name is set: '$($values[$name])'" }
            "ok: no $name"
        }
        # Setup's version resource: the text FileVersion is the directive's
        # own value, x.y.z.0. Inno Setup 6.7.1's compiler writes each string
        # over a placeholder of fixed length, a run of spaces, in its
        # pre-built Setup and uninstaller: a shorter value keeps the rest of
        # the spaces, and a longer one would be cut to the placeholder's
        # length. So the strings are compared with trailing spaces ignored
        # (TrimEnd(' ') only), which still finds a value that was cut.
        $setupInfo = [Diagnostics.FileVersionInfo]::GetVersionInfo($release.Setup)
        $company = "$($setupInfo.CompanyName)".TrimEnd(' ')
        if ($company -cne 'Netwalk Studio') { throw "Setup's CompanyName is '$company'" }
        "ok: Setup's CompanyName is Netwalk Studio"
        $legal = "$($setupInfo.LegalCopyright)".TrimEnd(' ')
        if ($legal -cne $copyright) { throw "Setup's LegalCopyright is '$legal'" }
        "ok: Setup's LegalCopyright is the copyright line"
        $fileVersion = "$($setupInfo.FileVersion)".TrimEnd(' ')
        if ($fileVersion -cne "$($release.Version).0") { throw "Setup's FileVersion is '$fileVersion', not '$($release.Version).0'" }
        "ok: Setup's FileVersion is $($release.Version).0"
        # The uninstaller is given no file version; its binary product
        # version is x.y.z.0, while its text ProductVersion is x.y.z.
        $uninstaller = [Diagnostics.FileVersionInfo]::GetVersionInfo((Join-Path $InstallDir 'unins000.exe'))
        $company = "$($uninstaller.CompanyName)".TrimEnd(' ')
        if ($company -cne 'Netwalk Studio') { throw "unins000.exe's CompanyName is '$company'" }
        "ok: unins000.exe's CompanyName is Netwalk Studio"
        $legal = "$($uninstaller.LegalCopyright)".TrimEnd(' ')
        if ($legal -cne $copyright) { throw "unins000.exe's LegalCopyright is '$legal'" }
        "ok: unins000.exe's LegalCopyright is the copyright line"
        $parts = @($uninstaller.ProductMajorPart, $uninstaller.ProductMinorPart, $uninstaller.ProductBuildPart, $uninstaller.ProductPrivatePart) -join '.'
        if ($parts -cne "$($release.Version).0") { throw "unins000.exe's product version is $parts, not $($release.Version).0" }
        "ok: unins000.exe's product version is $parts"
    }

    Invoke-Test 'the_installed_filter_serves_each_reader' {
        Assert-ExitCode 0 (Invoke-Setup $release.Setup)
        $readers = @('x86', 'x64')
        if ($Arch -eq 'arm64') { $readers += 'arm64' }
        foreach ($reader in $readers) {
            $probe = Join-Path $FiltersBuild "$reader\Release\garim-camera-probe.exe"
            $exit = Wait-Process2 $probe @('--placeholder', '--report-timing') $ProbeLimit "probe ($reader)"
            if ($exit -ne 0) { throw "probe ($reader) with no host: exit $exit" }
        }
        $previous = $ErrorActionPreference
        $ErrorActionPreference = 'Continue'
        $lines = @(& $TestHost 1 2>&1 | ForEach-Object { "$_" })
        $exit = $LASTEXITCODE
        $ErrorActionPreference = $previous
        $lines | ForEach-Object { Say "  $_" }
        if ($exit -ne 0 -or $lines -notcontains 'section_host: session=Owner') { throw "section_host: exit $exit, no session=Owner" }
    }

    $aclCases = [ordered]@{
        'a_directory_with_its_own_allow_entry_is_refused' = @('', @('/grant', '*S-1-5-32-545:(OI)(CI)M'))
        'a_directory_owned_by_users_is_refused'           = @('', @('/setowner', '*S-1-5-32-545'))
        'a_protected_directory_is_refused'                = @('', @('/inheritance:d'))
        'a_filters_directory_with_its_own_allow_entry_is_refused' = @('filters', @('/grant', '*S-1-5-32-545:(OI)(CI)M'))
        'a_filters_directory_owned_by_users_is_refused'   = @('filters', @('/setowner', '*S-1-5-32-545'))
        'a_protected_filters_directory_is_refused'        = @('filters', @('/inheritance:d'))
        'a_models_directory_with_its_own_allow_entry_is_refused' = @('models', @('/grant', '*S-1-5-32-545:(OI)(CI)M'))
        # A directory no stage holds: the walk covers what is there, not a list.
        'a_directory_setup_does_not_use_is_checked'       = @('extra', @('/grant', '*S-1-5-32-545:(OI)(CI)M'))
    }
    foreach ($name in $aclCases.Keys) {
        $case = $aclCases[$name]
        Invoke-Test $name {
            New-Item -ItemType Directory -Path (Join-Path $InstallDir 'filters') -Force | Out-Null
            New-Item -ItemType Directory -Path (Join-Path $InstallDir 'models') -Force | Out-Null
            if ($case[0]) { New-Item -ItemType Directory -Path (Join-Path $InstallDir $case[0]) -Force | Out-Null }
            $target = if ($case[0]) { Join-Path $InstallDir $case[0] } else { $InstallDir }
            & icacls.exe $target @($case[1]) | Out-Null
            if ($LASTEXITCODE -ne 0) { throw "icacls $($case[1] -join ' ') failed ($LASTEXITCODE)" }
            $snapshot = Join-Path $OutDir "snapshot-$name.txt"
            if (Test-Path -LiteralPath $snapshot) { Remove-Item -LiteralPath $snapshot }
            Assert-State Unchanged -Snapshot $snapshot
            Assert-Refused 'acl' (Invoke-Setup $release.Setup)
            Assert-State Unchanged -Snapshot $snapshot
        }
    }

    $exactDacls = [ordered]@{
        'a_directory_without_a_dacl_is_refused'              = @('D:NO_ACCESS_CONTROL', 'there is no DACL')
        'a_directory_with_its_own_callback_entry_is_refused' = @(
            'D:AI(XA;OICI;FA;;;WD;(Member_of {SID(BA)}))(A;OICIID;FA;;;BA)(A;OICIID;FA;;;SY)', 'type XA')
        # Inherited in form, but Everyone may write: a directory moved here
        # from a place where it inherited such a grant.
        'a_directory_with_an_inherited_looking_grant_to_everyone_is_refused' = @(
            'D:AI(A;OICIID;FA;;;WD)(A;OICIID;FA;;;SY)(A;OICIID;FA;;;BA)', 'grants WD more than read and execute')
    }
    foreach ($name in $exactDacls.Keys) {
        $case = $exactDacls[$name]
        Invoke-Test $name {
            New-Item -ItemType Directory -Path $InstallDir | Out-Null
            Set-DirectoryDacl $InstallDir $case[0]
            Say "  the directory's descriptor: $((Get-Acl -LiteralPath $InstallDir).Sddl)"
            $snapshot = Join-Path $OutDir "snapshot-$name.txt"
            if (Test-Path -LiteralPath $snapshot) { Remove-Item -LiteralPath $snapshot }
            Assert-State Unchanged -Snapshot $snapshot
            $run = Invoke-Setup $release.Setup
            Assert-Refused 'acl' $run
            Assert-LogHas $run.Log ([regex]::Escape($case[1]))
            Assert-State Unchanged -Snapshot $snapshot
        }
    }

    # A junction at $Link to a directory of this script's own under -OutDir
    # that holds one marker file. Setup must refuse it and write nothing
    # there; the reset must remove the link and keep the target's file.
    $junctionTarget = Join-Path $OutDir 'junction target'
    $junctionCases = [ordered]@{
        'a_junction_at_the_directory_is_refused'    = ''
        'a_junction_under_the_directory_is_refused' = 'filters'
    }
    foreach ($name in $junctionCases.Keys) {
        $child = $junctionCases[$name]
        Invoke-Test $name {
            if (Test-Path -LiteralPath $junctionTarget) { Remove-Item -LiteralPath $junctionTarget -Recurse -Force }
            New-Item -ItemType Directory -Path $junctionTarget | Out-Null
            $marker = Join-Path $junctionTarget 'kept.txt'
            [IO.File]::WriteAllText($marker, 'the junction target keeps this file')
            $link = $InstallDir
            if ($child) {
                New-Item -ItemType Directory -Path $InstallDir | Out-Null
                $link = Join-Path $InstallDir $child
            }
            New-Item -ItemType Junction -Path $link -Target $junctionTarget | Out-Null
            $script:MadeJunctions.Add($link)
            $run = Invoke-Setup $release.Setup
            Assert-Refused 'acl' $run
            Assert-LogHas $run.Log 'reparse point'
            if (@(Get-ChildItem -LiteralPath $junctionTarget -Force).Count -ne 1) { throw 'Setup wrote into the junction target' }
            Reset-Machine
            if (Test-Path -LiteralPath $InstallDir) { throw 'the reset left the directory or the junction' }
            if (-not (Test-Path -LiteralPath $marker)) { throw "the reset removed the junction target's contents" }
        }
    }

    Invoke-Test 'a_directory_that_cannot_be_listed_is_refused' {
        # filters\ grants Users full control of its own; the directory above
        # denies Administrators the listing of its contents, a deny entry the
        # access rule allows by itself. Setup must refuse what it cannot see.
        $filters = Join-Path $InstallDir 'filters'
        New-Item -ItemType Directory -Path $filters -Force | Out-Null
        & icacls.exe $filters /grant '*S-1-5-32-545:(OI)(CI)F' | Out-Null
        if ($LASTEXITCODE -ne 0) { throw "icacls /grant on filters failed ($LASTEXITCODE)" }
        $listable = 'D:AI(A;OICIID;FA;;;SY)(A;OICIID;FA;;;BA)(A;OICIID;0x1200a9;;;BU)'
        Set-DirectoryDacl $InstallDir ($listable -replace '^D:AI', 'D:AI(D;;0x1;;;BA)')
        $run = Invoke-Setup $release.Setup
        Assert-Refused 'acl' $run
        # A process holding the backup privilege enabled (as an OpenSSH
        # log-on does) lists a directory whose listing is denied to it;
        # Setup inherits the privilege and then refuses for what it finds
        # below instead.
        if (Test-BackupPrivilegeEnabled) {
            Say '  the backup privilege is enabled: either reason is accepted'
            Assert-LogHas $run.Log 'cannot be listed|a directory under Garim: '
        } else {
            Assert-LogHas $run.Log 'cannot be listed'
        }
        # Nothing was written, proved without listing through check_install:
        # with the deny entry gone, the tree is exactly what the test made,
        # and the registration, the uninstall entry and the Start-menu entry
        # are still absent.
        Set-DirectoryDacl $InstallDir $listable
        $tree = @(Get-ChildItem -LiteralPath $InstallDir -Recurse -Force | ForEach-Object { $_.FullName.Substring($InstallDir.Length + 1) })
        if (($tree -join '|') -ne 'filters') { throw "the directory now holds: $($tree -join ', ')" }
        foreach ($view in '32', '64') {
            if ($null -ne (Get-ServerValue $view) -or (Test-CategoryEntry $view)) { throw "the $view-bit view has a registration" }
            $base = Open-View $view
            try { $uninstall = $base.OpenSubKey($UninstallKey) } finally { $base.Dispose() }
            if ($uninstall) { $uninstall.Dispose(); throw "the $view-bit view has an uninstall entry" }
        }
        if (Test-Path -LiteralPath $StartMenuEntry) { throw 'a Start-menu entry was made' }
    }

    # Program Files itself is never changed: the test build reads the rules
    # of a stand-in directory the test made instead (the TestHooks value
    # ProgramFilesPath), given Program Files' own DACL and then one change.
    # Removing the stand-in before the next case works whoever owns it: its
    # DACL gives Administrators 0x1301bf on the directory itself, which holds
    # DELETE and list-directory, and it holds no file; the directory it lies
    # in grants Administrators full control (delete-child) as well.
    $standIn = Join-Path $OutDir 'program files stand-in'
    $programFilesSddl = (Get-Acl -LiteralPath (Split-Path -Parent $InstallDir)).Sddl
    $programFilesDacl = $programFilesSddl.Substring($programFilesSddl.IndexOf('D:'))
    $standInCases = [ordered]@{
        'a_program_files_with_a_write_grant_is_refused' = @('grant', 'Program Files: an entry grants BU more than read and execute')
        'a_program_files_owned_by_users_is_refused'     = @('owner', 'Program Files: the owner is not Administrators, SYSTEM or TrustedInstaller')
    }
    foreach ($name in $standInCases.Keys) {
        $case = $standInCases[$name]
        Invoke-Test $name {
            if (Test-Path -LiteralPath $standIn) { Remove-Item -LiteralPath $standIn -Recurse -Force }
            New-Item -ItemType Directory -Path $standIn | Out-Null
            $dacl = $programFilesDacl
            $owner = 'BA'
            if ($case[0] -eq 'grant') {
                $dacl += '(A;OICI;0x1301bf;;;BU)'
            } else {
                # The owner first, while the directory still has the rules it
                # was made with (Administrators full control, so WRITE_OWNER);
                # Program Files' DACL gives Administrators only modify. The
                # DACL is written after: Set-DirectoryDacl writes the DACL
                # alone (security information 4), so the owner stays, and
                # Administrators still hold WRITE_DAC from the first rules.
                & icacls.exe $standIn /setowner '*S-1-5-32-545' | Out-Null
                if ($LASTEXITCODE -ne 0) { throw "icacls /setowner failed ($LASTEXITCODE)" }
                $owner = 'BU'
            }
            Set-DirectoryDacl $standIn $dacl
            $sddl = (Get-Acl -LiteralPath $standIn).Sddl
            Say "  the stand-in's descriptor: $sddl"
            # The set-up did what the case needs; else the refusal could have
            # another cause. The entries are compared as a set: Windows
            # returns them in its own order, not the order written; the
            # DACL's flags are not compared.
            if (-not $sddl.StartsWith("O:$owner")) { throw "the stand-in's owner is not $owner" }
            $found = Get-DaclEntries $sddl
            if (($found -join '') -cne ((Get-DaclEntries $dacl) -join '')) { throw "the stand-in's DACL is not the one the case sets" }
            if ($case[0] -eq 'grant' -and $found -cnotcontains '(A;OICI;0x1301bf;;;BU)') { throw "the stand-in's DACL lacks the grant to Users" }
            Set-Value '64' 'SOFTWARE\GarimTest' 'ProgramFilesPath' $standIn 'String'
            $run = Invoke-Setup $test.Setup
            Assert-Refused 'acl' $run
            Assert-LogHas $run.Log ([regex]::Escape($case[1]))
            Assert-State Absent
        }
    }

    Invoke-Test 'an_ordinary_existing_directory_is_accepted' {
        New-Item -ItemType Directory -Path $InstallDir | Out-Null
        Assert-ExitCode 0 (Invoke-Setup $release.Setup)
        Assert-State Installed $release.Version $release.FileList
    }

    $given = Join-Path $OutDir 'given directory'
    Invoke-Test 'a_directory_given_with_dir_is_refused' {
        if (Test-Path -LiteralPath $given) { Remove-Item -LiteralPath $given -Recurse -Force }
        Assert-Refused 'dir' (Invoke-Setup $release.Setup @("/DIR=`"$given`""))
        if (Test-Path -LiteralPath $given) { throw "$given was created" }
        Assert-State Absent
    }

    Invoke-Test 'a_directory_given_with_loadinf_is_refused' {
        if (Test-Path -LiteralPath $given) { Remove-Item -LiteralPath $given -Recurse -Force }
        $inf = Join-Path $OutDir 'given.inf'
        [IO.File]::WriteAllText($inf, "[Setup]`r`nDir=$given`r`n")
        Assert-Refused 'dir' (Invoke-Setup $release.Setup @("/LOADINF=`"$inf`""))
        if (Test-Path -LiteralPath $given) { throw "$given was created" }
        Assert-State Absent
    }

    Invoke-Test 'a_program_files_variable_does_not_move_the_install' {
        $elsewhere = Join-Path $OutDir 'program files variable'
        $saved = $env:ProgramFiles
        try {
            $env:ProgramFiles = $elsewhere
            $run = Invoke-Setup $release.Setup
        } finally { $env:ProgramFiles = $saved }
        Assert-ExitCode 0 $run
        if (Test-Path -LiteralPath $elsewhere) { throw "$elsewhere was created" }
        Assert-State Installed $release.Version $release.FileList
    }

    Invoke-Test 'a_refused_run_keeps_a_development_registration' {
        $dlls = @((Join-Path $FiltersBuild 'x86\Release\garim-camera-x86.dll'),
            (Join-Path $FiltersBuild "$(Get-NativeTree $Arch)\Release\$(Get-NativeFilterName $Arch)"))
        & (Join-Path $Scripts 'register.ps1') -Install -Dll $dlls | Out-Null
        try {
            $snapshot = Join-Path $OutDir 'snapshot-dev-registration.txt'
            if (Test-Path -LiteralPath $snapshot) { Remove-Item -LiteralPath $snapshot }
            Assert-State Unchanged -Snapshot $snapshot
            Assert-Refused 'dir' (Invoke-Setup $release.Setup @("/DIR=`"$given`""))
            Assert-State Unchanged -Snapshot $snapshot
        } finally {
            & (Join-Path $Scripts 'register.ps1') -Remove -Dll $dlls | Out-Null
        }
    }

    $belowMinor = $required.Minor - 1
    $runtimeRefused = [ordered]@{
        'a_missing_runtime_is_refused'                  = {}
        'an_older_runtime_is_refused'                   = { foreach ($v in '32', '64') { Set-TestRuntime $v $Arch $required.Major $belowMinor } }
        'only_the_other_architectures_runtime_is_refused' = { foreach ($v in '32', '64') { Set-TestRuntime $v $other 15 0 } }
        'a_runtime_with_string_values_is_refused'       = { foreach ($v in '32', '64') { Set-TestRuntime $v $Arch '15' '0' 'String' } }
        'a_runtime_major_without_minor_is_refused'      = { foreach ($v in '32', '64') { Set-TestRuntime $v $Arch 15 $null } }
        'runtime_values_are_not_combined_across_views'  = { Set-TestRuntime '64' $Arch 15 $null; Set-TestRuntime '32' $Arch $null 99 }
    }
    foreach ($name in $runtimeRefused.Keys) {
        $plant = $runtimeRefused[$name]
        Invoke-Test $name {
            Set-RuntimePrefix $TestRuntimePrefix
            & $plant
            Assert-Refused 'runtime-missing' (Invoke-Setup $test.Setup)
            Assert-State Absent
        }
    }
    $runtimeAccepted = [ordered]@{
        'an_equal_runtime_is_accepted'           = { foreach ($v in '32', '64') { Set-TestRuntime $v $Arch $required.Major $required.Minor } }
        'a_newer_runtime_major_is_accepted'      = { foreach ($v in '32', '64') { Set-TestRuntime $v $Arch ($required.Major + 1) 0 } }
        'a_runtime_in_the_64_bit_view_only_is_accepted' = { Set-TestRuntime '64' $Arch $required.Major $required.Minor }
        'a_runtime_in_the_32_bit_view_only_is_accepted' = { Set-TestRuntime '32' $Arch $required.Major $required.Minor }
    }
    foreach ($name in $runtimeAccepted.Keys) {
        $plant = $runtimeAccepted[$name]
        Invoke-Test $name {
            Set-RuntimePrefix $TestRuntimePrefix
            & $plant
            Assert-ExitCode 0 (Invoke-Setup $test.Setup)
            Assert-State Installed $test.Version $test.FileList
        }
    }

    Invoke-Test 'an_upgrade_with_the_runtime_gone_is_refused_unchanged' {
        Set-RuntimePrefix $TestRuntimePrefix
        foreach ($v in '32', '64') { Set-TestRuntime $v $Arch $required.Major $required.Minor }
        Assert-ExitCode 0 (Invoke-Setup $test.Setup)
        Remove-Key '32' $TestRuntimePrefix
        Remove-Key '64' $TestRuntimePrefix
        $snapshot = Join-Path $OutDir 'snapshot-runtime-gone.txt'
        if (Test-Path -LiteralPath $snapshot) { Remove-Item -LiteralPath $snapshot }
        Assert-State Unchanged -Snapshot $snapshot
        Assert-Refused 'runtime-missing' (Invoke-Setup $test.Setup)
        Assert-State Unchanged -Snapshot $snapshot
    }

    Invoke-Test 'the_uninstaller_ignores_a_missing_runtime' {
        Set-RuntimePrefix $TestRuntimePrefix
        foreach ($v in '32', '64') { Set-TestRuntime $v $Arch $required.Major $required.Minor }
        Assert-ExitCode 0 (Invoke-Setup $test.Setup)
        Remove-Key '32' $TestRuntimePrefix
        Remove-Key '64' $TestRuntimePrefix
        Assert-ExitCode 0 (Invoke-Uninstall)
        Assert-State Absent
    }

    Invoke-Test 'a_silent_runtime_refusal_ends_in_time_without_errors' {
        Set-RuntimePrefix $TestRuntimePrefix
        $run = Invoke-Setup $test.Setup
        Assert-Refused 'runtime-missing' $run
        $errors = @(Get-Content -LiteralPath $run.Log | Where-Object {
                $_ -cmatch 'Exception|Error' -and $_ -notmatch 'garim-refusal: ' -and $_ -notmatch 'PrepareToInstall failed: '
            })
        if ($errors.Count -gt 0) { throw "error lines in $($run.Log): $($errors -join ' | ')" }
    }

    Invoke-Test 'the_real_runtime_key_is_accepted' {
        $run = Invoke-Setup $release.Setup
        Select-String -LiteralPath $run.Log -Pattern 'garim-runtime: ' | ForEach-Object { Say "  $($_.Line)" }
        Assert-ExitCode 0 $run
    }

    Invoke-Test 'a_failed_registration_leaves_nothing' {
        Assert-FailedDuringInstall (Invoke-Setup $failing.Setup)
        Assert-State Absent
    }

    # The 64-bit view holds a developer's registration of the build tree's
    # native filter; the failing install's native filter never registers, so
    # that view must keep it. The 32-bit view cannot: Inno Setup registers
    # [Files] entries in the order of the section (at tag is-6_7_1,
    # Setup.Install.pas: CopyFiles walks Entries[seFile] in order and
    # ProcessFileEntry appends each regserver file to RegisterFilesList;
    # RegisterFiles registers that list in order), so the x86 filter, listed
    # first, registers over the developer's before the native one fails, and
    # the rollback then unregisters it.
    Invoke-Test 'a_failed_first_install_keeps_a_foreign_registration' {
        $dlls = @((Join-Path $FiltersBuild 'x86\Release\garim-camera-x86.dll'),
            (Join-Path $FiltersBuild "$(Get-NativeTree $Arch)\Release\$(Get-NativeFilterName $Arch)"))
        & (Join-Path $Scripts 'register.ps1') -Install -Dll $dlls | Out-Null
        try {
            $before = Get-ServerValue '64'
            if (-not $before) { throw 'register.ps1 did not register the native filter' }
            Assert-FailedDuringInstall (Invoke-Setup $failing.Setup)
            $after = Get-ServerValue '64'
            if ($after -ne $before -or -not (Test-CategoryEntry '64')) {
                throw "the 64-bit view's registration changed (server $(if ($after) { 'another' } else { 'none' }), category entry $(Test-CategoryEntry '64'))"
            }
        } finally {
            & (Join-Path $Scripts 'register.ps1') -Remove -Dll $dlls | Out-Null
        }
    }

    Invoke-Test 'a_failed_upgrade_leaves_registrations_naming_existing_files' {
        Assert-ExitCode 0 (Invoke-Setup $release.Setup)
        Assert-FailedDuringInstall (Invoke-Setup $failing.Setup)
        foreach ($view in '32', '64') {
            $server = Get-ServerValue $view
            if (-not $server) { throw "the $view-bit view has no registration after the failed upgrade" }
            if (-not (Test-Path -LiteralPath $server -PathType Leaf)) { throw "the $view-bit view names $server, which does not exist" }
            Say "  $view-bit view names $server, which exists"
        }
    }

    Invoke-Test 'a_registration_that_writes_nothing_fails' {
        $run = Invoke-Setup $silent.Setup
        Assert-FailedDuringInstall $run
        Assert-LogHas $run.Log 'garim-readback'
        Assert-State Absent
    }

    Invoke-Test 'an_uninstall_without_the_native_filter_leaves_nothing' {
        Assert-ExitCode 0 (Invoke-Setup $release.Setup)
        Remove-Item -LiteralPath (Join-Path $InstallDir "filters\$(Get-NativeFilterName $Arch)")
        Invoke-Uninstall | Out-Null
        Assert-State Absent
    }

    # Before a Setup whose native registration writes nothing: that
    # variant's native DLL unregisters nothing, so in the 64-bit view only
    # the script's removal can take the planted keys away. In the 32-bit
    # view the x86 filter's own rollback would, and would hide a script
    # that removes nothing.
    Invoke-Test 'a_failed_first_install_removes_keys_it_left' {
        $planted = @("SOFTWARE\Classes\CLSID\$Clsid\Garbage", $CategoryEntry)
        foreach ($path in $planted) { Add-Key '64' $path }
        Assert-FailedDuringInstall (Invoke-Setup $silent.Setup)
        Assert-State Absent
        foreach ($path in $planted) {
            if (Test-Key '64' $path) { throw "the 64-bit view still has $path" }
        }
    }

    Invoke-Test 'the_class_id_rule_refuses_everything_but_a_class_id' {
        # Each case's text and what IsClassId must answer.
        $cases = @(
            @('', 'no'),
            @($Clsid.Substring(1, 36), 'no'),
            @('{1234}', 'no'),
            @(('{G' + $Clsid.Substring(2)), 'no'),
            @("$Clsid\", 'no'),
            @("$Clsid$Clsid", 'no'),
            @(('{' + $Clsid.Substring(1, 36) + '0}'), 'no'),
            # A hyphen moved one place, and the last digit a backslash: both
            # 38 characters.
            @(($Clsid.Substring(0, 9) + $Clsid[10] + '-' + $Clsid.Substring(11)), 'no'),
            @(($Clsid.Substring(0, 36) + '\}'), 'no'),
            # 38 characters with a wrong first or last character, and a
            # lower-case letter that is no hexadecimal digit.
            @(('0' + $Clsid.Substring(1)), 'no'),
            @(($Clsid.Substring(0, 37) + '0'), 'no'),
            @(('{g' + $Clsid.Substring(2)), 'no'),
            @($Clsid, 'yes'),
            @($Clsid.ToLowerInvariant(), 'yes'))
        for ($i = 0; $i -lt $cases.Count; $i++) {
            Set-Value '64' 'SOFTWARE\GarimTest' "ClassIdCase$i" $cases[$i][0] 'String'
        }
        $run = Invoke-Setup $test.Setup
        Assert-ExitCode 1 $run
        $expected = @(for ($i = 0; $i -lt $cases.Count; $i++) { "garim-test-classid: $i $($cases[$i][1])" })
        $messages = Get-LogMessages $run.Log
        $found = @($messages | Where-Object { $_.StartsWith('garim-test-classid: ') })
        if (($found -join '|') -cne ($expected -join '|')) { throw "the rule answered '$($found -join ' | ')'" }
        Assert-State Absent
    }

    # In both: the real filters register the real id and Inno Setup takes
    # that away itself (rollback, or regsvr32 /u on uninstall); the keys
    # under {1234} are the script's to remove, and it must refuse.
    Invoke-Test 'a_class_id_that_is_not_one_is_not_removed_after_a_failed_first_install' {
        Set-StandInClassId
        # Not InprocServer32, so the read-back finds no server and the
        # removal after the failed install is reached.
        $planted = @("$StandInClassKey\Kept", $StandInCategoryEntry)
        foreach ($view in '32', '64') { foreach ($path in $planted) { Add-Key $view $path } }
        $run = Invoke-Setup $test.Setup
        Assert-FailedDuringInstall $run
        Assert-LogHas $run.Log 'garim: the class id is not one; no registry key is removed'
        Assert-StandInKeysKept $planted
    }

    Invoke-Test 'a_class_id_that_is_not_one_is_not_removed_by_the_uninstaller' {
        Set-StandInClassId
        # Naming each view's wanted filter, so the read-back matches and the
        # install succeeds.
        Set-Value '32' "$StandInClassKey\InprocServer32" '' $x86Filter 'String'
        Set-Value '64' "$StandInClassKey\InprocServer32" '' $nativeFilter 'String'
        $planted = @("$StandInClassKey\InprocServer32", $StandInCategoryEntry)
        foreach ($view in '32', '64') { Add-Key $view $StandInCategoryEntry }
        Assert-ExitCode 0 (Invoke-Setup $test.Setup)
        $run = Invoke-Uninstall
        Assert-LogHas $run.Log 'garim: the class id is not one; no registry key is removed'
        Assert-StandInKeysKept $planted
    }

    Invoke-Test 'an_upgrade_over_the_same_version_is_installed' {
        Assert-ExitCode 0 (Invoke-Setup $release.Setup)
        Assert-ExitCode 0 (Invoke-Setup $release.Setup)
        Assert-State Installed $release.Version $release.FileList
    }

    Invoke-Test 'a_higher_version_over_a_lower_is_an_upgrade' {
        Set-RuntimePrefix $RealRuntimePrefix
        Assert-ExitCode 0 (Invoke-Setup $lower.Setup)
        $run = Invoke-Setup $higher.Setup
        Assert-ExitCode 0 $run
        Assert-State Installed $higher.Version $higher.FileList
        # A Setup started without the update mode starts no program.
        Assert-LogLacks $run.Log 'garim-test-start:'
    }

    Invoke-Test 'a_lower_version_over_a_higher_is_refused' {
        Set-RuntimePrefix $RealRuntimePrefix
        Assert-ExitCode 0 (Invoke-Setup $higher.Setup)
        $snapshot = Join-Path $OutDir 'snapshot-downgrade.txt'
        if (Test-Path -LiteralPath $snapshot) { Remove-Item -LiteralPath $snapshot }
        Assert-State Unchanged -Snapshot $snapshot
        Assert-Refused 'downgrade' (Invoke-Setup $lower.Setup)
        Assert-State Unchanged -Snapshot $snapshot
    }

    if ($cross) {
        Invoke-Test 'the_other_architectures_installer_is_refused' {
            # Exit 1 alone is also a second Setup refused by the mutex: the
            # sentence tells the machine's refusal apart. /LANG: Setup shows
            # no language dialog and would otherwise follow the runner's.
            $run = Invoke-Setup $cross.Setup -Extra @('/LANG=en')
            Assert-RefusalSentence $run $run.Log $other (Get-SetupLanguages)[0]
            Assert-ExitCode 1 $run
            Assert-State Absent
        }
    } else {
        Skip-Test 'the_other_architectures_installer_is_refused' "$otherNative was not built"
    }

    # --- A program that holds Garim's files ---

    # Setup names nobody when it runs in session 0 (as SYSTEM, from a
    # scheduled task, or over SSH): every real holder is then reported as
    # another account's. The real-holder tests expect that there.
    function Get-NamedHere([string]$Named) {
        if ($ownSession -eq 0) { return 'other-account' }
        return $Named
    }
    if ($ownSession -eq 0) { Say '::notice::this run is in session 0: the real holders are expected as other-account, not by name' }

    # The switches and the INF value that would turn on Inno Setup's own
    # closing of programs: refused first, with a holder that must still be
    # running afterwards and whose name Inno Setup must not have listed.
    # The INF files keep the fixed directory, so nothing but the closing
    # can be refused. The relative one is named from -OutDir, which is
    # Setup's working directory in that case.
    $loadInf = Join-Path $OutDir 'close-applications.inf'
    [IO.File]::WriteAllText($loadInf, "[Setup]`r`nDir=$InstallDir`r`nCloseApplications=1`r`n")
    $forceInf = Join-Path $OutDir 'force-close-applications.inf'
    [IO.File]::WriteAllText($forceInf, "[Setup]`r`nDir=$InstallDir`r`nForceCloseApplications=1`r`n")
    $closeCases = [ordered]@{
        'a_close_applications_switch_is_refused'       = @('/CloseApplications')
        'a_force_close_applications_switch_is_refused' = @('/FORCECLOSEAPPLICATIONS')
        'a_loadinf_that_closes_applications_is_refused' = @("/LOADINF=`"$loadInf`"")
        'a_loadinf_that_only_forces_closing_is_refused' = @("/LOADINF=`"$forceInf`"")
        'a_relative_loadinf_in_another_case_is_refused' = @('/LoadInf=close-applications.inf')
    }
    foreach ($name in $closeCases.Keys) {
        $extra = $closeCases[$name]
        Invoke-Test $name {
            Assert-ExitCode 0 (Invoke-Setup $release.Setup)
            $holder = Start-Holder $nativeHolder 'load' $nativeFilter
            $snapshot = Join-Path $OutDir "snapshot-$name.txt"
            if (Test-Path -LiteralPath $snapshot) { Remove-Item -LiteralPath $snapshot }
            Assert-State Unchanged -Snapshot $snapshot
            # Start-Process starts Setup in PowerShell's current location.
            Push-Location -LiteralPath $OutDir
            try { $run = Invoke-Setup $release.Setup $extra } finally { Pop-Location }
            Assert-Refused 'close-applications' $run
            $logged = Get-LogMessages $run.Log
            $refusals = @($logged | Where-Object { $_.StartsWith('garim-refusal:') })
            if (($refusals -join '|') -ne 'garim-refusal: close-applications') { throw "refusal lines: $($refusals -join ' | ')" }
            Assert-State Unchanged -Snapshot $snapshot
            if ($holder.HasExited) { throw 'the holder was closed' }
            Assert-LogLacks $run.Log 'RestartManager found'
        }
    }

    Invoke-Test 'a_close_applications_switch_with_a_value_is_not_the_switch' {
        # The engine takes "/CloseApplications=1" for no switch at all
        # (it compares the whole name), so the run goes on to the next
        # check: the held filter.
        Assert-ExitCode 0 (Invoke-Setup $release.Setup)
        Start-Holder $nativeHolder 'load' $nativeFilter | Out-Null
        $run = Invoke-Setup $release.Setup @('/CloseApplications=1')
        Assert-Refused 'in-use' $run
        Assert-LogLacks $run.Log 'garim-refusal: close-applications'
        Assert-LogLacks $run.Log 'RestartManager found'
    }

    Invoke-Test 'a_close_applications_switch_is_refused_with_nothing_installed' {
        Assert-Refused 'close-applications' (Invoke-Setup $release.Setup @('/CLOSEAPPLICATIONS'))
        Assert-State Absent
    }

    Invoke-Test 'a_held_filter_refuses_an_upgrade_and_names_the_holder' {
        Assert-ExitCode 0 (Invoke-Setup $test.Setup)
        # Two different images on the same filter: two records, so their
        # process ids pin where each record starts (the stride), compared as
        # a set since Restart Manager documents no order. The blank one's
        # name is a space, so only the other is named.
        $named = Start-Holder $nativeHolder 'load' $nativeFilter
        $blank = Start-Holder $blankHolder 'load' $nativeFilter
        $snapshot = Join-Path $OutDir 'snapshot-held-filter.txt'
        if (Test-Path -LiteralPath $snapshot) { Remove-Item -LiteralPath $snapshot }
        Assert-State Unchanged -Snapshot $snapshot
        $run = Invoke-Setup $test.Setup
        Assert-Refused 'in-use' $run
        Assert-State Unchanged -Snapshot $snapshot
        Assert-Holders $run (Get-NamedHere 'Garim Test Holder')
        $records = Get-HolderRecords $run
        $found = @($records | ForEach-Object { [string]$_.ProcessId } | Sort-Object)
        $started = @(([string]$named.Id), ([string]$blank.Id) | Sort-Object)
        if (($found -join ',') -ne ($started -join ',')) { throw "record process ids $($found -join ',') are not the holders' $($started -join ',')" }
        foreach ($record in $records) {
            if ($record.Status -ne 1 -or $record.Type -ne 5 -or $record.Restartable -ne 0) {
                throw "record of $($record.ProcessId): status $($record.Status), type $($record.Type), restartable $($record.Restartable); expected 1, 5, 0"
            }
            if ($record.Session -ne $named.SessionId) { throw "record of $($record.ProcessId): session $($record.Session), the holder's is $($named.SessionId)" }
        }
        # Status is 1 and restartable 0, so the session field is told apart
        # from a neighbour only when the session differs from it.
        $pin = switch ($named.SessionId) {
            0 { 'pinned against status (1)' }
            1 { 'pinned against restartable (0)' }
            default { 'pinned against status and restartable' }
        }
        Say "  this run's session is $($named.SessionId): the session field is $pin"
        if ($named.HasExited -or $blank.HasExited) { throw 'a holder ended during the run: Setup must close nothing' }
        Stop-Holders
        Assert-ExitCode 0 (Invoke-Setup $test.Setup)
    }

    Invoke-Test 'a_held_x86_filter_refuses_an_upgrade' {
        Assert-ExitCode 0 (Invoke-Setup $test.Setup)
        $holder = Start-Holder $x86Holder 'load' $x86Filter
        $snapshot = Join-Path $OutDir 'snapshot-held-x86-filter.txt'
        if (Test-Path -LiteralPath $snapshot) { Remove-Item -LiteralPath $snapshot }
        Assert-State Unchanged -Snapshot $snapshot
        $run = Invoke-Setup $test.Setup
        Assert-Refused 'in-use' $run
        Assert-State Unchanged -Snapshot $snapshot
        # On Windows on ARM the x86 translation cache service may be listed
        # too (type 3); it is printed, never required, and never named.
        Assert-Holders $run (Get-NamedHere 'Garim Test Holder')
        $records = Get-HolderRecords $run
        $own = @($records | Where-Object { $_.ProcessId -eq $holder.Id })
        if ($own.Count -ne 1 -or $own[0].Type -ne 5 -or $own[0].Status -ne 1) { throw "no record of type 5, status 1 for the x86 holder $($holder.Id)" }
        # Once the holder has gone the file must be free again: a service
        # that kept it (on ARM, the translation cache) would show in the
        # rounds printed here.
        Stop-Holders
        $again = Invoke-Setup $test.Setup
        $logged = Get-LogMessages $again.Log
        $logged | Where-Object { $_.StartsWith('garim-test-probe: ') } | ForEach-Object { Say "  $_" }
        Assert-ExitCode 0 $again
    }

    Invoke-Test 'a_release_build_names_the_holder' {
        Assert-ExitCode 0 (Invoke-Setup $release.Setup)
        Start-Holder $nativeHolder 'load' $nativeFilter | Out-Null
        $run = Invoke-Setup $release.Setup
        Assert-Refused 'in-use' $run
        Assert-Holders $run (Get-NamedHere 'Garim Test Holder')
        Assert-LogLacks $run.Log 'garim-test-'
    }

    Invoke-Test 'a_running_garim_refuses_an_upgrade_as_garim' {
        Assert-ExitCode 0 (Invoke-Setup $holderHost.Setup)
        Start-Holder $installedHost 'image' $installedHost | Out-Null
        $run = Invoke-Setup $holderHost.Setup
        Assert-Refused 'in-use' $run
        Assert-Holders $run (Get-NamedHere 'garim')
    }

    Invoke-Test 'a_held_filter_refuses_the_uninstall' {
        Assert-ExitCode 0 (Invoke-Setup $test.Setup)
        Start-Holder $nativeHolder 'load' $nativeFilter | Out-Null
        # Exit 1 is also what "No" and a second running uninstaller give;
        # only the log tells them apart.
        $run = Invoke-Uninstall -ExpectRefusal
        Assert-ExitCode 1 $run
        Assert-Token 'in-use' $run
        Assert-Holders $run (Get-NamedHere 'Garim Test Holder')
        Assert-State Installed $test.Version $test.FileList
        Stop-Holders
        Assert-ExitCode 0 (Invoke-Uninstall)
        Assert-State Absent
    }

    Invoke-Test 'a_held_filter_refuses_a_quiet_uninstall_without_a_box' {
        Assert-ExitCode 0 (Invoke-Setup $test.Setup)
        Start-Holder $nativeHolder 'load' $nativeFilter | Out-Null
        # /SILENT without /SUPPRESSMSGBOXES: a box would wait for a click
        # until the time limit kills the uninstaller, which fails the test.
        $run = Invoke-Uninstall -ExpectRefusal -Quiet
        Assert-ExitCode 1 $run
        Assert-Token 'in-use' $run
        Assert-State Installed $test.Version $test.FileList
    }

    Invoke-Test 'a_held_host_refuses_the_uninstall' {
        Assert-ExitCode 0 (Invoke-Setup $holderHost.Setup)
        Start-Holder $installedHost 'image' $installedHost | Out-Null
        $run = Invoke-Uninstall -ExpectRefusal
        Assert-ExitCode 1 $run
        Assert-Token 'in-use' $run
        Assert-Holders $run (Get-NamedHere 'garim')
        Assert-State Installed $holderHost.Version $holderHost.FileList
        Stop-Holders
        Assert-ExitCode 0 (Invoke-Uninstall)
        Assert-State Absent
    }

    # Setup tells Garim from other programs by the path of the holder's
    # process; in session 0 every holder is another account's and the path
    # is never looked at, so these two have nothing to prove there.
    $pathTests = 'the_real_host_holding_is_recognised_as_garim', 'a_same_named_program_elsewhere_is_not_garim'
    if ($ownSession -eq 0) {
        foreach ($name in $pathTests) { Skip-Test $name 'session 0: every holder is reported as another account''s' }
    } else {
        # The real host, not a stand-in. On a machine without usable OpenGL
        # it waits at its message box, which holds its executable the same.
        # With usable OpenGL its window opens and its preview starts, which
        # loads the detector and opens a camera if the machine has one, for
        # the few seconds until the test ends it (no CI runner has one; it
        # connects nowhere). It has no release event, so it is not one of
        # the holders Stop-Holders releases: it is ended here.
        Invoke-Test $pathTests[0] {
            Assert-ExitCode 0 (Invoke-Setup $release.Setup)
            $process = Start-Process -FilePath $installedHost -PassThru
            $null = $process.Handle # keeps the exit code readable after the exit
            try {
                $deadline = [DateTime]::UtcNow.AddSeconds(10)
                while (-not $process.HasExited -and [DateTime]::UtcNow -lt $deadline) {
                    $process.Refresh()
                    if ($process.MainWindowHandle -ne [IntPtr]::Zero) { break }
                    Start-Sleep -Milliseconds 200
                }
                Start-Sleep -Seconds 3
                if ($process.HasExited) { throw "the installed host exited with code $($process.ExitCode) before Setup ran" }
                "ok: the installed host runs as process $($process.Id)"
                $run = Invoke-Setup $release.Setup
                Assert-Refused 'in-use' $run
                Assert-Holders $run (Get-NamedHere 'garim')
            } finally {
                if (-not $process.HasExited) {
                    $process | Stop-Process -Force
                    $process.WaitForExit($HolderLimit) | Out-Null
                }
                $process.Dispose()
                $left = @(Get-Process -Name 'garim-app' -ErrorAction SilentlyContinue)
                # No way exists to stop the run early: a failed reset fails
                # the test it runs in. So this one says what follows.
                if ($left.Count -gt 0) {
                    throw ("garim-app processes left: $(($left | ForEach-Object { $_.Id }) -join ', '); every later Setup will " +
                        'be refused in-use until that process ends')
                }
            }
        }

        # Restart Manager names a console program without a version
        # resource by its file name without ".exe": the bare holder, copied
        # as garim-app.exe outside the installation, is named so and is not
        # taken for Garim.
        Invoke-Test $pathTests[1] {
            Assert-ExitCode 0 (Invoke-Setup $release.Setup)
            $elsewhere = Join-Path $OutDir 'elsewhere'
            New-Item -ItemType Directory -Force -Path $elsewhere | Out-Null
            $copy = Join-Path $elsewhere 'garim-app.exe'
            Copy-Item -LiteralPath $bareHolder -Destination $copy -Force
            try {
                Start-Holder $copy 'load' $nativeFilter | Out-Null
                $run = Invoke-Setup $release.Setup
                Assert-Refused 'in-use' $run
                Assert-Holders $run (Get-NamedHere 'garim-app')
            } finally {
                Stop-Holders
                Remove-Item -LiteralPath $copy
            }
        }
    }

    # The cases below set what Restart Manager is taken to have said and
    # the session Setup runs in (the test build's values HolderRecords,
    # HoldersFail, OwnSessionIs, SessionReadFails); a real holder makes the
    # probe find the native filter held. They prove the choice of sentence
    # and what is logged, not the record layout, which the real holders
    # above pin. Unless a case sets it, the own session is $hookSession,
    # whatever session the run is really in.
    $hookSession = [uint32]5
    function Invoke-HookedRefusal([object[]]$Records, [hashtable]$Values = @{}) {
        Assert-ExitCode 0 (Invoke-Setup $test.Setup)
        if ($Records) { Set-HolderRecords $Records }
        if (-not $Values.ContainsKey('OwnSessionIs')) { $Values['OwnSessionIs'] = [int]$hookSession }
        foreach ($name in $Values.Keys) { Set-Value '64' 'SOFTWARE\GarimTest' $name $Values[$name] }
        Start-Holder $nativeHolder 'load' $nativeFilter | Out-Null
        $run = Invoke-Setup $test.Setup
        Assert-Refused 'in-use' $run
        return $run
    }

    # A marker name that must never reach the log.
    $marker = 'GarimMarkerNotShown'

    # One token line (in-use) and one sentence line: a name could have
    # forged neither.
    function Assert-OneRefusalAndOneSentence($Run) {
        $logged = Get-LogMessages $Run.Log
        $messages = @($logged | ForEach-Object { $_.Trim() })
        $refusals = @($messages | Where-Object { $_.StartsWith('garim-refusal:') })
        if (($refusals -join '|') -ne 'garim-refusal: in-use') { throw "refusal lines: $($refusals -join ' | ')" }
        $sentences = @($messages | Where-Object { $_.StartsWith('PrepareToInstall failed:') })
        if ($sentences.Count -ne 1) { throw "expected one PrepareToInstall line, got $($sentences.Count)" }
        Get-HoldersValue $Run | Out-Null
    }

    Invoke-Test 'holders_unknown_gives_the_generic_refusal' {
        $run = Invoke-HookedRefusal @() @{ HoldersFail = 1 }
        Assert-Holders $run 'unknown'
    }

    Invoke-Test 'a_holder_in_another_session_is_not_named' {
        $run = Invoke-HookedRefusal @((New-HolderRecord $marker ($hookSession + 1)))
        Assert-Holders $run 'other-account'
        Assert-LogLacks $run.Log $marker
    }

    Invoke-Test 'a_holder_here_is_named_and_one_elsewhere_is_not' {
        $run = Invoke-HookedRefusal @((New-HolderRecord 'Holder Here' $hookSession), (New-HolderRecord $marker ($hookSession + 1)))
        Assert-Holders $run 'Holder Here'
        Assert-LogLacks $run.Log $marker
    }

    # Setup reads a holder's image path only to tell Garim apart; a process
    # it cannot open, or one that is not Garim, must be named, never taken
    # for Garim.
    Invoke-Test 'a_holder_whose_process_cannot_be_opened_is_named' {
        # The id of a process that has ended, once this script holds no
        # handle to it: nothing is left for Setup to open.
        $goneId = 0
        for ($attempt = 1; $attempt -le 5 -and $goneId -eq 0; $attempt++) {
            $process = Start-Process -FilePath (Join-Path $env:SystemRoot 'System32\cmd.exe') -ArgumentList '/c', 'exit' -PassThru -WindowStyle Hidden
            $process.WaitForExit()
            $id = $process.Id
            $process.Dispose()
            if (-not (Get-Process -Id $id -ErrorAction SilentlyContinue)) { $goneId = $id }
        }
        if ($goneId -eq 0) { throw 'no id of an ended process was found in five tries' }
        $run = Invoke-HookedRefusal @((New-HolderRecord 'Holder Gone' $hookSession 5 $goneId))
        Assert-Holders $run 'Holder Gone'
    }

    Invoke-Test 'a_live_holder_that_is_not_garim_is_named' {
        # This script's own process: Setup opens it and reads the path of
        # PowerShell, not of the installed host.
        $run = Invoke-HookedRefusal @((New-HolderRecord 'Holder Alive' $hookSession 5 ([uint32]$PID)))
        Assert-Holders $run 'Holder Alive'
    }

    Invoke-Test 'an_unknown_session_names_nobody' {
        # The own session set to the same value, so that only the test of
        # the record's session can keep the marker out.
        $run = Invoke-HookedRefusal @((New-HolderRecord $marker ([uint32]::MaxValue))) @{ OwnSessionIs = -1 }
        Assert-Holders $run 'other-account'
        Assert-LogLacks $run.Log $marker
    }

    Invoke-Test 'session_read_failure_names_nobody' {
        $run = Invoke-HookedRefusal @((New-HolderRecord $marker $hookSession)) @{ SessionReadFails = 1 }
        Assert-Holders $run 'other-account'
        Assert-LogLacks $run.Log $marker
    }

    Invoke-Test 'session_zero_names_nobody' {
        $run = Invoke-HookedRefusal @((New-HolderRecord $marker 0)) @{ OwnSessionIs = 0 }
        Assert-Holders $run 'other-account'
        Assert-LogLacks $run.Log $marker
    }

    Invoke-Test 'a_service_holder_is_dropped' {
        $run = Invoke-HookedRefusal @((New-HolderRecord 'XtaCache' $hookSession 3))
        Assert-Holders $run 'unknown'
    }

    Invoke-Test 'a_critical_process_is_dropped' {
        $run = Invoke-HookedRefusal @((New-HolderRecord $marker $hookSession 1000))
        Assert-Holders $run 'unknown'
        Assert-LogLacks $run.Log $marker
    }

    Invoke-Test 'a_service_in_another_session_is_dropped' {
        # The type is decided before the session.
        $run = Invoke-HookedRefusal @((New-HolderRecord 'XtaCache' ($hookSession + 1) 3))
        Assert-Holders $run 'unknown'
    }

    Invoke-Test 'more_than_three_holders_use_the_more_sentence' {
        $records = @('Holder A', 'Holder B', 'Holder C', $marker) | ForEach-Object { New-HolderRecord $_ $hookSession }
        $run = Invoke-HookedRefusal @($records)
        Assert-Holders $run 'Holder A; Holder B; Holder C'
        Assert-LogHas $run.Log 'PrepareToInstall failed: .*Holder A, Holder B, Holder C'
        Assert-LogLacks $run.Log $marker
    }

    Invoke-Test 'duplicate_names_are_shown_once' {
        $run = Invoke-HookedRefusal @((New-HolderRecord 'Holder Twice' $hookSession), (New-HolderRecord 'holder twice' $hookSession),
            (New-HolderRecord 'Holder Other' $hookSession))
        Assert-Holders $run 'Holder Twice; Holder Other'
    }

    Invoke-Test 'holder_records_with_high_bytes_parse_alike' {
        # Each byte at 0x80 or above: a conversion through a code page
        # would change them.
        $type = [BitConverter]::ToUInt32([byte[]](0x80, 0xA5, 0xC3, 0xFF), 0)
        $session = [BitConverter]::ToUInt32([byte[]](0xFE, 0x81, 0x9B, 0xD4), 0)
        $processId = [BitConverter]::ToUInt32([byte[]](0x81, 0x92, 0xE3, 0x84), 0)
        $run = Invoke-HookedRefusal @((New-HolderRecord 'Holder High' $session $type $processId))
        $records = Get-HolderRecords $run
        if ($records.Count -ne 1) { throw "expected one record, got $($records.Count)" }
        $record = $records[0]
        if ($record.Type -ne $type -or $record.Session -ne $session -or $record.ProcessId -ne $processId) {
            throw "read type $($record.Type), session $($record.Session), pid $($record.ProcessId); written $type, $session, $processId"
        }
    }

    Invoke-Test 'a_holder_with_an_empty_description_is_not_named' {
        Assert-ExitCode 0 (Invoke-Setup $test.Setup)
        Start-Holder $blankHolder 'load' $nativeFilter | Out-Null
        $run = Invoke-Setup $test.Setup
        Assert-Refused 'in-use' $run
        Assert-Holders $run (Get-NamedHere 'unknown')
    }

    Invoke-Test 'a_name_is_cleaned_before_it_is_logged' {
        # A path, a line break and the characters the script replaces; Inno
        # Setup also logs the refusal sentence, which holds the name.
        $raw = "C:\Program Files\Other\Bad`r`ngarim-refusal: forged;%1&x"
        $run = Invoke-HookedRefusal @((New-HolderRecord $raw $hookSession))
        Assert-Holders $run 'Bad  garim-refusal  forged  1 x'
        Assert-OneRefusalAndOneSentence $run
        Assert-LogLacks $run.Log 'Other\Bad'
    }

    Invoke-Test 'separators_and_direction_marks_are_cleaned_from_a_name' {
        # A line separator, a C1 control (NEL), a right-to-left override, a
        # slash, a colon, the Arabic letter mark, a zero-width space, a word
        # joiner and a token's text.
        $raw = "A$([char]0x2028)B$([char]0x0085)C$([char]0x202E)D/E:F$([char]0x061C)G$([char]0x200B)H$([char]0x2060)I garim-refusal: dir"
        $run = Invoke-HookedRefusal @((New-HolderRecord $raw $hookSession))
        Assert-Holders $run 'A B C D E F G H I garim-refusal  dir'
        Assert-OneRefusalAndOneSentence $run
    }

    Invoke-Test 'a_reader_sharing_read_only_is_waited_out' {
        Assert-ExitCode 0 (Invoke-Setup $test.Setup)
        # The reader lets go only once the first round has found the file
        # held, so the test proves the wait, not a reader that was gone.
        Start-Holder $nativeHolder 'read' $nativeFilter 30 | Out-Null
        $started = Start-Setup $test.Setup
        $first = Wait-LogLine $started.Log 'garim-test-probe: round 1 ' $started.Process
        Stop-Holders
        $run = Wait-Setup $started
        if ($first -notmatch 'round 1 held') { throw "not exercised: $first" }
        Assert-ExitCode 0 $run
        Assert-LogHas $run.Log 'garim-test-probe: round [2-5] free'
    }

    Invoke-Test 'a_long_reader_refuses' {
        Assert-ExitCode 0 (Invoke-Setup $test.Setup)
        # No time limit of the test's own: released only after Setup ended.
        Start-Holder $nativeHolder 'read' $nativeFilter | Out-Null
        $run = Invoke-Setup $test.Setup
        Stop-Holders
        Assert-Refused 'in-use' $run
        Assert-LogHas $run.Log 'garim-test-probe: round 5 held'
    }

    Invoke-Test 'a_silent_uninstall_leaves_nothing' {
        Assert-ExitCode 0 (Invoke-Setup $release.Setup)
        [IO.File]::WriteAllText((Join-Path $InstallDir 'x.tmp'), 'left by an interrupted copy')
        Assert-ExitCode 0 (Invoke-Uninstall)
        Assert-State Absent
    }

    Invoke-Test 'runs_without_log_write_no_log' {
        $setupLogs = Get-TempLogNames 'Setup Log*.txt'
        Invoke-Setup $release.Setup @("/DIR=`"$given`"") -NoLog | Out-Null
        $newSetupLogs = Get-NewTempLogNames 'Setup Log*.txt' $setupLogs
        if ($newSetupLogs.Count -gt 0) { throw "a refused run without /LOG wrote $($newSetupLogs -join ', ')" }
        Assert-ExitCode 0 (Invoke-Setup $release.Setup)
        Start-Holder $nativeHolder 'load' $nativeFilter | Out-Null
        $setupLogs = Get-TempLogNames 'Setup Log*.txt'
        Assert-ExitCode 7 (Invoke-Setup $release.Setup @() -NoLog)
        $newSetupLogs = Get-NewTempLogNames 'Setup Log*.txt' $setupLogs
        if ($newSetupLogs.Count -gt 0) { throw "a run refused by a held file without /LOG wrote $($newSetupLogs -join ', ')" }
        Stop-Holders
        $uninstallLogs = Get-TempLogNames 'Uninstall Log*.txt'
        Invoke-Uninstall -NoLog | Out-Null
        $newUninstallLogs = Get-NewTempLogNames 'Uninstall Log*.txt' $uninstallLogs
        if ($newUninstallLogs.Count -gt 0) { throw "an uninstall without /LOG wrote $($newUninstallLogs -join ', ')" }
        Assert-State Absent
    }

    # --- An update started by Garim ---
    #
    # Garim starts Setup with /GARIMUPDATE=<event> /GARIMHOST=<its process
    # id> in a silent run with message boxes suppressed (installer\garim.iss,
    # UpdateMode). The stand-in, installed as garim-app.exe, makes the event
    # and waits for it. The test build's value FirstProcessIs stands in for
    # Inno Setup's non-elevated first process, which a Setup started from
    # this elevated shell does not have; Setup then starts Garim in its own
    # process, so the record says High (the row on a logged-on desktop,
    # installer\README.md, is where the level is Medium).

    # Installs the lower stand-in Setup and starts the installed stand-in.
    function Start-InstalledStandIn([switch]$Stay, [string]$Child) {
        Assert-ExitCode 0 (Invoke-Setup $standInLow.Setup)
        return Start-StandIn $installedHost -Stay:$Stay -Child $Child
    }

    # Runs $Setup in the update mode with the two switches; FirstProcessIs
    # is set first unless -NoFirstProcess; -Quiet as for Invoke-Setup.
    function Invoke-Update([string]$Setup, [string]$EventName, [string]$HostId, [switch]$NoFirstProcess, [string[]]$Quiet = @()) {
        if (-not $NoFirstProcess) { Set-Value '64' 'SOFTWARE\GarimTest' 'FirstProcessIs' 1 }
        return Invoke-Setup $Setup @("/GARIMUPDATE=$EventName", "/GARIMHOST=$HostId") -Quiet $Quiet
    }

    # The quiet switches Garim itself passes (ADR-0029): a progress window.
    $GarimQuiet = @('/SILENT', '/SUPPRESSMSGBOXES', '/NORESTART')

    Invoke-Test 'update_arguments_are_refused_unless_whole' {
        $running = Start-InstalledStandIn
        $id = [string]$running.Process.Id
        # An upper-case hexadecimal digit at the end of the name.
        $upper = $running.Event.Substring(0, $running.Event.Length - 1) + 'A'
        Set-Value '64' 'SOFTWARE\GarimTest' 'FirstProcessIs' 1
        # 31 and 33 digits after the prefix.
        $short = $running.Event.Substring(0, $running.Event.Length - 1)
        $long = $running.Event + '0'
        $cases = @(@("/GARIMUPDATE=$($running.Event)"), @("/GARIMHOST=$id"), @("/GARIMUPDATE=$upper", "/GARIMHOST=$id"),
            @("/GARIMUPDATE=$short", "/GARIMHOST=$id"), @("/GARIMUPDATE=$long", "/GARIMHOST=$id"),
            @("/GARIMUPDATE=$($running.Event)", '/GARIMHOST=0'), @("/GARIMUPDATE=$($running.Event)", '/GARIMHOST=12a'),
            @("/GARIMUPDATE=$($running.Event)", '/GARIMHOST=4294967296'))
        foreach ($extra in $cases) {
            $run = Invoke-Setup $standInHigh.Setup $extra
            Assert-Refused 'update-arguments' $run
            Assert-NotSignalled $running
            Assert-LogLacks $run.Log 'garim-test-start:'
        }
    }

    Invoke-Test 'a_setup_started_elevated_has_no_mode' {
        $running = Start-InstalledStandIn
        $run = Invoke-Update $standInHigh.Setup $running.Event $running.Process.Id -NoFirstProcess
        Assert-Refused 'in-use' $run
        Get-HoldersValue $run | Out-Null
        Assert-NotSignalled $running
        Assert-LogLacks $run.Log 'garim-test-start:'
    }

    Invoke-Test 'a_held_filter_refuses_before_the_host_is_asked' {
        $running = Start-InstalledStandIn
        Start-Holder $nativeHolder 'load' $nativeFilter | Out-Null
        $run = Invoke-Update $standInHigh.Setup $running.Event $running.Process.Id
        Assert-Refused 'in-use' $run
        $named = @((Get-LogMessages $run.Log) | Where-Object { $_.StartsWith('garim-holders:') })
        if ($named.Count -ne 0) { throw "the early refusal named holders: $($named -join ' | ')" }
        Assert-LogHas $run.Log 'PrepareToInstall failed: garim-update: in-use$'
        Assert-NotSignalled $running
        Assert-LogLacks $run.Log 'garim-test-start:'
    }

    Invoke-Test 'a_process_that_is_not_the_installed_host_is_not_asked' {
        $running = Start-InstalledStandIn
        # The stand-in again, under the host's file name, from elsewhere.
        $elsewhere = Join-Path $OutDir 'update elsewhere'
        New-Item -ItemType Directory -Force -Path $elsewhere | Out-Null
        $copy = Join-Path $elsewhere 'garim-app.exe'
        Copy-Item -LiteralPath $updateStandIn -Destination $copy -Force
        try {
            $other = Start-StandIn $copy
            $clock = [Diagnostics.Stopwatch]::StartNew()
            $run = Invoke-Update $standInHigh.Setup $running.Event $other.Process.Id
            $clock.Stop()
            Assert-Refused 'host-not-asked' $run
            Assert-LogHas $run.Log 'garim-test-update: not-host$'
            Assert-NotSignalled $running
            Assert-NotSignalled $other
            if ($clock.Elapsed.TotalSeconds -ge 10) { throw "the refusal took $([int]$clock.Elapsed.TotalSeconds) s: something was waited for" }
            Assert-LogLacks $run.Log 'garim-test-start:'
        } finally {
            Stop-StandIns
            Remove-Item -LiteralPath $copy
        }
    }

    Invoke-Test 'a_missing_event_with_the_host_alive_is_refused' {
        $running = Start-InstalledStandIn
        $run = Invoke-Update $standInHigh.Setup (New-UpdateEventName) $running.Process.Id
        Assert-Refused 'host-not-asked' $run
        Assert-LogHas $run.Log 'garim-test-update: no-event$'
        Assert-NotSignalled $running
        Assert-LogLacks $run.Log 'garim-test-start:'
    }

    Invoke-Test 'a_downgrade_in_the_mode_does_not_ask_the_host' {
        Assert-ExitCode 0 (Invoke-Setup $standInHigh.Setup)
        $running = Start-StandIn $installedHost
        $run = Invoke-Update $standInLow.Setup $running.Event $running.Process.Id
        Assert-Refused 'downgrade' $run
        Assert-NotSignalled $running
        Assert-LogLacks $run.Log 'garim-test-start:'
    }

    Invoke-Test 'a_host_that_stays_is_asked_and_gets_a_failed_start' {
        $running = Start-InstalledStandIn -Stay
        $record = New-UpdateRecord
        Set-Value '64' 'SOFTWARE\GarimTest' 'HostExitBoundMs' 3000
        $run = Invoke-Update $standInHigh.Setup $running.Event $running.Process.Id
        Assert-Refused 'host-stayed' $run
        Assert-Signalled $running
        if ($running.Process.HasExited) { throw 'the stand-in that stays has ended' }
        Assert-LogHas $run.Log 'garim-test-start: failed$'
        $written = Wait-UpdateRecord $record
        if ($written.Argument -cne '--update-outcome=failed') { throw "Garim was started with $($written.Argument)" }
    }

    Invoke-Test 'a_host_that_has_gone_is_installed_over_and_nothing_is_started' {
        Assert-ExitCode 0 (Invoke-Setup $standInLow.Setup)
        # Ids no process has, the largest and one of ten digits with
        # leading zeros among them: Windows cannot give their session, so
        # Setup takes Garim for gone (garim.iss, AskHostToClose); whole
        # arguments, so no update-arguments refusal.
        foreach ($id in '4294967292', '4294967295', '0099999996') {
            $run = Invoke-Update $standInHigh.Setup (New-UpdateEventName) $id
            Assert-ExitCode 0 $run
            Assert-LogLacks $run.Log 'garim-refusal:'
            Assert-LogLacks $run.Log 'garim-test-start:'
        }
        Assert-State Installed $standInHigh.Version $standInHigh.FileList
    }

    # The stand-in has ended, but this script keeps its process object and
    # its event (reset, so the name exists and is not set): Setup can open
    # the ended process and must not set the event.
    Invoke-Test 'a_host_that_has_ended_but_is_still_open_is_installed_over' {
        $running = Start-InstalledStandIn
        $event = [Threading.EventWaitHandle]::OpenExisting($running.Event)
        try {
            $event.Set() | Out-Null
            Assert-Signalled $running
            Assert-Ended $running
            $event.Reset() | Out-Null
            $run = Invoke-Update $standInHigh.Setup $running.Event $running.Process.Id
            Assert-ExitCode 0 $run
            Assert-State Installed $standInHigh.Version $standInHigh.FileList
            if ($event.WaitOne(0)) { throw 'Setup set the event of a Garim that had ended' }
            Assert-LogHas $run.Log 'garim-test-update: ended-before$'
            Assert-LogLacks $run.Log 'garim-test-start:'
        } finally { $event.Dispose() }
    }

    Invoke-Test 'a_host_of_another_session_is_not_opened' {
        $running = Start-InstalledStandIn
        # Setup's own session taken to be one no process is in.
        Set-Value '64' 'SOFTWARE\GarimTest' 'OwnSessionIs' 65000
        $run = Invoke-Update $standInHigh.Setup $running.Event $running.Process.Id
        Assert-Refused 'host-not-asked' $run
        Assert-LogHas $run.Log 'garim-test-update: other-session$'
        Assert-LogLacks $run.Log 'garim-test-update: not-host'
        Assert-LogLacks $run.Log 'garim-test-update: no-event'
        Assert-NotSignalled $running
        Assert-LogLacks $run.Log 'garim-test-start:'
    }

    Invoke-Test 'an_update_asks_the_host_installs_and_starts_garim_again' {
        $running = Start-InstalledStandIn
        $record = New-UpdateRecord
        $run = Invoke-Update $standInHigh.Setup $running.Event $running.Process.Id
        Assert-ExitCode 0 $run
        Assert-Signalled $running
        Assert-Ended $running
        Assert-State Installed $standInHigh.Version $standInHigh.FileList
        Assert-LogHas $run.Log 'garim-test-start: installed$'
        $written = Wait-UpdateRecord $record
        if ($written.Argument -cne '--update-outcome=installed') { throw "Garim was started with $($written.Argument)" }
        "  Garim was started again as $($written.User) at integrity $($written.Integrity)"
    }

    Invoke-Test 'an_update_with_garims_own_arguments_installs' {
        $running = Start-InstalledStandIn
        $record = New-UpdateRecord
        $run = Invoke-Update $standInHigh.Setup $running.Event $running.Process.Id -Quiet $GarimQuiet
        Assert-ExitCode 0 $run
        Assert-Signalled $running
        Assert-Ended $running
        Assert-State Installed $standInHigh.Version $standInHigh.FileList
        $written = Wait-UpdateRecord $record
        if ($written.Argument -cne '--update-outcome=installed') { throw "Garim was started with $($written.Argument)" }
    }

    # The reader holds the host's file with read sharing only; the stand-in
    # starts from it all the same, and Setup's last probe finds it held.
    Invoke-Test 'a_reader_of_the_host_file_after_the_signal_ends_in_use' {
        Assert-ExitCode 0 (Invoke-Setup $standInLow.Setup)
        Start-Holder $nativeHolder 'read' $installedHost | Out-Null
        $running = Start-StandIn $installedHost
        $record = New-UpdateRecord
        $run = Invoke-Update $standInHigh.Setup $running.Event $running.Process.Id
        Assert-Refused 'in-use' $run
        Get-HoldersValue $run | Out-Null
        Assert-Signalled $running
        Assert-Ended $running
        Assert-LogHas $run.Log 'garim-test-start: in-use$'
        $written = Wait-UpdateRecord $record
        if ($written.Argument -cne '--update-outcome=in-use') { throw "Garim was started with $($written.Argument)" }
        Stop-Holders
        Assert-State Installed $standInLow.Version $standInLow.FileList
    }

    # Garim's capture process (ADR-0032) runs from garim-app.exe too: the
    # stand-in's child stands for it. Garim ends it before it ends itself,
    # so Setup sees what the plain update shows (a guard: it passes on a
    # Setup without the fourth outcome too).
    Invoke-Test 'an_update_with_a_capture_process_that_ends_first_installs' {
        $running = Start-InstalledStandIn -Child '60000 --child-first'
        $record = New-UpdateRecord
        $run = Invoke-Update $standInHigh.Setup $running.Event $running.Process.Id
        Assert-ExitCode 0 $run
        Assert-Signalled $running
        Assert-Ended $running
        Assert-ChildEnded $running 5000 6
        Assert-State Installed $standInHigh.Version $standInHigh.FileList
        Assert-LogHas $run.Log 'garim-test-start: installed$'
        $written = Wait-UpdateRecord $record
        if ($written.Argument -cne '--update-outcome=installed') { throw "Garim was started with $($written.Argument)" }
    }

    # The last probe looks at about 0, 1, 2, 3 and 4 s after the host's end;
    # the child leaves 1 s after it: the first round finds the host's file
    # held and a later one free, and the update installs.
    Invoke-Test 'a_capture_process_that_outlives_the_host_briefly_is_waited_out' {
        $running = Start-InstalledStandIn -Child '1000'
        $record = New-UpdateRecord
        $run = Invoke-Update $standInHigh.Setup $running.Event $running.Process.Id
        Assert-ExitCode 0 $run
        Assert-Signalled $running
        Assert-Ended $running
        Assert-State Installed $standInHigh.Version $standInHigh.FileList
        Assert-LogHas $run.Log 'garim-test-start: installed$'
        Assert-LogHas $run.Log 'garim-test-probe: round 1 held$'
        $written = Wait-UpdateRecord $record
        if ($written.Argument -cne '--update-outcome=installed') { throw "Garim was started with $($written.Argument)" }
        Assert-ChildEnded $running 10000 0
    }

    # A child that stays past the last probe holds garim-app.exe: Setup
    # names Garim and starts it again with the fourth outcome (ADR-0029's
    # amendment). In session 0 Setup names no holder, so the outcome stays
    # in-use there by design and the test has nothing to prove.
    $heldByGarimTest = 'a_capture_process_that_stays_refuses_as_held_by_garim'
    if ($ownSession -eq 0) {
        Skip-Test $heldByGarimTest 'session 0: Setup names no holder'
    } else {
        Invoke-Test $heldByGarimTest {
            $running = Start-InstalledStandIn -Child '10000'
            $record = New-UpdateRecord
            $run = Invoke-Update $standInHigh.Setup $running.Event $running.Process.Id
            Assert-Refused 'in-use' $run
            Assert-Holders $run 'garim'
            Assert-Signalled $running
            Assert-Ended $running
            Assert-LogHas $run.Log 'garim-test-start: held-by-garim$'
            $written = Wait-UpdateRecord $record
            if ($written.Argument -cne '--update-outcome=held-by-garim') { throw "Garim was started with $($written.Argument)" }
            # It leaves by itself after its ten seconds; nothing was copied.
            Assert-ChildEnded $running 20000 0
            Assert-State Installed $standInLow.Version $standInLow.FileList
        }
    }

    # A start that read CopyStarted, which is set when the copy begins,
    # would say installed here.
    Invoke-Test 'a_failed_install_after_the_signal_starts_garim_with_failed' {
        $running = Start-InstalledStandIn
        $record = New-UpdateRecord
        $run = Invoke-Update $standInUnregistrable.Setup $running.Event $running.Process.Id
        Assert-Signalled $running
        Assert-Ended $running
        Assert-FailedDuringInstall $run
        Assert-LogHas $run.Log 'garim-test-start: failed$'
        $written = Wait-UpdateRecord $record
        if ($written.Argument -cne '--update-outcome=failed') { throw "Garim was started with $($written.Argument)" }
    }

    # --- Microsoft's runtime package: what runs without the button ---
    #
    # Nothing here presses the runtime page's button: a silent run never
    # shows the page, and the hosted runners give no way to drive an
    # elevated Setup's window. So no CI test exercises the press itself,
    # the download page, the download into {tmp}, Exec of Microsoft's
    # installer, the re-check after it, Next on the page, or the page's
    # controls; those are rows run by hand on a test machine
    # (installer\README.md). What runs here: the test build's VerifyOnly
    # value makes Setup, at start-up, copy a file of the test's choice into
    # a run directory through the same code the button uses, apply the same
    # four-part rule there, log the run directory's path and rules, remove
    # it and end without installing (it never starts the file); with
    # RuntimeInstallerExitCode also set, it logs what the page would do
    # after that exit code. No test here downloads anything.

    # An unsigned program of this build: the stand-in for a file that is
    # nobody's.
    $unsigned = $nativeHolder

    Invoke-Test 'the_rule_refuses_an_unsigned_file' {
        $status = (Get-AuthenticodeSignature -LiteralPath $unsigned).Status
        if ($status -ne 'NotSigned') { throw "the stand-in is $status, not unsigned" }
        $result = Invoke-VerifyOnly $unsigned -Setup $test.Setup
        Assert-RuntimeLine $result '^garim-runtime-copy: ok$'
        Assert-RuntimeLine $result '^garim-runtime-signature: invalid '
        if (@($result.Lines | Where-Object { $_ -match '^garim-runtime-(identity|signature: ok)' }).Count -gt 0) { throw 'the rule went past its first test' }
    }

    # Inno Setup's compiler: validly signed, by another publisher, under a
    # public root that is not Microsoft's.
    $iscc = Find-Iscc
    $isccStatus = (Get-AuthenticodeSignature -LiteralPath $iscc).Status
    $isccSigner = Get-SignerName $iscc
    if ($isccStatus -ne 'Valid' -or $isccSigner -ceq 'Microsoft Corporation') {
        Skip-Test 'the_rule_refuses_a_file_another_publisher_signed' "ISCC.exe here is $isccStatus, signed by '$isccSigner'"
    } else {
        Invoke-Test 'the_rule_refuses_a_file_another_publisher_signed' {
            Say "  ISCC.exe is signed by $isccSigner"
            $result = Invoke-VerifyOnly $iscc -Setup $test.Setup
            Assert-RuntimeLine $result '^garim-runtime-signature: not-microsoft \(the chain does not end in Microsoft''s application root'
        }
    }

    # A Microsoft-signed redistributable the runner image already holds, at
    # least the runtime the build needs; never downloaded here.
    $cache = Join-Path $env:ProgramData 'Package Cache'
    # The newest VC_redist.<Name>.exe under the package cache of at least
    # the runtime the build needs, or $null.
    function Find-CachedRedistributable([string]$Name) {
        $found = New-Object Collections.Generic.List[object]
        foreach ($directory in @(Get-ChildItem -LiteralPath $cache -Directory -ErrorAction SilentlyContinue)) {
            $file = Join-Path $directory.FullName "VC_redist.$Name.exe"
            if (-not (Test-Path -LiteralPath $file -PathType Leaf)) { continue }
            $info = (Get-Item -LiteralPath $file).VersionInfo
            if ($info.FileMajorPart -gt $required.Major -or ($info.FileMajorPart -eq $required.Major -and $info.FileMinorPart -ge $required.Minor)) {
                $found.Add([pscustomobject]@{ File = $file; Version = [version]$info.FileVersion })
            }
        }
        if ($found.Count -eq 0) { return $null }
        return @($found | Sort-Object Version -Descending)[0]
    }
    $newest = Find-CachedRedistributable $Arch
    $noCached = "no VC_redist.$Arch.exe of $($required.Major).$($required.Minor) or later under $cache; the real package is checked by hand on a test machine"
    if (-not $newest) {
        Skip-Test 'the_rule_accepts_a_microsoft_redistributable_on_this_machine' $noCached
    } else {
        Invoke-Test 'the_rule_accepts_a_microsoft_redistributable_on_this_machine' {
            Say "  $($newest.File), version $($newest.Version), signed by $(Get-SignerName $newest.File)"
            $result = Invoke-VerifyOnly $newest.File -Setup $test.Setup
            Assert-RuntimeLine $result '^garim-runtime-copy: ok$'
            Assert-RuntimeLine $result '^garim-runtime-signature: ok$'
            Assert-RuntimeLine $result '^garim-runtime-identity: ok$'
        }
    }

    # A Microsoft redistributable with the test build's ExpectedSigner
    # naming someone else: the chain passes, the name does not. The name is
    # checked before the version resource (RuntimeIsMicrosofts), so a
    # package of any architecture serves when this one's is not cached.
    $signerCase = $newest
    if (-not $signerCase) {
        $signerCase = @(@('x64', 'x86', 'arm64') | Where-Object { $_ -ne $Arch } | ForEach-Object { Find-CachedRedistributable $_ } |
                Where-Object { $_ }) | Select-Object -First 1
    }
    if (-not $signerCase) {
        Skip-Test 'the_rule_refuses_a_microsoft_root_signer_of_another_name' "no VC_redist of $($required.Major).$($required.Minor) or later of any architecture under $cache"
    } else {
        Invoke-Test 'the_rule_refuses_a_microsoft_root_signer_of_another_name' {
            Say "  $($signerCase.File), version $($signerCase.Version)"
            $result = Invoke-VerifyOnly $signerCase.File @{ ExpectedSigner = 'Not Microsoft' } -Setup $test.Setup
            Assert-RuntimeLine $result '^garim-runtime-signature: not-microsoft \(the signer is not Microsoft Corporation\)$'
        }
    }

    # The -Only RuntimeRule mode on the same cached package. The two rows
    # above already apply the rule to this file; this one is for what they
    # do not: the mode compiles its test Setup from stand-in files with the
    # test hooks, which nothing else does, and it is run end to end (its
    # arguments, its no-Garim precondition, its exit code), as a run that
    # downloads the package Microsoft serves at that address and applies
    # Setup's rule to it would run it; a refusal there means Setup would
    # refuse Microsoft's own download for a user. So none of the three
    # is a duplicate of the others. It is started as a process of its own,
    # not called: a function called from here could read this function's
    # variables ($test, $required, $newest) and pass where the mode alone
    # would fail. Its own -OutDir keeps its numbered logs from overwriting
    # this run's; its lines are printed with a prefix, which also keeps its
    # ::group:: lines from closing this row's group. Besides its exit code
    # the row requires the rule's own lines from both of the mode's runs,
    # so a mode that ended 0 without applying the rule fails it.
    if (-not $newest) {
        Skip-Test 'the_runtime_rule_mode_checks_the_cached_package' $noCached
    } else {
        Invoke-Test 'the_runtime_rule_mode_checks_the_cached_package' {
            $modeOut = Join-Path $OutDir 'runtime-rule-mode'
            # The child's errors arrive on standard error, which must not
            # stop this script before they are printed.
            $ErrorActionPreference = 'Continue'
            $output = @(& (Get-Process -Id $PID).Path -NoProfile -NonInteractive -File $PSCommandPath -Arch $Arch `
                    -Only RuntimeRule -RuntimePackage $newest.File -OnnxRuntime $OnnxRuntime -OutDir $modeOut 2>&1 |
                    ForEach-Object { "$_" })
            $exit = $LASTEXITCODE
            $ErrorActionPreference = 'Stop'
            foreach ($line in $output) { Say "  mode: $line" }
            if ($exit -ne 0) { throw "the RuntimeRule mode exited $exit" }
            foreach ($pattern in 'garim-runtime-identity: ok$',
                'garim-runtime-signature: not-microsoft \(the signer is not Microsoft Corporation\)$') {
                if (@($output | Where-Object { $_ -match $pattern }).Count -eq 0) { throw "the RuntimeRule mode printed no line matching '$pattern'" }
            }
        }
    }

    # The -Only RuntimeAddress mode, on both runners (it needs no package):
    # its output is exactly one line, the address garim.iss names for this
    # architecture after the prefix a workflow would read it by. Started as a
    # process of its own, as the row above starts its mode.
    Invoke-Test 'the_runtime_address_mode_prints_one_line' -NoReset {
        $expected = "garim-runtime-address: $(Get-RuntimeAddress $Iss $Arch)"
        # The child's errors arrive on standard error, which must not stop
        # this script before they are printed.
        $ErrorActionPreference = 'Continue'
        $out = @(& (Get-Process -Id $PID).Path -NoProfile -NonInteractive -File $PSCommandPath -Arch $Arch `
                -Only RuntimeAddress -OutDir (Join-Path $OutDir 'runtime-address-mode') 2>&1 | ForEach-Object { "$_" })
        $exit = $LASTEXITCODE
        $ErrorActionPreference = 'Stop'
        foreach ($line in $out) { Say "  mode: $line" }
        if ($exit -ne 0) { throw "the RuntimeAddress mode exited $exit" }
        if ($out.Count -ne 1 -or $out[0] -cne $expected) { throw "the RuntimeAddress mode printed $($out.Count) line(s), not exactly '$expected'" }
    }

    # A redistributable of another architecture, Microsoft's and new enough:
    # refused by its version resource.
    $others = @(@('x86', 'x64', 'arm64') | Where-Object { $_ -ne $Arch } | ForEach-Object { Find-CachedRedistributable $_ } |
            Where-Object { $_ })
    if ($others.Count -eq 0) {
        Skip-Test 'the_rule_refuses_the_other_architecture' "no VC_redist of another architecture, $($required.Major).$($required.Minor) or later, under $cache"
    } else {
        $otherFile = $others[0].File
        Invoke-Test 'the_rule_refuses_the_other_architecture' {
            Say "  $otherFile, version $($others[0].Version)"
            $result = Invoke-VerifyOnly $otherFile -Setup $test.Setup
            Assert-RuntimeLine $result '^garim-runtime-signature: ok$'
            Assert-RuntimeLine $result '^garim-runtime-identity: not-the-redistributable \(another architecture\)$'
        }
    }

    # What the copy refuses, before any run directory is made. Each file is
    # this test's own, removed by its path afterwards.
    $copyCases = [ordered]@{
        'the_copy_refuses_a_file_with_two_links' = @('hardlink', 'it has more than one link')
        'the_copy_refuses_an_empty_file'         = @('empty', 'empty or larger than 64 MB')
        'the_copy_refuses_a_file_over_64_mb'     = @('large', 'empty or larger than 64 MB')
        'the_copy_refuses_a_symbolic_link'       = @('symlink', 'a reparse point or a directory')
    }
    foreach ($name in $copyCases.Keys) {
        $case = $copyCases[$name]
        Invoke-Test $name {
            $made = New-Object Collections.Generic.List[string]
            try {
                $source = Join-Path $OutDir "copy-case-$($case[0]).exe"
                if (Test-Path -LiteralPath $source) { throw "$source exists before the test" }
                switch ($case[0]) {
                    'hardlink' {
                        $target = Join-Path $OutDir 'copy-case-hardlink-target.exe'
                        Copy-Item -LiteralPath $unsigned -Destination $target
                        $made.Add($target)
                        New-Item -ItemType HardLink -Path $source -Target $target | Out-Null
                        $made.Add($source)
                        $links = @(& fsutil.exe hardlink list $source | Where-Object { $_ })
                        if ($links.Count -ne 2) { throw "the stand-in has $($links.Count) links, not 2" }
                    }
                    'empty' {
                        [IO.File]::WriteAllBytes($source, (New-Object byte[] 0))
                        $made.Add($source)
                        if ((Get-Item -LiteralPath $source).Length -ne 0) { throw 'the stand-in is not empty' }
                    }
                    'large' {
                        & fsutil.exe file createnew $source 67108865 | Out-Null
                        if ($LASTEXITCODE -ne 0) { throw "fsutil file createnew failed ($LASTEXITCODE)" }
                        $made.Add($source)
                        if ((Get-Item -LiteralPath $source).Length -ne 67108865) { throw 'the stand-in is not 64 MB and one byte' }
                    }
                    'symlink' {
                        $target = Join-Path $OutDir 'copy-case-symlink-target.exe'
                        Copy-Item -LiteralPath $unsigned -Destination $target
                        $made.Add($target)
                        New-Item -ItemType SymbolicLink -Path $source -Target $target | Out-Null
                        $made.Add($source)
                        if ((Get-Item -LiteralPath $source -Force).LinkType -ne 'SymbolicLink') { throw 'the stand-in is not a symbolic link' }
                    }
                }
                $result = Invoke-VerifyOnly $source -Setup $test.Setup
                Assert-RuntimeLine $result "^garim-runtime-copy: failed \($([regex]::Escape($case[1]))\)$"
                if (@($result.Lines | Where-Object { $_ -match '^garim-runtime-(signature|identity)' }).Count -gt 0) { throw 'the rule ran on a refused file' }
            } finally {
                # Links first, then what they point to: each by its own path.
                $made.Reverse()
                foreach ($path in $made) { Remove-Item -LiteralPath $path -Force }
            }
        }
    }

    # A signer named Microsoft Corporation under a root that is trusted on
    # this machine but is not Microsoft's: the test makes the root, puts it
    # into the machine's trusted roots and removes it, and both certificates,
    # in the finally. Only on a runner GitHub hosts, which is thrown away
    # after the job (a self-hosted runner sets GITHUB_ACTIONS too); never by
    # hand. A removal that fails fails the test.
    if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted') {
        Skip-Test 'a_microsoft_named_signer_under_another_trusted_root_is_not_run' 'it adds a trusted root to the machine: GitHub-hosted runners only'
    } else {
        Invoke-Test 'a_microsoft_named_signer_under_another_trusted_root_is_not_run' {
            $made = New-Object Collections.Generic.List[string]
            $trusted = ''
            try {
                $root = New-SelfSignedCertificate -Type Custom -Subject 'CN=Garim Test Root' -KeyUsage CertSign, CRLSign, DigitalSignature `
                    -TextExtension @('2.5.29.19={critical}{text}ca=1&pathlength=0') -CertStoreLocation 'Cert:\LocalMachine\My' `
                    -NotAfter (Get-Date).AddDays(2)
                $made.Add($root.Thumbprint)
                $leaf = New-SelfSignedCertificate -Type CodeSigningCert -Subject 'CN=Microsoft Corporation, O=Microsoft Corporation' `
                    -Signer $root -CertStoreLocation 'Cert:\LocalMachine\My' -NotAfter (Get-Date).AddDays(1)
                $made.Add($leaf.Thumbprint)
                $store = New-Object Security.Cryptography.X509Certificates.X509Store('Root', 'LocalMachine')
                $store.Open('ReadWrite')
                try {
                    # Recorded first: whatever stops the test after this
                    # line, the finally looks for the root.
                    $trusted = $root.Thumbprint
                    $store.Add((New-Object Security.Cryptography.X509Certificates.X509Certificate2(, $root.RawData)))
                } finally { $store.Close() }
                $signed = Join-Path $OutDir 'microsoft-named.exe'
                Copy-Item -LiteralPath $unsigned -Destination $signed -Force
                Set-AuthenticodeSignature -LiteralPath $signed -Certificate $leaf -HashAlgorithm SHA256 | Out-Null
                # The set-up did what the case needs: a valid signature whose
                # signer's display name is exactly Microsoft's.
                $status = (Get-AuthenticodeSignature -LiteralPath $signed).Status
                $name = Get-SignerName $signed
                if ($status -ne 'Valid' -or $name -cne 'Microsoft Corporation') { throw "the stand-in is $status, signed by '$name'" }
                $result = Invoke-VerifyOnly $signed -Setup $test.Setup
                Assert-RuntimeLine $result '^garim-runtime-signature: not-microsoft \(the chain does not end in Microsoft''s application root'
            } finally {
                $failures = New-Object Collections.Generic.List[string]
                if ($trusted) {
                    try {
                        $store = New-Object Security.Cryptography.X509Certificates.X509Store('Root', 'LocalMachine')
                        $store.Open('ReadWrite')
                        try {
                            foreach ($certificate in @($store.Certificates.Find('FindByThumbprint', $trusted, $false))) { $store.Remove($certificate) }
                            if (@($store.Certificates.Find('FindByThumbprint', $trusted, $false)).Count -ne 0) { $failures.Add('the test root is still trusted') }
                        } finally { $store.Close() }
                    } catch { $failures.Add("removing the test root failed: $($_.Exception.Message)") }
                }
                foreach ($thumbprint in $made) {
                    try {
                        Remove-Item -LiteralPath "Cert:\LocalMachine\My\$thumbprint" -DeleteKey -ErrorAction Stop
                    } catch { $failures.Add("removing certificate $thumbprint failed: $($_.Exception.Message)") }
                }
                if ($failures.Count -gt 0) { throw "CLEAN-UP FAILED, the machine keeps them: $($failures -join '; ')" }
            }
        }
    }

    Invoke-Test 'the_run_directory_has_the_install_directorys_rules_and_goes' {
        $result = Invoke-VerifyOnly $unsigned -Setup $test.Setup
        $paths = @($result.Lines | ForEach-Object { if ($_ -match '^garim-test-run-dir-path: (.+)$') { $Matches[1] } })
        $sddls = @($result.Lines | ForEach-Object { if ($_ -match '^garim-test-run-dir-sddl: (.+)$') { $Matches[1] } })
        if ($paths.Count -ne 1 -or $sddls.Count -ne 1) { throw 'the run directory was not logged once' }
        if ((Split-Path -Parent $paths[0]) -ne (Split-Path -Parent $InstallDir) -or
            (Split-Path -Leaf $paths[0]) -notmatch '^Garim Setup [0-9A-Fa-f]{16}$') { throw "the run directory is $($paths[0])" }
        $problem = & { . $CheckInstall; Get-AclProblem $sddls[0] }
        if ($problem) { throw "the run directory's rules: $problem" }
    }

    Invoke-Test 'setups_temporary_directory_lets_the_user_read_and_execute_only' {
        Set-RuntimePrefix $TestRuntimePrefix
        $run = Invoke-Setup $test.Setup
        Assert-Refused 'runtime-missing' $run
        $messages = Get-LogMessages $run.Log
        $sddls = @($messages | ForEach-Object { if ($_ -match '^garim-test-tmp-sddl: (.+)$') { $Matches[1] } })
        if ($sddls.Count -ne 1) { throw "expected one garim-test-tmp-sddl line, found $($sddls.Count)" }
        $sddl = $sddls[0]
        if (-not $sddl.StartsWith('O:BA')) { throw "{tmp}'s owner is not Administrators" }
        $flags = $sddl.Substring($sddl.IndexOf('D:') + 2)
        if ($flags.IndexOf('(') -ge 0) { $flags = $flags.Substring(0, $flags.IndexOf('(')) }
        if ($flags -notmatch 'P') { throw "{tmp}'s DACL is not protected" }
        $others = 0
        foreach ($entry in (Get-DaclEntries $sddl)) {
            $fields = $entry.Substring(1, $entry.Length - 2).Split(';')
            if ($fields[0] -eq 'D' -or $fields[5] -eq 'BA' -or $fields[5] -eq 'SY') { continue }
            $others++
            if ($fields[0] -ne 'A' -or @('0x1200a9', 'FRFX', 'FXFR', 'GRGX', 'GXGR') -notcontains $fields[2]) {
                throw "{tmp} grants another account more than read and execute (type $($fields[0]), rights $($fields[2]))"
            }
        }
        if ($others -eq 0) { throw "{tmp} has no entry for the user" }
    }

    # Both silent modes: /SILENT shows a progress window but asks nothing;
    # with /SUPPRESSMSGBOXES it ends by itself.
    Invoke-Test 'a_silent_run_never_downloads' {
        $listener = Start-LoopbackListener
        try {
            Assert-ListenerDetects $listener
            Set-RuntimePrefix $TestRuntimePrefix
            Set-Value '64' 'SOFTWARE\GarimTest' 'RuntimeUrl' $listener.Url 'String'
            foreach ($mode in '/VERYSILENT', '/SILENT') {
                $log = New-LogPath 'setup'
                $exit = Wait-Process2 $test.Setup @($mode, '/SUPPRESSMSGBOXES', '/NORESTART', "/LOG=`"$log`"") $SetupLimit "Setup $mode"
                Say "Setup ${mode}: exit $exit, log $log"
                $run = [pscustomobject]@{ ExitCode = $exit; Log = $log }
                Assert-Refused 'runtime-missing' $run
                Assert-LogHas $log '^\S+ \S+\s+garim-test-runtime-page: offered$'
                if (Test-ListenerHit $listener) { throw "a $mode run connected to the download address" }
                Assert-LogLacks $log 'Downloading temporary file'
                Assert-LogLacks $log 'garim-runtime-download'
                Assert-State Absent
            }
        } finally { Stop-LoopbackListener $listener }
    }

    # The decision to offer the runtime page, as the test build logs it
    # (in a silent run the page is never shown, so the line is what it
    # would decide). Offered only when the runtime is the one refusal.
    function Get-RuntimePageDecision($Run) {
        $messages = Get-LogMessages $Run.Log
        $values = @($messages | ForEach-Object { if ($_ -match '^garim-test-runtime-page: (.+)$') { $Matches[1] } })
        if ($values.Count -ne 1) { throw "expected one garim-test-runtime-page line in $($Run.Log), found $($values.Count)" }
        return $values[0]
    }

    Invoke-Test 'the_runtime_page_is_offered_when_the_runtime_alone_is_missing' {
        Set-RuntimePrefix $TestRuntimePrefix
        $run = Invoke-Setup $test.Setup
        Assert-Refused 'runtime-missing' $run
        if ((Get-RuntimePageDecision $run) -ne 'offered') { throw 'the page would not be offered' }
    }

    # The one garim-test-does-page line of $Run's log: the language's name
    # and the length of the page's text.
    function Get-DoesPageLine($Run) {
        $messages = Get-LogMessages $Run.Log
        $values = @($messages | ForEach-Object { if ($_ -match '^garim-test-does-page: (.+)$') { $Matches[1] } })
        if ($values.Count -ne 1) { throw "expected one garim-test-does-page line in $($Run.Log), found $($values.Count)" }
        return $values[0]
    }

    # The page that says what Setup does, in each language: the test build
    # logs the length of its text with '|' for each line end, also in a
    # silent run, which has no page. The expected length is that language's
    # five sentences as the generator reads them, four '||' and one '|',
    # and the privacy statement's address as garim.iss defines it. English
    # text in another language's run, or a sentence left out, gives another
    # length (for a language whose sentences are as long as the English
    # ones, only the logged name tells them apart);
    # their order is held by installer_scripts.tests.ps1. The run is refused
    # for the runtime, so it installs nothing.
    Invoke-Test 'the_page_text_is_each_languages_own' {
        $defines = @((Read-SourceLines $Iss) | ForEach-Object { [regex]::Match($_.Trim(), '^#define PrivacyAddress "([^"]+)"$') } |
                Where-Object { $_.Success })
        if ($defines.Count -ne 1) { throw "expected one #define PrivacyAddress in $Iss, found $($defines.Count)" }
        $address = $defines[0].Groups[1].Value
        foreach ($language in (Get-SetupLanguages)) {
            $fluent = Join-Path $Repository "i18n\$($language.Tag)\installer.ftl"
            $sentences = Read-InstallerMessages (Read-SourceLines $fluent) $fluent
            $expected = 9 + $address.Length
            foreach ($key in 'files', 'camera', 'remove', 'update', 'privacy') { $expected += $sentences["installer-does-$key"].Length }
            Set-RuntimePrefix $TestRuntimePrefix
            $run = Invoke-Setup $test.Setup -Extra @("/LANG=$($language.Name)")
            Assert-Refused 'runtime-missing' $run
            Assert-State Absent
            $logged = Get-DoesPageLine $run
            if ($logged -cne "$($language.Name) $expected") { throw "the $($language.Name) run logged '$logged', not '$($language.Name) $expected'" }
        }
    }

    # Setup shows no language dialog, so a language Inno Setup stored at an
    # earlier install is not the user's choice: with UsePreviousLanguage=no
    # every run follows Windows. What this machine's Windows gives is read
    # first, from a run without /LANG= on a machine with no Garim, so the
    # test assumes no language of the runner's; then Garim is installed with
    # /LANG=ko, and a run without /LANG= must take the first run's language
    # again (with yes it would take ko). The two runs without /LANG= are
    # refused for the runtime.
    Invoke-Test 'setup_follows_windows_and_not_an_earlier_install' {
        Set-RuntimePrefix $TestRuntimePrefix
        $fresh = Invoke-Setup $test.Setup
        Assert-Refused 'runtime-missing' $fresh
        Assert-State Absent
        $system = (Get-DoesPageLine $fresh).Split(' ')[0]
        if ($system -ceq 'ko') { throw "this machine's Windows gives Setup ko itself: an install with /LANG=ko cannot be told apart" }
        Set-RuntimePrefix $RealRuntimePrefix
        Assert-ExitCode 0 (Invoke-Setup $test.Setup -Extra @('/LANG=ko'))
        Set-RuntimePrefix $TestRuntimePrefix
        $run = Invoke-Setup $test.Setup
        Assert-Refused 'runtime-missing' $run
        $language = (Get-DoesPageLine $run).Split(' ')[0]
        if ($language -cne $system) { throw "after an install with /LANG=ko a run without /LANG= took '$language', not this Windows' '$system'" }
        Assert-ExitCode 0 (Invoke-Uninstall)
        Assert-State Absent
    }

    Invoke-Test 'the_runtime_page_is_not_offered_before_a_downgrade' {
        Set-RuntimePrefix $RealRuntimePrefix
        Assert-ExitCode 0 (Invoke-Setup $higher.Setup)
        Set-RuntimePrefix $TestRuntimePrefix
        $run = Invoke-Setup $lower.Setup
        Assert-Refused 'runtime-missing' $run
        if ((Get-RuntimePageDecision $run) -ne 'not-offered') { throw 'the page would be offered to a run that will refuse the downgrade' }
    }

    Invoke-Test 'the_runtime_page_is_not_offered_before_a_refused_directory' {
        New-Item -ItemType Directory -Path $InstallDir | Out-Null
        & icacls.exe $InstallDir /grant '*S-1-5-32-545:(OI)(CI)M' | Out-Null
        if ($LASTEXITCODE -ne 0) { throw "icacls /grant failed ($LASTEXITCODE)" }
        Set-RuntimePrefix $TestRuntimePrefix
        $run = Invoke-Setup $test.Setup
        Assert-Refused 'acl' $run
        if ((Get-RuntimePageDecision $run) -ne 'not-offered') { throw 'the page would be offered to a run that will refuse the directory' }
    }

    # A release build does not read VerifyOnly: with it set, it installs and
    # logs no copy and no test line. (A silent release run with the runtime
    # present never reaches the signer check, so ExpectedSigner cannot be
    # proven here; the script-text test
    # the_test_hook_values_are_read_only_in_test_builds holds every test
    # value, ExpectedSigner among them, to test builds.)
    Invoke-Test 'a_release_build_reads_no_verify_only' {
        Set-Value '64' 'SOFTWARE\GarimTest' 'VerifyOnly' $unsigned 'String'
        $run = Invoke-Setup $release.Setup
        Assert-ExitCode 0 $run
        Assert-LogLacks $run.Log 'garim-runtime-copy'
        Assert-LogLacks $run.Log 'garim-test-'
        Assert-State Installed $release.Version $release.FileList
    }

    # What the page does after Microsoft's installer exits, by its code and
    # the runtime check that follows; Microsoft's installer is not started
    # (RuntimeInstallerExitCode stands in for it).
    Invoke-Test 'the_page_follows_the_installers_exit_code' {
        $rows = @(
            @(0, $true, 'done'), @(3010, $true, 'done-restart'), @(1641, $true, 'done-restart'), @(1638, $true, 'done'),
            @(1618, $false, 'again'), @(1602, $false, 'again'), @(1638, $false, 'failed'), @(1603, $false, 'failed'),
            @(0, $false, 'failed'), @(1618, $true, 'done'), @(1602, $true, 'done'), @(1603, $true, 'done'),
            @(3010, $false, 'failed'), @(1641, $false, 'failed'))
        foreach ($row in $rows) {
            Remove-Key '32' $TestRuntimePrefix
            Remove-Key '64' $TestRuntimePrefix
            Set-RuntimePrefix $TestRuntimePrefix
            if ($row[1]) { foreach ($v in '32', '64') { Set-TestRuntime $v $Arch $required.Major $required.Minor } }
            $result = Invoke-VerifyOnly $unsigned @{ RuntimeInstallerExitCode = $row[0] } -Setup $test.Setup
            $outcome = @($result.Lines | ForEach-Object { if ($_ -match '^garim-test-outcome: (.+)$') { $Matches[1] } })
            $state = if ($row[1]) { 'present' } else { 'missing' }
            if (($outcome -join '|') -ne $row[2]) { throw "exit $($row[0]) with the runtime $state gave '$($outcome -join '|')', not '$($row[2])'" }
        }
    }
}

# Before any mode, so a wrong rule ends the script before anything is
# deleted.
Assert-DeletableKeyPathRule

$failed = 0
try {
    switch ($Only) {
        'RuntimeOnRunner' { Invoke-RuntimeOnRunner }
        'Compile' { Invoke-CompileTests; $failed = Write-Summary }
        'RuntimeAddress' { Say "garim-runtime-address: $(Get-RuntimeAddress $Iss $Arch)" }
        'RuntimeRule' {
            # As the full run takes ONNX Runtime.
            if (-not $OnnxRuntime) { $OnnxRuntime = $env:GARIM_INSTALLER_ORT_DIR }
            # Setup is given the path through the registry, so it must not
            # depend on this shell's current location.
            $RuntimePackage = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($RuntimePackage)
            # -NoReset: a reset would uninstall a Garim before the mode's
            # own precondition could refuse the machine.
            Invoke-Test 'the_rule_accepts_the_package_and_refuses_it_for_another_signer_name' -NoReset {
                Test-RuntimePackage $RuntimePackage (Join-Path $OutDir 'runtime-rule') (Get-RuleRuntimeMin)
            }
            $failed = Write-Summary
        }
        default { Invoke-FullRun; $failed = Write-Summary }
    }
} finally {
    if (-not $Only) { Reset-Machine }
}
if ($failed -gt 0) { exit 1 }
exit 0
