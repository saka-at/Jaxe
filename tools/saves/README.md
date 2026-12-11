# The saves catalogue

Saves are never in the release zip (`tools/package/package.ps1` refuses a `saves` folder). The launcher offers
them for download instead, from one release of this repository kept for saves alone:

- **Tag:** `saves-1` (`launcher/src-tauri/src/savecat.rs`, `TAG`). It is a **prerelease** marked not latest, so
  the updater (which reads `/releases/latest`) never takes it for a ViCity release. **It must stay a prerelease:**
  if `saves-1` ever becomes the latest release, the updater reports "no package" to every player until it is fixed.
- **Assets:** `saves.json` (the manifest) and one `<id>.zip` per save.
- **Where they go:** the install's `saves\presets\<id>.zip`, kept only if its size and SHA-256 are the manifest's
  (written as `.part` first, deleted on any mismatch). **Load preset** lists them; Tune can play on one
  (`--save <id>`); the Benchmark plays on `chapter-3-car-service`.
- **Trust:** the manifest is trusted because this repository serves it over HTTPS (GitHub's hosts only, each
  redirect checked), the same trust the updater gives a release's checksums. A zip is trusted only through the
  manifest's SHA-256.
- **In the launcher:** Saves › **Saves to download** (Download / Downloaded / Remove), the Benchmark's card
  (**Download** when its save is missing), Tune's dialog (which save to play on). With no release, no manifest or
  an empty one, the Benchmark's card says the save is not available yet; offline, a plain message with Try again.
- **Without a window:** `vicity.exe --benchmark` without the save says how to get it and ends with 3;
  `vicity.exe --benchmark --download-save` downloads it first.

## The manifest (`vicity-saves/1`)

```json
{
  "schema": "vicity-saves/1",
  "benchmark": "chapter-3-car-service",
  "saves": [
    {
      "id": "chapter-3-car-service",
      "file": "chapter-3-car-service.zip",
      "size": 479647,
      "sha256": "230cbbe2ae83e64501eaafc85b86e16ef1dd7c3417749311a2f9ee6958a4e822",
      "name": { "en": "Chapter 3: Car Service", "de": "Kapitel 3: Fahrdienst" },
      "description": { "en": "The Benchmark's save: the city at night, 70% of the story." }
    }
  ]
}
```

- `id`: lower-case letters, digits, `-` and `_` (up to 64). `file` is always `<id>.zip`.
- `size` (bytes, at most 1 GiB) and `sha256` (hex) are the zip's.
- `name` and `description` by language code (`en`, `es`, `pt`, `fr`, `ru`, `de`, `tr`, `zh-Hans`, `zh-Hant`, `ko`,
  `ja`); the player's language, else English, else the id.
- `benchmark`: the id of the Benchmark's save. It must be `chapter-3-car-service`, the save `scenarios/bench.scenario` names.
- One entry that is not well formed refuses the whole manifest (a mistake shows; it is not half used).

## Making one

1. Put the zips in a folder, each named `<id>.zip`. A zip holds the story's slots only (`SARC<n>~...` folders,
   at any depth), never the player's profile (`Player~...`, `SettingsProfileSettings~...`): the script refuses one
   that has it.
2. Optionally, beside a zip, `<id>.json` with its names and line:
   `{ "name": { "en": "Chapter 3: Car Service" }, "description": { "en": "The Benchmark's save." } }`.
3. Write the manifest:

   ```powershell
   powershell -NoProfile -ExecutionPolicy Bypass -File tools\saves\make-manifest.ps1 -Folder D:\saves-1 -Benchmark chapter-3-car-service
   ```

4. Try it before publishing: `VICITY_SAVES_DIR` makes the launcher read that folder instead of the release.

   ```powershell
   $env:VICITY_SAVES_DIR = 'D:\saves-1'; & '<install>\vicity.exe'
   ```

## Publishing (the owner)

```powershell
# Once: the release, as a prerelease that is never "latest".
gh release create saves-1 -R saka-at/vicity --prerelease --latest=false --title "ViCity saves" `
  --notes "Saves for the launcher (Saves to download, Tune, the Benchmark). Not a ViCity release."
# The zips and the manifest.
gh release upload saves-1 D:\saves-1\chapter-3-car-service.zip D:\saves-1\saves.json -R saka-at/vicity
```

Adding a save: put its zip in the folder, run the script again, then upload the new zip and the new manifest
(`--clobber` replaces the manifest):

```powershell
gh release upload saves-1 D:\saves-1\prologue.zip D:\saves-1\saves.json --clobber -R saka-at/vicity
```

Withdrawing a save: take its zip out of the folder, run the script again, upload the manifest **first** (so no
launcher is offered a zip that is gone), then delete the zip:

```powershell
gh release upload saves-1 D:\saves-1\saves.json --clobber -R saka-at/vicity
gh release delete-asset saves-1 prologue.zip -R saka-at/vicity -y
```

Players keep a save they downloaded until they remove it (Saves › Saves to download › Remove).

Do not change the contents of `chapter-3-car-service.zip` once it is published: Benchmark reports name the save by id and
SHA-256 (`scenario.save_id`, `scenario.save_sha256`), and a different save makes results incomparable. A changed
zip under the same id shows as not downloaded to players who have the old one (its hash no longer matches), but
the Benchmark runs on whichever `chapter-3-car-service.zip` the install has.
