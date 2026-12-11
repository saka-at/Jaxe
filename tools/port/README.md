# Porting upstream patches

Upstream (JaxeMaster/Jaxe) names its code `crates/jaxe-*`, `apps/jaxe`, `jaxe_...` and `JAXE_...`; this tree
renamed them to `vicity` (`crates/vicity-*`, `apps/vicity`, `vicity_...`, `VICITY_...`). `port.ps1` rewrites a
patch made against upstream to this tree's names, so that `git am` or `git apply` can take it:

```powershell
git -C <upstream clone> format-patch -1 <commit> --stdout > up.patch
powershell -File tools\port\port.ps1 up.patch > ported.patch
git am -3 ported.patch          # or: git apply -3 ported.patch
```

It renames the paths of the patch and the lines of its hunks by the same rules the rename used (the shader
translator's files with their letter case kept, upstream's frozen key sources not at all), and leaves the names
that kept their old form (the shader cache's own file names, upstream's credit). A hunk that touches code changed
here since needs `-3` (a three-way merge) or a hand, as any patch would.

`test.ps1` checks it on upstream's commit `3d60060` (in this tree's history): ported, its engine hunks fit the tree
as the rename left it. It needs the full history (not a shallow clone).
