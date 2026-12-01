# SPDX-License-Identifier: GPL-3.0-or-later
#
# Registers or removes Garim Camera DLLs with the filter's own
# DllRegisterServer, as an installer would, and prints the registry keys of
# both views afterwards. Needs an elevated shell (the keys are in HKLM).
#
#   scripts/register.ps1 -Install -Dll <dll>[,<dll>...]
#   scripts/register.ps1 -Remove  -Dll <dll>[,<dll>...]
#   scripts/register.ps1 -Query
#   scripts/register.ps1 -SwapX64 -Dll <x64 dll> -Restore <arm64x dll> -Run <exe> [-RunArgs ...]
#   scripts/register.ps1 -InprocPath <dll> -Clsid <clsid>
#
# Each DLL goes to the regsvr32 of its own architecture: an x86 DLL to
# SysWOW64\regsvr32 (it writes the 32-bit view, WOW6432Node), any other to
# System32\regsvr32 (the 64-bit view). -SwapX64 is for Windows on ARM only:
# it registers the x64 DLL in place of the Arm64X one (they share the CLSID
# and the 64-bit view), runs one program, and in all cases registers the
# Arm64X DLL again.
#
# Spike part 2: -Clsid picks the class whose keys are shown and changed
# (default part 1's; the variants' CLSIDs are in src/identity.h; required
# with -InprocPath).
# -InprocPath overwrites the default value of that class's InprocServer32
# key in the 64-bit view, after regsvr32 has registered it through the
# Arm64X forwarder (whose call reaches the ARM64 target, which writes its
# own path); the value it replaces is printed first, and the key must
# already have a default value (regsvr32 ran), else nothing is written.
[CmdletBinding(DefaultParameterSetName = 'Query')]
param(
    [Parameter(ParameterSetName = 'Install', Mandatory)][switch]$Install,
    [Parameter(ParameterSetName = 'Remove', Mandatory)][switch]$Remove,
    [Parameter(ParameterSetName = 'Query')][switch]$Query,
    [Parameter(ParameterSetName = 'Swap', Mandatory)][switch]$SwapX64,
    [Parameter(ParameterSetName = 'Install', Mandatory)]
    [Parameter(ParameterSetName = 'Remove', Mandatory)]
    [Parameter(ParameterSetName = 'Swap', Mandatory)]
    [string[]]$Dll,
    [Parameter(ParameterSetName = 'Swap', Mandatory)][string]$Restore,
    [Parameter(ParameterSetName = 'Swap', Mandatory)][string]$Run,
    [Parameter(ParameterSetName = 'Swap')][string[]]$RunArgs = @(),
    [Parameter(ParameterSetName = 'Inproc', Mandatory)][string]$InprocPath,
    [Parameter(ParameterSetName = 'Inproc', Mandatory)]
    [Parameter(ParameterSetName = 'Install')]
    [Parameter(ParameterSetName = 'Remove')]
    [Parameter(ParameterSetName = 'Query')]
    [Parameter(ParameterSetName = 'Swap')]
    [ValidatePattern('^\{[0-9A-Fa-f-]{36}\}$')][string]$Clsid = '{BD570375-D715-4A48-BE3A-45C3C14A4FC7}'
)
$ErrorActionPreference = 'Stop'

$VideoInputCategory = '{860BB310-5D01-11d0-BD3B-00A0C911CE86}'

function Test-Elevated {
    $identity = [Security.Principal.WindowsIdentity]::GetCurrent()
    ([Security.Principal.WindowsPrincipal]$identity).IsInRole(
        [Security.Principal.WindowsBuiltInRole]::Administrator)
}

# The PE header's machine field: 0x14C x86, 0x8664 x64, 0xAA64 ARM64 or Arm64X.
function Get-Machine([string]$Path) {
    $stream = [IO.File]::OpenRead($Path)
    try {
        $reader = [IO.BinaryReader]::new($stream)
        $stream.Position = 0x3C
        $stream.Position = $reader.ReadInt32() + 4
        return $reader.ReadUInt16()
    } finally {
        $stream.Dispose()
    }
}

function Invoke-Regsvr32([string]$Path, [switch]$Unregister) {
    $full = (Resolve-Path $Path).Path
    $machine = Get-Machine $full
    $exe = if ($machine -eq 0x14C) { "$env:SystemRoot\SysWOW64\regsvr32.exe" } else { "$env:SystemRoot\System32\regsvr32.exe" }
    $arguments = @('/s')
    if ($Unregister) { $arguments += '/u' }
    $arguments += "`"$full`""
    $process = Start-Process -FilePath $exe -ArgumentList $arguments -Wait -PassThru -NoNewWindow
    $verb = if ($Unregister) { 'remove' } else { 'install' }
    Write-Output ("regsvr32 {0} {1} (machine 0x{2:X4}, {3}): exit {4}" -f $verb, $full, $machine, $exe, $process.ExitCode)
    if ($process.ExitCode -ne 0) { throw "regsvr32 failed with exit $($process.ExitCode) for $full" }
}

function Show-Keys {
    # reg.exe writes "unable to find" to stderr for an absent key; under
    # 'Stop', Windows PowerShell would turn that into a terminating error.
    $ErrorActionPreference = 'Continue'
    foreach ($view in '64', '32') {
        foreach ($key in "HKLM\SOFTWARE\Classes\CLSID\$Clsid",
                         "HKLM\SOFTWARE\Classes\CLSID\$VideoInputCategory\Instance\$Clsid") {
            Write-Output "reg query $key /s /reg:$view"
            $out = & reg.exe query $key /s "/reg:$view" 2>&1
            if ($LASTEXITCODE -eq 0) { $out | Where-Object { $_ -ne '' } | ForEach-Object { "    $_" } } else { Write-Output '    (absent)' }
        }
    }
}

if ($PSCmdlet.ParameterSetName -ne 'Query' -and -not (Test-Elevated)) {
    throw 'register.ps1 must run elevated: the filter registers under HKLM'
}

function Set-InprocPath([string]$Path) {
    $full = (Resolve-Path $Path).Path
    $key = "HKLM\SOFTWARE\Classes\CLSID\$Clsid\InprocServer32"
    $ErrorActionPreference = 'Continue'
    $before = & reg.exe query $key /ve /reg:64 2>&1
    if ($LASTEXITCODE -ne 0) { throw "$key has no default value in the 64-bit view: register the forwarder first" }
    Write-Output "before: $($before -join ' ')"
    & reg.exe add $key /ve /t REG_SZ /d $full /f /reg:64
    if ($LASTEXITCODE -ne 0) { throw "reg add $key failed ($LASTEXITCODE)" }
}

switch ($PSCmdlet.ParameterSetName) {
    'Install' { foreach ($d in $Dll) { Invoke-Regsvr32 $d } }
    'Remove' { foreach ($d in $Dll) { Invoke-Regsvr32 $d -Unregister } }
    'Inproc' { Set-InprocPath $InprocPath }
    'Swap' {
        try {
            Invoke-Regsvr32 $Dll[0]
            Show-Keys
            & $Run @RunArgs
            Write-Output "$Run exit $LASTEXITCODE"
        } finally {
            Invoke-Regsvr32 $Restore
        }
    }
}
Show-Keys
