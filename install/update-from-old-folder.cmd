@echo off
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0bin\update-from-old-folder.ps1" %*
pause
