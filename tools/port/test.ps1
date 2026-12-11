<#
.SYNOPSIS
    Checks port.ps1 on a real upstream commit in this tree's history: 3d60060 (upstream's "jaxe v2026.12.08.3
    (AMD)": crates\jaxe-gpu\src\antilag.rs, dlssfg.rs and release\jaxe.ps1, with JAXE_AL2_FG and jaxe_tracy).

.DESCRIPTION
    The commit is ported and must then fit the tree as the rename left it (the commit "Rename jaxe to vicity inside
    the files"): its engine hunks taken back out of that tree (git apply -R --check, in an index of its own; the
    working tree is not touched). release\jaxe.ps1 is left out: the launcher changed after that commit, before the
    rename. Needs the full history (not a shallow clone). Exit code 0: it fits.
#>
$ErrorActionPreference = 'Stop'
$repo = (git -C $PSScriptRoot rev-parse --show-toplevel).Trim()
$commit = '3d60060'
$renamed = (git -C $repo log --format=%H -1 --grep '^Rename jaxe to vicity inside the files').Trim()
if (-not $renamed) { throw 'the rename commit is not in this history' }
$tmp = Join-Path $env:TEMP "vicity-port-test-$PID"
New-Item -ItemType Directory -Force $tmp | Out-Null
try {
    $up = Join-Path $tmp 'up.patch'; $ported = Join-Path $tmp 'ported.patch'
    $text = git -C $repo format-patch -1 $commit --stdout
    [IO.File]::WriteAllText($up, (($text -join "`n") + "`n"))
    $out = & powershell -NoProfile -ExecutionPolicy Bypass -File (Join-Path $PSScriptRoot 'port.ps1') $up
    [IO.File]::WriteAllText($ported, (($out -join "`n") + "`n"))
    $p = [IO.File]::ReadAllText($ported)
    $failed = 0
    foreach ($want in 'diff --git a/crates/vicity-gpu/src/antilag.rs b/crates/vicity-gpu/src/antilag.rs', 'VICITY_AL2_FG', 'vicity_tracy::zone!', 'diff --git a/release/vicity.ps1') {
        if (-not $p.Contains($want)) { Write-Host "FAIL the ported patch has no $want"; $failed++ }
    }
    foreach ($gone in 'crates/jaxe-', 'JAXE_AL2_FG', 'jaxe_tracy') {
        if ($p.Contains($gone)) { Write-Host "FAIL the ported patch still has $gone"; $failed++ }
    }
    # Taken back out of the renamed tree: every engine hunk fits it, line for line.
    $env:GIT_INDEX_FILE = Join-Path $tmp 'index'
    git -C $repo read-tree $renamed
    git -C $repo apply --cached --check -R --exclude=release/vicity.ps1 $ported
    if ($LASTEXITCODE) { Write-Host 'FAIL the ported hunks do not fit the renamed tree'; $failed++ }
    if ($failed) { exit 1 }
    Write-Host "port: $commit fits the renamed tree"
} finally {
    Remove-Item env:GIT_INDEX_FILE -ErrorAction SilentlyContinue
    Remove-Item -LiteralPath $tmp -Recurse -Force -ErrorAction SilentlyContinue
}
