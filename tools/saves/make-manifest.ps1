<#
.SYNOPSIS
    Writes the saves catalogue's manifest (saves.json, schema vicity-saves/1) for a folder of save zips, as the
    launcher reads it (launcher\src-tauri\src\savecat.rs). See tools\saves\README.md.

.DESCRIPTION
    Each <id>.zip in -Folder is one save: <id> is lower-case letters, digits, '-' and '_' (up to 64), and is what the
    launcher, Tune's --save and the Benchmark's report call it. Beside a zip, an optional <id>.json gives its names
    and a line about it by language code:
        { "name": { "en": "Chapter 3: Car Service", "de": "Kapitel 3: Fahrdienst" }, "description": { "en": "The Benchmark's save." } }
    Each zip must hold the story's slots (SARC<n>~... folders); one that also holds the player's profile
    (Player~..., SettingsProfileSettings~...) is refused: a save to share has none.

.PARAMETER Folder
    The folder with the zips (and their .json files). The manifest is written there as saves.json.

.PARAMETER Benchmark
    The id of the Benchmark's save (the scenario's: chapter-3-car-service). Leave it out for a catalogue without one.

.EXAMPLE
    powershell -NoProfile -ExecutionPolicy Bypass -File tools\saves\make-manifest.ps1 -Folder D:\saves-1 -Benchmark chapter-3-car-service
#>
param(
    [Parameter(Mandatory = $true)][string]$Folder,
    [string]$Benchmark = ''
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.IO.Compression.FileSystem
$Folder = (Resolve-Path -LiteralPath $Folder).Path
$zips = @(Get-ChildItem -LiteralPath $Folder -Filter '*.zip' -File | Sort-Object Name)
if (-not $zips) { throw "No .zip in $Folder" }
$saves = @()
foreach ($z in $zips) {
    $id = [IO.Path]::GetFileNameWithoutExtension($z.Name)
    if ($id -cnotmatch '^[a-z0-9_-]{1,64}$' -or $z.Name -cne "$id.zip") {
        throw "$($z.Name): name it <id>.zip, the id in lower-case letters, digits, - and _ (up to 64)"
    }
    $archive = [IO.Compression.ZipFile]::OpenRead($z.FullName)
    try {
        $parts = @($archive.Entries | ForEach-Object { $_.FullName -split '[\\/]' })
    } finally { $archive.Dispose() }
    if (-not ($parts | Where-Object { $_ -match '^SARC\d+~' })) { throw "$($z.Name): no story slot (SARC<n>~...) in it" }
    $profile = $parts | Where-Object { $_ -match '^(Player~|SettingsProfileSettings~)' } | Select-Object -First 1
    if ($profile) { throw "$($z.Name): it holds the player's profile ($profile); zip the SARC<n>~ folders only" }
    $name = [ordered]@{ en = $id }
    $description = [ordered]@{}
    $side = Join-Path $Folder "$id.json"
    if (Test-Path -LiteralPath $side) {
        $j = [IO.File]::ReadAllText($side) | ConvertFrom-Json
        if ($j.name) { $name = [ordered]@{}; foreach ($p in $j.name.PSObject.Properties) { $name[$p.Name] = [string]$p.Value } }
        if ($j.description) { foreach ($p in $j.description.PSObject.Properties) { $description[$p.Name] = [string]$p.Value } }
    }
    $saves += [ordered]@{
        id          = $id
        file        = $z.Name
        size        = $z.Length
        sha256      = (Get-FileHash -LiteralPath $z.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
        name        = $name
        description = $description
    }
}
if ($Benchmark -and -not ($saves | Where-Object { $_.id -ceq $Benchmark })) { throw "-Benchmark ${Benchmark}: no $Benchmark.zip in $Folder" }
$manifest = [ordered]@{
    schema    = 'vicity-saves/1'
    benchmark = if ($Benchmark) { $Benchmark } else { $null }
    saves     = $saves
}
$out = Join-Path $Folder 'saves.json'
[IO.File]::WriteAllText($out, ($manifest | ConvertTo-Json -Depth 6), (New-Object Text.UTF8Encoding $false))
Write-Host "$out : $($saves.Count) save(s)$(if ($Benchmark) { ", the Benchmark's: $Benchmark" })"
