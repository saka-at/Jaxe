<#
.SYNOPSIS
    Checks the classic launcher's take-over of the player's folder from its name before the rename to ViCity
    (release\vicity.ps1 Get-UserItem, Update-OldNames) against the cases the engine's own rule is tested with
    (crates\vicity-core\src\renamed.rs, launcher\src-tauri\src\names.rs).

.DESCRIPTION
    The functions are taken out of vicity.ps1 by its parser (the script itself is not run) and used on folders under
    %TEMP%. Exit code 0: every case holds. Windows PowerShell 5.1 or PowerShell 7.
#>
$ErrorActionPreference = 'Stop'
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$script = Join-Path $here '..\..\release\vicity.ps1'
$tokens = $null; $errors = $null
$ast = [Management.Automation.Language.Parser]::ParseFile((Resolve-Path $script), [ref]$tokens, [ref]$errors)
if ($errors.Count) { throw "vicity.ps1 does not parse: $($errors[0].Message)" }
foreach ($name in 'Find-UserItem', 'Add-MovedLine', 'Get-UserItem', 'Update-OldNames', 'Merge-Tree') {
    $f = $ast.Find({ param($n) $n -is [Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -eq $name }, $true)
    if (-not $f) { throw "vicity.ps1 has no $name" }
    . ([scriptblock]::Create($f.Extent.Text))
}

$failed = 0
function Check($what, $ok) {
    if ($ok) { Write-Host "ok   $what" } else { Write-Host "FAIL $what"; $script:failed++ }
}
function New-Base($name) {
    $p = Join-Path $env:TEMP "vicity-renamed-ps-$name-$PID"
    if (Test-Path -LiteralPath $p) { Remove-Item -LiteralPath $p -Recurse -Force }
    New-Item -ItemType Directory -Force $p | Out-Null
    $p
}
function Put($path, $text) {
    New-Item -ItemType Directory -Force (Split-Path $path) | Out-Null
    [IO.File]::WriteAllText($path, $text)
}
function Is-Link($path) {
    $i = Get-Item -LiteralPath $path -Force -ErrorAction SilentlyContinue
    $i -and [bool]($i.Attributes -band [IO.FileAttributes]::ReparsePoint)
}

$saved = $env:LOCALAPPDATA
try {
    # Only the old one: moved (not copied), listed, a junction left at its old place.
    $b = New-Base 'old-only'; $env:LOCALAPPDATA = $b
    Put "$b\jaxe\cache\shaders\ab\entry" 'translated'
    $got = Get-UserItem 'cache'
    Check 'old only: the new place' ($got -eq "$b\vicity\cache")
    Check 'old only: moved whole' ((Get-Content -LiteralPath "$b\vicity\cache\shaders\ab\entry" -Raw) -eq 'translated')
    Check 'old only: a junction at the old place' (Is-Link "$b\jaxe\cache")
    Check 'old only: found through the junction' ((Get-Content -LiteralPath "$b\jaxe\cache\shaders\ab\entry" -Raw) -eq 'translated')
    Check 'old only: listed' ((Get-Content -LiteralPath "$b\vicity\moved-from-jaxe.txt") -contains 'cache')
    Check 'old only: asked again, the same' ((Get-UserItem 'cache') -eq "$b\vicity\cache")

    # Only the new one, or neither: the new place, nothing made at the old one.
    $b = New-Base 'new-only'; $env:LOCALAPPDATA = $b
    Put "$b\vicity\mods\a.asi" 'mod'
    Check 'new only' ((Get-UserItem 'mods') -eq "$b\vicity\mods")
    Check 'new only: nothing at the old place' (-not (Test-Path -LiteralPath "$b\jaxe\mods"))
    Check 'neither' ((Get-UserItem 'data') -eq "$b\vicity\data")
    Check 'neither: listed, so an old one made later does not take its place' ((Get-Content -LiteralPath "$b\vicity\moved-from-jaxe.txt") -contains 'data')
    $b2 = New-Base 'nothing'; $saved2 = $env:LOCALAPPDATA; $env:LOCALAPPDATA = $b2
    Check 'nothing at all: the new place' ((Get-UserItem 'cache') -eq "$b2\vicity\cache")
    Put "$b2\jaxe\cache\x" 'old'
    Check 'nothing at all, an old one later: still the new place' ((Get-UserItem 'cache') -eq "$b2\vicity\cache")
    $env:LOCALAPPDATA = $saved2
    Check 'new only: listed now' ((Get-Content -LiteralPath "$b\vicity\moved-from-jaxe.txt") -contains 'mods')
    # An old one made later (an older install) does not take the place of the new one in use.
    Put "$b\jaxe\mods\b.asi" 'old'
    Check 'new only, an old one later: still the new one' ((Get-UserItem 'mods') -eq "$b\vicity\mods")
    Check 'new only, an old one later: left alone' (Test-Path "$b\jaxe\mods\b.asi")

    # Both, the new one not ours: the old one where it is, both left alone. Both, ours moved before: the new one.
    $b = New-Base 'both'; $env:LOCALAPPDATA = $b
    Put "$b\jaxe\cache\mine" 'old'; Put "$b\vicity\cache\theirs" 'foreign'
    Check 'both: the old one' ((Get-UserItem 'cache') -eq "$b\jaxe\cache")
    Check 'both: neither touched' ((Test-Path "$b\jaxe\cache\mine") -and (Test-Path "$b\vicity\cache\theirs") -and -not (Is-Link "$b\jaxe\cache"))
    Add-Content -LiteralPath "$b\vicity\moved-from-jaxe.txt" -Value 'data'
    Put "$b\jaxe\data\fresh" 'x'; Put "$b\vicity\data\moved" 'y'
    Check 'both, listed: the new one' ((Get-UserItem 'data') -eq "$b\vicity\data")

    # Cut after the rename (before the list and the junction): the new place has it all.
    $b = New-Base 'cut'; $env:LOCALAPPDATA = $b
    Put "$b\vicity\cache\entry" 'moved'
    Check 'cut after the move' ((Get-UserItem 'cache') -eq "$b\vicity\cache")

    # Cut after the rename, then an older install made the old place again: the move begun settles it, ours.
    $b = New-Base 'cut-remade'; $env:LOCALAPPDATA = $b
    Put "$b\vicity\cache\big" 'moved'; Put "$b\vicity\moved-from-jaxe.txt" "moving cache`r`n"; Put "$b\jaxe\cache\small" 'fresh'
    Check 'cut, old place made again: the new one' ((Get-UserItem 'cache') -eq "$b\vicity\cache")
    Check 'cut, old place made again: listed now' ((Get-Content -LiteralPath "$b\vicity\moved-from-jaxe.txt") -contains 'cache')
    Check 'cut, old place made again: both left whole' (((Get-Content -LiteralPath "$b\vicity\cache\big" -Raw) -eq 'moved') -and ((Get-Content -LiteralPath "$b\jaxe\cache\small" -Raw) -eq 'fresh') -and -not (Is-Link "$b\jaxe\cache"))
    # Cut before the rename: the old one whole, moved now.
    Put "$b\jaxe\mods\m.asi" 'mod'; Add-Content -LiteralPath "$b\vicity\moved-from-jaxe.txt" -Value 'moving mods'
    Check 'cut before the move: moved now' (((Get-UserItem 'mods') -eq "$b\vicity\mods") -and (Test-Path "$b\vicity\mods\m.asi"))
    # A move begun and not made (noted so), another program's folder at the new place later: not ours.
    $b = New-Base 'stayed'; $env:LOCALAPPDATA = $b
    Put "$b\vicity\moved-from-jaxe.txt" "moving cache`r`nstayed cache`r`n"
    Put "$b\jaxe\cache\mine" 'old'; Put "$b\vicity\cache\theirs" 'foreign'
    Check 'begun, not made: the old one' ((Get-UserItem 'cache') -eq "$b\jaxe\cache")
    # The rename of this start failed and another program made the new place meanwhile: the move's own 'moving'
    # line does not make that one ours.
    $b = New-Base 'failed-other-new'; $env:LOCALAPPDATA = $b
    Put "$b\jaxe\cache\mine" 'old'; Put "$b\vicity\moved-from-jaxe.txt" "moving cache`r`n"; Put "$b\vicity\cache\theirs" 'foreign'
    Check 'failed move, a new one made meanwhile: the old one' ((Find-UserItem $b 'cache' "$b\vicity\cache" "$b\jaxe\cache" -NotBegun) -eq "$b\jaxe\cache")
    Check 'failed move, a new one made meanwhile: not listed' (-not ((Get-Content -LiteralPath "$b\vicity\moved-from-jaxe.txt") -contains 'cache'))
    $b = New-Base 'stayed2'; $env:LOCALAPPDATA = $b
    # The old folder in use (held open without sharing delete): used where it is, noted as not made.
    Put "$b\jaxe\data\x" 'old'
    $hold = [IO.File]::Open("$b\jaxe\data\x", 'Open', 'Read', 'Read')
    try { $got = Get-UserItem 'data' } finally { $hold.Dispose() }
    $lines = @(Get-Content -LiteralPath "$b\vicity\moved-from-jaxe.txt")
    Check 'in use: the old one' ($got -eq "$b\jaxe\data")
    Check 'in use: noted begun, then not made' ((($lines -join '|') -like '*moving data|stayed data*') -and -not ($lines -contains 'data'))

    # The new place cannot be made (vicity is a file): the old one used where it is.
    $b = New-Base 'blocked'; $env:LOCALAPPDATA = $b
    Put "$b\jaxe\cache\entry" 'kept'; Put "$b\vicity" 'not a folder'
    Check 'blocked: the old one' ((Get-UserItem 'cache') -eq "$b\jaxe\cache")
    Check 'blocked: left whole' (((Get-Content -LiteralPath "$b\jaxe\cache\entry" -Raw) -eq 'kept') -and -not (Is-Link "$b\jaxe\cache"))

    # A file gets its new name and keeps the old one; a new one that is there is never replaced.
    $b = New-Base 'file'; $env:LOCALAPPDATA = $b
    Put "$b\jaxe\bindings.ini" 'W=Forward'
    Check 'file: the new name' ((Get-UserItem 'bindings.ini') -eq "$b\vicity\bindings.ini")
    Check 'file: both names read it' (((Get-Content -LiteralPath "$b\vicity\bindings.ini" -Raw) -eq 'W=Forward') -and ((Get-Content -LiteralPath "$b\jaxe\bindings.ini" -Raw) -eq 'W=Forward'))
    Check 'file: listed' ((Get-Content -LiteralPath "$b\vicity\moved-from-jaxe.txt") -contains 'bindings.ini')
    Put "$b\jaxe\x.ini" 'old'; Put "$b\vicity\x.ini" 'new'
    Check 'file, both not ours: the old one, neither replaced' (((Get-UserItem 'x.ini') -eq "$b\jaxe\x.ini") -and ((Get-Content -LiteralPath "$b\vicity\x.ini" -Raw) -eq 'new'))

    # The junction left by the move, pointing to nothing (the new folder deleted since): never moved.
    $b = New-Base 'dangling'; $env:LOCALAPPDATA = $b
    Put "$b\jaxe\cache\entry" 'x'
    [void](Get-UserItem 'cache')
    Remove-Item -LiteralPath "$b\vicity" -Recurse -Force
    Check 'dangling: still a link at the old place' (Is-Link "$b\jaxe\cache")
    Check 'dangling: the new place' ((Get-UserItem 'cache') -eq "$b\vicity\cache")
    Check 'dangling: nothing moved there' (-not (Get-Item -LiteralPath "$b\vicity\cache" -Force -ErrorAction SilentlyContinue))

    # A link of the player's own at the old place, a leftover not ours at the new one: the player's.
    $b = New-Base 'own-link'; $env:LOCALAPPDATA = $b
    Put "$b\D\cache\entry" 'far'
    New-Item -ItemType Directory -Force "$b\jaxe" | Out-Null
    New-Item -ItemType Junction -Path "$b\jaxe\cache" -Target "$b\D\cache" | Out-Null
    Put "$b\vicity\cache\leftover" 'x'
    Check "own link: the player's" ((Get-UserItem 'cache') -eq "$b\jaxe\cache")

    # An install's cache\ that is the junction to the shared cache: a merge through it deletes nothing.
    $b = New-Base 'merge-link'
    Put "$b\shared\shaders\ab\entry" 'kept'
    New-Item -ItemType Directory -Force "$b\install" | Out-Null
    New-Item -ItemType Junction -Path "$b\install\cache" -Target "$b\shared" | Out-Null
    $merged = Merge-Tree "$b\install\cache" "$b\shared" $true
    Check 'merge through a link: the cache kept' ((Get-Content -LiteralPath "$b\shared\shaders\ab\entry" -Raw) -eq 'kept')
    Check 'merge through a link: told it was not moved' ($merged -eq $false)
    New-Item -ItemType Directory -Force "$b\other\shaders" | Out-Null
    New-Item -ItemType Junction -Path "$b\other\shaders\ab" -Target "$b\shared\shaders\ab" | Out-Null
    [void](Merge-Tree "$b\other" "$b\shared" $true)
    Check 'merge of a folder with a link in it: the cache kept' ((Get-Content -LiteralPath "$b\shared\shaders\ab\entry" -Raw) -eq 'kept')
    Check 'merge of a folder with a link in it: the folder holding the link kept' (Is-Link "$b\other\shaders\ab")
    # An entry that cannot move (in use), deeper down: kept where it is with the folders above it, told so.
    $b = New-Base 'merge-held'
    Put "$b\shared\shaders\ab\entry" 'kept'
    Put "$b\install\cache\shaders\ab\held" 'in use'; Put "$b\install\cache\shaders\ab\free" 'moves'
    $hold = [IO.File]::Open("$b\install\cache\shaders\ab\held", 'Open', 'Read', 'Read')
    try { $merged = Merge-Tree "$b\install\cache" "$b\shared" $true } finally { $hold.Dispose() }
    Check 'merge with an entry in use: told not all moved' ($merged -eq $false)
    Check 'merge with an entry in use: it stays where it was' ((Get-Content -LiteralPath "$b\install\cache\shaders\ab\held" -Raw) -eq 'in use')
    Check 'merge with an entry in use: the rest moved' ((Get-Content -LiteralPath "$b\shared\shaders\ab\free" -Raw) -eq 'moves')
    Check 'merge, all moved: told so, the source gone' ((Merge-Tree "$b\install\cache" "$b\shared" $true) -and -not (Test-Path "$b\install\cache"))

    # The install: jaxe.ini taken over, old programs gone once their successors are there.
    $Root = New-Base 'install'
    $Ini = Join-Path $Root 'vicity.ini'
    Put "$Root\jaxe.ini" "Profile=Ultra`r`n"; Put "$Root\jaxe.ps1" 'old'; Put "$Root\jaxe.ico" 'old'; Put "$Root\jaxe Launcher.cmd" 'old'
    Put "$Root\bin\jaxe.exe" 'old'; Put "$Root\vicity.ps1" 'new'; Put "$Root\vicity.ico" 'new'
    Update-OldNames
    Check 'install: settings taken over' (((Get-Content -LiteralPath $Ini -Raw) -eq "Profile=Ultra`r`n") -and -not (Test-Path "$Root\jaxe.ini"))
    Check 'install: old icon gone, old .cmd kept' (-not (Test-Path "$Root\jaxe.ico") -and ((Get-Content -LiteralPath "$Root\jaxe Launcher.cmd" -Raw) -eq 'old'))
    # jaxe.ps1 starts vicity.ps1 now, with the very text names.rs writes (OLD_SCRIPT_TEXT).
    $rs = [IO.File]::ReadAllText((Join-Path $here '..\src-tauri\src\names.rs'))
    $m = [regex]::Match($rs, 'pub const OLD_SCRIPT_TEXT: &str = "((?:[^"\\]|\\.)*)"')
    $want = $m.Groups[1].Value.Replace('\r', "`r").Replace('\n', "`n")
    Check 'install: jaxe.ps1 the same as names.rs writes' ($m.Success -and ([IO.File]::ReadAllText("$Root\jaxe.ps1") -ceq $want))
    Put "$Root\vicity.ps1" 'param([switch]$NoGui) "started vicity.ps1 NoGui=$NoGui"'
    $out = & powershell -NoProfile -ExecutionPolicy Bypass -File "$Root\jaxe.ps1" -NoGui
    Check 'install: jaxe.ps1 starts vicity.ps1' ($out -eq 'started vicity.ps1 NoGui=True')
    Check 'install: the new .cmd starts vicity.ps1' ((Get-Content -LiteralPath "$Root\ViCity Launcher.cmd" -Raw) -match '%~dp0vicity\.ps1')
    Check 'install: an old engine stays until its successor is there' (Test-Path "$Root\bin\jaxe.exe")
    Put "$Root\jaxe.ini" "Profile=Low end`r`n"
    Update-OldNames
    Check 'install: both settings files: vicity.ini counts' (((Get-Content -LiteralPath $Ini -Raw) -eq "Profile=Ultra`r`n") -and (Test-Path "$Root\jaxe.ini"))

    # Before vicity.ps1 is there (the package not put over it yet, or cut short): nothing of the old one changes.
    $Root = New-Base 'install-early'
    $Ini = Join-Path $Root 'vicity.ini'
    Put "$Root\jaxe.ini" 'Profile=Ultra'; Put "$Root\jaxe.ps1" 'old'; Put "$Root\bin\jaxe.exe" 'old'
    Update-OldNames
    Check 'install, no vicity.ps1 yet: left as it is' ((Test-Path "$Root\jaxe.ini") -and -not (Test-Path $Ini) -and ((Get-Content -LiteralPath "$Root\jaxe.ps1" -Raw) -eq 'old'))
} finally {
    $env:LOCALAPPDATA = $saved
    Get-ChildItem -LiteralPath $env:TEMP -Filter "vicity-renamed-ps-*-$PID" -Directory -ErrorAction SilentlyContinue | Remove-Item -Recurse -Force -ErrorAction SilentlyContinue
}
if ($failed) { Write-Host "renamed: $failed failed"; exit 1 }
Write-Host 'renamed: every case holds'
