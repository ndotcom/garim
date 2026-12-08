# SPDX-License-Identifier: GPL-3.0-or-later
#
# Parses the script of each step of ci.yml and release.yml whose shell is
# named `pwsh` or `powershell`, by the step's own `shell:` or its job's
# `defaults.run.shell` (no workflow-level defaults exist), so that a script
# that cannot parse fails on every pull request, not when its step first
# runs. A step with no shell named is not parsed, though Windows runners run
# it under pwsh (today those are single commands). PowerShell 7's parser
# reads the `powershell` steps too. PowerShell 7 has no YAML reader, so this
# reads the two files by their indentation: jobs at 2 spaces, steps at
# `      - `, step keys at 8. Each `${{ ... }}` becomes a placeholder word.
# Prints file, step and each error, and the number of steps parsed per file;
# exit 1 on any error or on a file with no such step.
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$failed = $false
foreach ($file in '.github/workflows/ci.yml', '.github/workflows/release.yml') {
    $lines = @(Get-Content (Join-Path $PSScriptRoot "../$file")) + 'end:'
    $jobShell = $null; $step = $null; $parsed = 0; $bad = 0
    for ($i = 0; $i -lt $lines.Count; $i++) {
        $line = $lines[$i]
        if ($line -match '^ {0,5}\S' -or $line -match '^      - ') {
            if ($step -and $step.Run -and ($step.Shell ?? $jobShell) -in 'pwsh', 'powershell') {
                $parsed++
                $text = $step.Run -replace '\$\{\{.*?\}\}', 'GARIM_EXPR'
                $errors = $null
                [void][System.Management.Automation.Language.Parser]::ParseInput($text, [ref]$null, [ref]$errors)
                foreach ($e in $errors) { Write-Output "FAILED: ${file}: step '$($step.Name)': line $($e.Extent.StartLineNumber): $($e.Message)"; $failed = $true; $bad++ }
            }
            $step = if ($line -match '^      - ') { @{ Name = $null; Shell = $null; Run = $null } } else { $null }
            if ($line -match '^ {0,2}\S') { $jobShell = $null }
        }
        if (-not $step) { if ($line -match '^        shell: (\S+)') { $jobShell = $Matches[1] }; continue }
        if ($line -notmatch '^(      - |        )(\S.*)$') { continue }
        $key = $Matches[2]
        if ($key -match '^name: (.*)$') { $step.Name = $Matches[1] }
        elseif ($key -match '^shell: (\S+)') { $step.Shell = $Matches[1] }
        elseif ($key -match '^run: ([|>])[-+]?\s*$') {
            # ponytail: a `>` block is joined with spaces, without YAML's
            # finer folding rules; no pwsh step uses one today.
            $sep = if ($Matches[1] -eq '|') { "`n" } else { ' ' }
            $block = @(); while ($i + 1 -lt $lines.Count -and $lines[$i + 1] -match '^(\s*$| {9})') { $i++; $block += $lines[$i] }
            $step.Run = ($block | ForEach-Object { $_ -replace '^ {10}', '' }) -join $sep
        }
        elseif ($key -match '^run: (.*)$') { $step.Run = $Matches[1] }
    }
    if ($parsed -eq 0) { Write-Output "FAILED: ${file}: no PowerShell step found, so this check parsed nothing"; $failed = $true }
    elseif ($bad -eq 0) { Write-Output "ok: ${file}: $parsed step(s) parse" }
}
if ($failed) { exit 1 }
exit 0
