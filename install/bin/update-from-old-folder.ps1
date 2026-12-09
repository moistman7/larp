# Brings what is yours from an older Larp folder into this one, so a new FULL zip extracted to a new
# folder starts with your saves, settings, game folder and shader cache. Started by
# update-from-old-folder.cmd in this package's folder. Nothing of the old folder is deleted, except
# that its cache\ is MOVED here when you pick Move.
#
# What comes over:
#   data\          saves and settings.ini (copied; the old folder keeps its copy)
#   cache\         shader and pipeline cache (moved, or copied if you pick Copy)
#   game-dir.txt   where your game is
#   controls.ini   your key bindings (only when this folder has none)
#   options.ini    frame rate and stream budget (only when every line is still understood)
#   mods\, mfg\    (only when this folder has none)
#
# Usage: update-from-old-folder.cmd                    (looks for old Larp folders, asks)
#        update-from-old-folder.cmd -From "D:\Old\Larp" [-Mode Move|Copy] [-Yes]
param([string]$From, [ValidateSet('', 'Move', 'Copy')][string]$Mode = '', [switch]$Yes)
$ErrorActionPreference = 'Stop'
$here = (Resolve-Path (Split-Path -Parent $PSScriptRoot)).Path.TrimEnd('\')

function Test-LarpFolder([string]$d) {
    (Test-Path -LiteralPath (Join-Path $d 'bin\larp.exe')) -and (
        (Test-Path -LiteralPath (Join-Path $d 'cache')) -or (Test-Path -LiteralPath (Join-Path $d 'data')) -or
        (Test-Path -LiteralPath (Join-Path $d 'game-dir.txt')))
}
function Get-Size([string]$d) {
    if (-not (Test-Path -LiteralPath $d)) { return 0 }
    $s = (Get-ChildItem -LiteralPath $d -Recurse -File -Force -ErrorAction SilentlyContinue | Measure-Object Length -Sum).Sum
    if ($s) { [int64]$s } else { 0 }
}
function Test-Empty([string]$d) {
    -not (Test-Path -LiteralPath $d) -or -not (Get-ChildItem -LiteralPath $d -Force -ErrorAction SilentlyContinue | Select-Object -First 1)
}
function Format-GB([int64]$b) { '{0:N1} GB' -f ($b / 1GB) }
function Read-Answer([string]$q, [string]$default) {
    if ($Yes) { return $default }
    $a = Read-Host $q
    if ([string]::IsNullOrWhiteSpace($a)) { $default } else { $a.Trim() }
}
function Invoke-Robocopy([string]$src, [string]$dst, [string[]]$extra) {
    & robocopy.exe $src $dst /E /R:1 /W:1 /NFL /NDL /NJH /NJS /NP @extra | Out-Null
    if ($LASTEXITCODE -ge 8) { throw "copying $src to $dst failed (robocopy exit $LASTEXITCODE)" }
}

Write-Host ''
Write-Host 'Larp: bring saves, settings and shader cache over from an older Larp folder'
Write-Host "This folder: $here"
Write-Host ''

# Which old folder.
if ($From) {
    $old = (Resolve-Path -LiteralPath $From).Path.TrimEnd('\')
    if (-not (Test-LarpFolder $old)) { throw "$old is no Larp folder (no bin\larp.exe with cache\, data\ or game-dir.txt)" }
} else {
    $roots = @((Split-Path -Parent $here))
    $gp = Split-Path -Parent (Split-Path -Parent $here)
    if ($gp) { $roots += $gp }
    foreach ($k in 'Desktop', 'MyDocuments') { $roots += [Environment]::GetFolderPath($k) }
    $roots += (Join-Path $env:USERPROFILE 'Downloads')
    $found = @{}
    foreach ($r in $roots | Where-Object { $_ -and (Test-Path -LiteralPath $_) } | Select-Object -Unique) {
        $dirs = @(Get-Item -LiteralPath $r) + @(Get-ChildItem -LiteralPath $r -Directory -Depth 2 -Force -ErrorAction SilentlyContinue)
        foreach ($d in $dirs) {
            $p = $d.FullName.TrimEnd('\')
            if ($p -ieq $here -or $found.ContainsKey($p.ToLowerInvariant())) { continue }
            if (Test-LarpFolder $p) { $found[$p.ToLowerInvariant()] = $d }
        }
    }
    $list = @($found.Values | Sort-Object { $t = Join-Path $_.FullName 'data'; if (Test-Path -LiteralPath $t) { (Get-Item -LiteralPath $t).LastWriteTime } else { $_.LastWriteTime } } -Descending)
    if ($list.Count -eq 0) {
        Write-Host 'No older Larp folder was found next to this one, on the Desktop, in Documents or in Downloads.'
        Write-Host 'Pick it in the window that opens (the folder that has bin\larp.exe in it).'
        Add-Type -AssemblyName System.Windows.Forms
        $dlg = New-Object System.Windows.Forms.FolderBrowserDialog
        $dlg.Description = 'Pick your OLD Larp folder (the one with bin\larp.exe, cache and data in it)'
        if ($dlg.ShowDialog() -ne [System.Windows.Forms.DialogResult]::OK) { Write-Host 'Nothing picked; nothing changed.'; exit 1 }
        $old = $dlg.SelectedPath.TrimEnd('\')
        if (-not (Test-LarpFolder $old)) { throw "$old is no Larp folder (no bin\larp.exe with cache\, data\ or game-dir.txt)" }
    } else {
        Write-Host 'Older Larp folders found (newest first):'
        for ($i = 0; $i -lt $list.Count; $i++) {
            $p = $list[$i].FullName
            $ver = ''
            $b = Join-Path $p 'BUILD.txt'
            if (Test-Path -LiteralPath $b) { $ver = (Get-Content -LiteralPath $b -TotalCount 1) }
            $saves = if (Test-Path -LiteralPath (Join-Path $p 'data')) { 'saves/settings' } else { 'no data' }
            $cache = if (Test-Path -LiteralPath (Join-Path $p 'cache')) { 'cache' } else { 'no cache' }
            Write-Host ("  [{0}] {1}   ({2}; {3}; {4})" -f ($i + 1), $p, $ver, $saves, $cache)
        }
        $n = Read-Answer "Which one? Type its number and press Enter (Enter = 1)" '1'
        $k = 0
        if (-not [int]::TryParse($n, [ref]$k) -or $k -lt 1 -or $k -gt $list.Count) { Write-Host 'No such number; nothing changed.'; exit 1 }
        $old = $list[$k - 1].FullName.TrimEnd('\')
    }
}
if ($old -ieq $here) { throw 'that is this folder: pick the OLD one' }

# Neither copy of larp may be running.
$running = Get-Process larp -ErrorAction SilentlyContinue | Where-Object {
    $_.Path -and ($_.Path.StartsWith($old + '\', 'OrdinalIgnoreCase') -or $_.Path.StartsWith($here + '\', 'OrdinalIgnoreCase')) }
if ($running) { throw 'larp is still running from one of the two folders: close the game first' }

$oldCache = Join-Path $old 'cache'; $newCache = Join-Path $here 'cache'
$oldData = Join-Path $old 'data'; $newData = Join-Path $here 'data'
$sameDrive = ([IO.Path]::GetPathRoot($old)) -ieq ([IO.Path]::GetPathRoot($here))
$cacheSize = Get-Size $oldCache

Write-Host ''
Write-Host "From: $old"
Write-Host "To:   $here"
if (Test-Path -LiteralPath $oldData) { Write-Host '  data\        saves and settings.ini   (copied: the old folder keeps them too)' }
if (Test-Path -LiteralPath $oldCache) { Write-Host ("  cache\       shader cache, {0}" -f (Format-GB $cacheSize)) }
foreach ($f in 'game-dir.txt', 'controls.ini', 'options.ini') { if (Test-Path -LiteralPath (Join-Path $old $f)) { Write-Host "  $f" } }
foreach ($f in 'mods', 'mfg') { if (Test-Path -LiteralPath (Join-Path $old $f)) { Write-Host "  $f\" } }

if ((Test-Path -LiteralPath $oldCache) -and -not $Mode) {
    Write-Host ''
    if ($sameDrive) {
        Write-Host 'The cache can be MOVED (instant, no extra space; the old folder then has no cache and rebuilds'
        Write-Host 'it if you ever start it again) or COPIED (the old folder keeps working as it is).'
        $m = Read-Answer 'Move or Copy the cache? [M/c] (Enter = Move)' 'M'
    } else {
        Write-Host ("The two folders are on different drives: the cache is copied ({0}; the old folder keeps it)." -f (Format-GB $cacheSize))
        $m = 'C'
    }
    $Mode = if ($m -match '^[cC]') { 'Copy' } else { 'Move' }
}
if (-not $Mode) { $Mode = 'Copy' }
if ($Mode -eq 'Move' -and -not $sameDrive) { $Mode = 'Copy' }
if ($Mode -eq 'Copy' -and $cacheSize -gt 0) {
    $free = (Get-PSDrive -Name ($here.Substring(0, 1))).Free
    if ($free -lt $cacheSize + 1GB) {
        throw ("not enough space on {0}: the cache needs {1}, {2} is free. Free some space or pick Move." -f $here.Substring(0, 2), (Format-GB $cacheSize), (Format-GB $free))
    }
}
$go = Read-Answer 'Go ahead? [Y/n]' 'Y'
if ($go -notmatch '^[yY]') { Write-Host 'Nothing changed.'; exit 1 }
Write-Host ''

# data\: copied; whatever this folder already had is kept aside.
if (Test-Path -LiteralPath $oldData) {
    if (-not (Test-Empty $newData)) {
        $aside = Join-Path $here ('data.before-update-' + (Get-Date -Format 'yyyyMMdd-HHmmss'))
        Move-Item -LiteralPath $newData -Destination $aside
        Write-Host "  this folder's own data\ kept as $(Split-Path -Leaf $aside)"
    }
    Invoke-Robocopy $oldData $newData @()
    Write-Host '  data\ copied (saves, settings.ini)'
}

# cache\
if (Test-Path -LiteralPath $oldCache) {
    if ($Mode -eq 'Move' -and (Test-Empty $newCache)) {
        if (Test-Path -LiteralPath $newCache) { Remove-Item -LiteralPath $newCache -Force }
        Move-Item -LiteralPath $oldCache -Destination $newCache
        Write-Host ("  cache\ moved ({0})" -f (Format-GB $cacheSize))
    } else {
        # Into a cache this folder already has: only files it lacks are added.
        Invoke-Robocopy $oldCache $newCache @('/XC', '/XN', '/XO')
        Write-Host ("  cache\ copied ({0})" -f (Format-GB $cacheSize))
    }
}

# game-dir.txt
$gd = Join-Path $old 'game-dir.txt'
if (Test-Path -LiteralPath $gd) {
    Copy-Item -LiteralPath $gd -Destination (Join-Path $here 'game-dir.txt') -Force
    Write-Host "  game-dir.txt copied: $((Get-Content -LiteralPath $gd -TotalCount 1).Trim())"
}

# controls.ini, only when this folder has none.
$c = Join-Path $old 'controls.ini'
if ((Test-Path -LiteralPath $c) -and -not (Test-Path -LiteralPath (Join-Path $here 'controls.ini'))) {
    Copy-Item -LiteralPath $c -Destination (Join-Path $here 'controls.ini')
    Write-Host '  controls.ini copied'
}

# options.ini, when bin\launch.ps1 of this package still reads every line of it.
$o = Join-Path $old 'options.ini'
if (Test-Path -LiteralPath $o) {
    # The keys this package's own options.ini has are the ones its bin\launch.ps1 reads.
    $known = @('frame_rate', 'stream_budget')
    $mine = Join-Path $here 'options.ini'
    if (Test-Path -LiteralPath $mine) {
        foreach ($line in Get-Content -LiteralPath $mine) {
            $t = ($line -replace '[;#].*$', '').Trim()
            if ($t -and $t.Contains('=')) { $known += ($t -split '=', 2)[0].Trim().ToLowerInvariant() }
        }
    }
    $ok = $true
    foreach ($line in Get-Content -LiteralPath $o) {
        $t = ($line -replace '[;#].*$', '').Trim()
        if (-not $t) { continue }
        $k = ($t -split '=', 2)[0].Trim().ToLowerInvariant()
        if ($k -notin $known) { $ok = $false }
    }
    if ($ok) {
        Copy-Item -LiteralPath $o -Destination (Join-Path $here 'options.ini') -Force
        Write-Host '  options.ini copied'
    } else {
        Copy-Item -LiteralPath $o -Destination (Join-Path $here 'options.old.ini') -Force
        Write-Host '  options.ini: the old one has lines this version does not read; this package''s is kept, the old one is options.old.ini'
    }
}

foreach ($f in 'mods', 'mfg') {
    $s = Join-Path $old $f; $d = Join-Path $here $f
    if ((Test-Path -LiteralPath $s) -and (Test-Empty $d)) { Invoke-Robocopy $s $d @(); Write-Host "  $f\ copied" }
}

Write-Host ''
Write-Host 'Done. Start the game with series-x.cmd or series-s.cmd in this folder.'
Write-Host 'If this version changes the shader translator (see BUILD.txt, "Shader Cache Impact"), the first start'
Write-Host 'rebuilds the shader cache (all of it when the impact is FULL): let it finish once, later starts are fast.'
exit 0
