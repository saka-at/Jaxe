<#
.SYNOPSIS
    Rewrites a patch made against upstream (JaxeMaster/Jaxe: crates\jaxe-*, apps\jaxe, jaxe_..., JAXE_...) to this
    tree's names after the rename to ViCity, for git apply or git am.

.DESCRIPTION
        git -C <upstream clone> format-patch -1 <commit> --stdout > up.patch
        powershell -File tools\port\port.ps1 up.patch > ported.patch
        git am -3 ported.patch            (or: git apply -3 ported.patch)

    The patch is read from the file given (or the pipeline) and written to the output. Its paths and the lines of
    its hunks are renamed by the rules the rename itself used:
      - paths: crates\jaxe-* , apps\jaxe , tools\jaxe-* , release\jaxe.ps1/.ico , .jaxe-root;
      - lines: jaxe.exe -> vicity-engine.exe, jaxe.ps1/.ini/.ico/.log -> vicity.*, JAXE_ -> VICITY_, jaxe_/jaxe- ->
        vicity_/vicity-, Jaxe -> ViCity, other jaxe -> vicity;
      - the shader translator's own files (crates\jaxe-shader\src, crates\jaxe-gpu\src\shader_cache.rs): every
        jaxe/Jaxe/JAXE the same way, letter case kept (the cache key reads them back, key_sources.rs);
      - crates\jaxe-shader\key-sources\** (upstream's texts, frozen): paths only, lines as they are.
    Lines naming what kept its old name are left as they are (the cache's own names such as jaxe-image-*.dll and
    "jaxe dstorage", upstream's credit, the relay's client name); a hunk that touches such a line, or code changed
    here since, needs git's three-way merge (-3) or a hand.

    The commit message and author are kept. Windows PowerShell 5.1 or PowerShell 7.
#>
[CmdletBinding()]
param(
    # The patch to rewrite (git format-patch or git diff output). Else the pipeline.
    [Parameter(Position = 0)][string]$Path,
    [Parameter(ValueFromPipeline = $true)][string]$InputLine
)
begin {
    $ErrorActionPreference = 'Stop'
    $lines = New-Object Collections.Generic.List[string]
    # Upstream's names that the rename left as they were (as the rename's own list).
    $Protect = 'JaxeMaster|jaxe-amd|md_str\("jaxe"\)|b"jaxe|s!\("jaxe"\)|Jaxe v20\d\d|as in Jaxe\b|[Jj]axe fork|fork of Jaxe|jaxe/main|jaxe-launcher/|X-Jaxe-Tester|jaxe Launcher\.cmd|jaxe-image-|jaxe compile quarantine|jaxe-copy\.txt|jaxe-reports\.workers\.dev'
    $Cli = '(run|translate|precompile|write-dump|nv-profile|zip-logs|inspect|census|config|lib-exports|shader-info)\b'

    function Convert-PortPath([string]$p) {
        $p = $p -creplace '(^|/)crates/jaxe-', '$1crates/vicity-'
        $p = $p -creplace '(^|/)apps/jaxe/', '$1apps/vicity/'
        $p = $p -creplace '(^|/)tools/jaxe-', '$1tools/vicity-'
        $p = $p -creplace '(^|/)release/jaxe\.(ps1|ico)$', '$1release/vicity.$2'
        $p = $p -creplace '(^|/)\.jaxe-root$', '$1.vicity-root'
        $p
    }
    function Get-PortKind([string]$p) {
        if ($p -cmatch '^crates/jaxe-shader/key-sources/') { return 'frozen' }
        if ($p -cmatch '^crates/jaxe-shader/src/' -or $p -ceq 'crates/jaxe-gpu/src/shader_cache.rs') { return 'key' }
        'general'
    }
    function Convert-PortCommon([string]$s) {
        $s = $s.Replace('jaxe.exe', 'vicity-engine.exe')
        $s = $s -creplace ('\bjaxe ' + $Cli), 'vicity-engine $1'
        $s.Replace('vicity\jaxe-gate', 'vicity\vicity-gate')
    }
    function Convert-PortLine([string]$s, [string]$kind) {
        if ($kind -eq 'frozen' -or $s -notmatch 'jaxe' -or $s -cmatch $Protect) { return $s }
        $s = Convert-PortCommon $s
        if ($kind -eq 'key') { return $s.Replace('jaxe', 'vicity').Replace('Jaxe', 'ViCity').Replace('JAXE', 'VICITY') }
        $s = $s.Replace('Get-Process jaxe', 'Get-Process vicity-engine').Replace('name = "jaxe",', 'name = "vicity-engine",')
        foreach ($n in 'ps1', 'ico', 'ini', 'log') { $s = $s.Replace("jaxe.$n", "vicity.$n") }
        $s = $s.Replace('.jaxe-root', '.vicity-root').Replace('JAXE_', 'VICITY_').Replace('jaxe_', 'vicity_').Replace('jaxe-', 'vicity-')
        $s = $s -creplace 'Jaxe(?=[A-Za-z0-9_])', 'Vicity'
        $s = $s.Replace('Jaxe', 'ViCity').Replace('JAXE', 'VICITY')
        # A lone "jaxe": a name in code or a path (vicity), else the product in prose (ViCity).
        [regex]::Replace($s, 'jaxe', [Text.RegularExpressions.MatchEvaluator] {
                param($m)
                $t = $m.Result('$_')
                $p = if ($m.Index -gt 0) { $t[$m.Index - 1] } else { ' ' }
                $e = $m.Index + 4
                $n = if ($e -lt $t.Length) { $t[$e] } else { ' ' }
                $n2 = if ($e + 1 -lt $t.Length) { $t[$e + 1] } else { ' ' }
                if ('\/%.-_"`@$:{['.Contains([string]$p) -or [char]::IsLetterOrDigit($p) -or '\/-_"`:]}'.Contains([string]$n) -or
                    [char]::IsLetterOrDigit($n) -or ($n -eq '.' -and [char]::IsLetterOrDigit($n2))) { 'vicity' } else { 'ViCity' }
            })
    }
}
process { if (-not $Path -and $null -ne $InputLine) { $lines.Add($InputLine) } }
end {
    if ($Path) { $text = [IO.File]::ReadAllText((Resolve-Path -LiteralPath $Path).Path) } else { $text = ($lines -join "`n") + "`n" }
    $nl = if ($text.Contains("`r`n")) { "`r`n" } else { "`n" }
    $kind = 'general'
    $inHunk = $false
    $out = New-Object Text.StringBuilder
    $all = $text -split "`r?`n"
    if ($all.Count -and $all[-1] -eq '') { $all = $all[0..($all.Count - 2)] }
    foreach ($l in $all) {
        if ($l -cmatch '^diff --git a/(\S+) b/(\S+)$') {
            $kind = Get-PortKind $Matches[2]; $inHunk = $false
            $l = "diff --git a/$(Convert-PortPath $Matches[1]) b/$(Convert-PortPath $Matches[2])"
        } elseif ($l -cmatch '^(---|\+\+\+) ([ab])/(.+)$') {
            $l = "$($Matches[1]) $($Matches[2])/$(Convert-PortPath $Matches[3])"
        } elseif ($l -cmatch '^(rename|copy) (from|to) (.+)$') {
            $l = "$($Matches[1]) $($Matches[2]) $(Convert-PortPath $Matches[3])"
        } elseif ($l -cmatch '^@@ ') {
            $inHunk = $true
        } elseif ($inHunk -and $l -cmatch '^[ +-]') {
            $l = $l.Substring(0, 1) + (Convert-PortLine $l.Substring(1) $kind)
        } elseif ($l -ceq '-- ') {
            $inHunk = $false
        } elseif (-not $inHunk -and $l -cmatch '^ (\S+)( +\|.*)$') {
            # The message's diffstat.
            $l = " $(Convert-PortPath $Matches[1])$($Matches[2])"
        }
        [void]$out.Append($l).Append($nl)
    }
    $o = [Console]::Out
    $o.Write($out.ToString())
}
