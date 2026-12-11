<#
.SYNOPSIS
    Checks that the classic launcher (release\vicity.ps1) starts no game while a Tune or Benchmark of vicity.exe that
    was cut short waits to be put back (data\vicity-tune\journal.json): Play, -NoGui and the gate's runs all go
    through Test-Ready.

.DESCRIPTION
    Test-Ready is taken out of vicity.ps1 by its parser (the script itself is not run) and used on an install made
    under %TEMP%, with Show-Msg answered here. Exit code 0: every case holds. Windows PowerShell 5.1 or PowerShell 7.
#>
$ErrorActionPreference = 'Stop'
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$script = Join-Path $here '..\..\release\vicity.ps1'
$tokens = $null; $errors = $null
$ast = [Management.Automation.Language.Parser]::ParseFile((Resolve-Path $script), [ref]$tokens, [ref]$errors)
if ($errors.Count) { throw "vicity.ps1 does not parse: $($errors[0].Message)" }
$f = $ast.Find({ param($n) $n -is [Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -eq 'Test-Ready' }, $true)
if (-not $f) { throw 'vicity.ps1 has no Test-Ready' }
. ([scriptblock]::Create($f.Extent.Text))

$failed = 0
function Check($what, $ok) {
    if ($ok) { Write-Host "ok   $what" } else { Write-Host "FAIL $what"; $script:failed++ }
}
# What the window would have shown, and the game folder check (the install's own is not what is tested here).
$script:said = @()
function Show-Msg($text, $buttons = 'OK', $icon = 'Information') { $script:said += [string]$text; 'OK' }
function Set-Title($dir) { $true }

$Root = Join-Path $env:TEMP "vicity-pending-ps-$PID"
if (Test-Path -LiteralPath $Root) { Remove-Item -LiteralPath $Root -Recurse -Force }
$game = Join-Path $Root 'game'
New-Item -ItemType Directory -Force (Join-Path $Root 'bin'), $game, (Join-Path $Root 'data\vicity-tune') | Out-Null
$Exe = Join-Path $Root 'bin\vicity-engine.exe'
[IO.File]::WriteAllText($Exe, 'engine')
$GameExeName = 'title.exe'
[IO.File]::WriteAllText((Join-Path $game $GameExeName), 'game')
$s = @{ GameDir = $game }
$journal = Join-Path $Root 'data\vicity-tune\journal.json'
try {
    # A put-back waits: no game, and the player is told to start vicity.exe once.
    [IO.File]::WriteAllText($journal, '{"entries":[]}')
    $script:said = @()
    Check 'journal: refused' (-not (Test-Ready $s))
    Check 'journal: one message' ($script:said.Count -eq 1)
    Check 'journal: says to start vicity.exe' ($script:said[0] -match 'Start vicity\.exe once')
    # The game running is not asked about (and not ended) while it waits.
    Check 'journal: nothing else asked' (-not ($script:said -match 'already running'))
    # Put back (no journal): the other checks decide again.
    Remove-Item -LiteralPath $journal -Force
    $script:said = @()
    if (-not @(Get-Process vicity-engine, jaxe -ErrorAction SilentlyContinue)) {
        Check 'no journal: ready' (Test-Ready $s)
        Check 'no journal: nothing said' ($script:said.Count -eq 0)
    } else {
        Write-Host 'skip no journal: a game runs on this PC (Test-Ready would offer to end it)'
    }
    Remove-Item -LiteralPath $Exe -Force
    $script:said = @()
    Check 'no engine: refused' (-not (Test-Ready $s))
    Check 'no engine: its own message' ($script:said[0] -match 'vicity-engine\.exe is missing')
} finally {
    Remove-Item -LiteralPath $Root -Recurse -Force -ErrorAction SilentlyContinue
}
if ($failed) { Write-Host "$failed failed"; exit 1 }
Write-Host 'all ok'
