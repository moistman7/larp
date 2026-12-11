# Starts the game with the program in this folder, in its window, and waits for it to end. Started by
# series-x.cmd (the game sees an Xbox Series X) and series-s.cmd (which passes -SeriesS); both hand on
# -Intro, which keeps the game's intro video.
#
# The game's folder is read from game-dir.txt (configure.cmd writes it), the frame-rate cap and the
# stream budget from options.ini, both in the package's folder, at each launch. The shader cache, the
# game's saves and settings, and the log stay there too: cache\, data\, logs\play.log (written anew at
# each launch).
param([switch]$Intro, [switch]$SeriesS)
$ErrorActionPreference = 'Stop'
$bin = $PSScriptRoot
$here = Split-Path -Parent $bin

$gameFile = Join-Path $here 'game-dir.txt'
if (-not (Test-Path $gameFile)) { throw 'no game-dir.txt: run configure.cmd first' }
$gameDir = (Get-Content $gameFile -TotalCount 1).Trim()
$title = Join-Path $gameDir 'game_scarlett_master.exe'
if (-not (Test-Path $title)) { throw "no game at ${title}: run configure.cmd again" }

# options.ini: `key = value` lines, `;` starts a comment. A key left out keeps the value below.
$ini = Join-Path $here 'options.ini'
$opt = @{ frame_rate = '60'; stream_budget = 'default' }
if (Test-Path $ini) {
    foreach ($line in Get-Content $ini) {
        $t = ($line -replace '[;#].*$', '').Trim()
        if (-not $t) { continue }
        $k, $v = $t -split '=', 2 | ForEach-Object { $_.Trim().ToLowerInvariant() }
        if ($null -eq $v -or -not $opt.ContainsKey($k)) { throw "${ini}: not an option: $line" }
        $opt[$k] = $v
    }
}
if ($opt['frame_rate'] -notin '30', '35', '40', '60') {
    throw "${ini}: frame_rate is 30, 35, 40 or 60, not $($opt['frame_rate'])"
}
if ($opt['stream_budget'] -notmatch '^(default|[1-9][0-9]{0,6})$') {
    throw "${ini}: stream_budget is default or a number of MB (as 2000), not $($opt['stream_budget'])"
}

# Only these switches: none taken over from the shell this is started in.
Get-ChildItem env:LARP_* | ForEach-Object { Remove-Item "env:$($_.Name)" }
$env:LARP_CACHE_DIR = Join-Path $here 'cache'
$env:LARP_DATA_DIR = Join-Path $here 'data'
$env:LARP_FRAME_RATE = $opt['frame_rate']
$env:LARP_DLSS_PATH = Join-Path $bin 'dlss'
$env:LARP_FSR_PATH = Join-Path $bin 'fsr'
$env:LARP_DS_TRIGGERS = '1'
$env:LARP_PROMPTS = 'auto'
$env:LARP_TRAINER = '1'
# Fullscreen (borderless), as the Gimzzy setup had it; Alt+Enter toggles while playing.
$env:LARP_DISPLAY_MODE = 'borderless'
# No vignette in any of the game's 12 final picture passes (F10 Vignette sets the main one live).
# $env:LARP_NO_VIGNETTE = '1'   # off: the F10 Vignette slider now covers all 12 picture passes and the exposure grid; set this to force it off whatever the slider says
$env:LARP_NO_SCREEN_GRADIENT = '0'   # game's own screen gradient FORCED ON: turning it off broke the sky around the sun (larp-dilih #203). Do not set to 1.
$env:LARP_ANISO_16 = '1'   # 16x anisotropic filtering (larpcity/larp#2910)
$env:LARP_DEFER_LISTS = 'auto'   # translate on larp's own threads when it's faster (larpcity/larp#3863); '0' = off
$env:LARP_RT_EXPERIMENTAL = '1'   # ray tracing Q2+ and full-res Q3 (larp-rt-ultra 2.0)
$env:LARP_RT_SUN_FLOOR = '0'   # keep ray-traced sun shadows at Low when set so: raised to Medium, hair turns see-through against the sun
$env:LARP_WEATHER_FIX = '1'   # the weather schedule fix (docs/weather.md)
$env:LARP_OWNED_ADDONS = '1'   # Ultimate Edition: '1' = UE upgrade + add-on pack owned (default); '0' = standard edition only
# Optional: uncomment to enable MFGUnlocker (DLSS FG on RTX 30-series) or HDR10 output:
# $env:LARP_MFG_UNLOCKER = '1'
$env:LARP_HDR = '1'
# Frame generation through NVIDIA Streamline (bin\streamline, SDK 2.14.16): NVIDIA's own pacing and present.
# Remove these two lines to go back to larp's own frame generation path.
$env:LARP_FG_BACKEND = 'streamline'
# HDR (local build v1.2.5-rc.1-hdr): peak and game brightness in nits; F10 changes them while playing.
$env:LARP_HDR_PEAK = '1000'
$env:LARP_HDR_PAPER_WHITE = '200'

$logs = Join-Path $here 'logs'
New-Item -ItemType Directory -Force $env:LARP_CACHE_DIR, $env:LARP_DATA_DIR, $logs | Out-Null
$log = Join-Path $logs 'play.log'
Set-Location $here
$args_ = @('run', "`"$title`"", '--execute')
if ($SeriesS) { $args_ += @('--console', 'series-s') }
if ($opt['stream_budget'] -ne 'default') { $args_ += @('--stream-budget', $opt['stream_budget']) }
$args_ += '--'
if (-not $Intro) { $args_ += '-skipToIIS' }
# LarpCity build line
$buildFile = Join-Path $here 'BUILD.txt'
if (Test-Path -LiteralPath $buildFile) { Write-Host ((Get-Content -LiteralPath $buildFile -TotalCount 1) + ' - official builds: github.com/larpcity/larp/releases') }
Write-Host "game: $title, as an Xbox Series $(if ($SeriesS) { 'S' } else { 'X' })"
Write-Host "options.ini: $($opt['frame_rate']) frames a second, stream budget $($opt['stream_budget'])"
Write-Host "log:  $log"
$p = Start-Process -FilePath (Join-Path $bin 'larp.exe') -ArgumentList $args_ -NoNewWindow -PassThru `
    -RedirectStandardOutput $log -RedirectStandardError "$log.err"
$null = $p.Handle
$p.WaitForExit()
Get-Content "$log.err" | Add-Content $log
Remove-Item -LiteralPath "$log.err"
Write-Host "exit $($p.ExitCode)"
exit $p.ExitCode
