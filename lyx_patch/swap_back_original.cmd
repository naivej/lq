@echo off
setlocal
powershell.exe -NoProfile -ExecutionPolicy RemoteSigned -File "%~dp0swap.ps1" -Action Restore
set "result=%errorlevel%"
pause
exit /b %result%
