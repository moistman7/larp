# Names the game's folder (the one holding game_scarlett_master.exe) in game-dir.txt, in the package's
# folder. Started by configure.cmd.
#
#   configure.cmd                 asks for the folder
#   configure.cmd -GameDir D:\Games\Game
param([string]$GameDir)
$ErrorActionPreference = 'Stop'
$here = Split-Path -Parent $PSScriptRoot

if (-not $GameDir) { $GameDir = Read-Host 'Folder of the game (the one with game_scarlett_master.exe)' }
$GameDir = $GameDir.Trim().Trim('"')
if (-not (Test-Path (Join-Path $GameDir 'game_scarlett_master.exe'))) {
    throw "no game_scarlett_master.exe in $GameDir"
}
$GameDir = (Resolve-Path $GameDir).Path

$file = Join-Path $here 'game-dir.txt'
$GameDir | Set-Content -Encoding utf8 $file
Write-Host "game folder: $GameDir"
Write-Host 'now start series-x.cmd or series-s.cmd'
