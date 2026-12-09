# Launcher scripts of the HDR install

The scripts the local install (`LarpCity-1.2.4-HDR\Larp`) runs, kept here so
they are versioned with the build. Same layout as the install: the `.cmd`
files and `options.ini` sit in the package's folder, the PowerShell scripts
in `bin\`.

`bin\launch.ps1` holds this build's settings (HDR, borderless, Streamline
frame generation, `LARP_ANISO_16`, `LARP_DEFER_LISTS`,
`LARP_NO_SCREEN_GRADIENT`, HDR peak and paper white).

To use them, copy them over a package from the official FULL zip, put this
build's `larp.exe` in `bin\`, then run `configure.cmd` once to write
`game-dir.txt` (not kept here: it is the local game path).
