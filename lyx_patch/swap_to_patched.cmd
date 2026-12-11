@echo off
setlocal
powershell.exe -NoProfile -ExecutionPolicy RemoteSigned -File "%~dp0swap.ps1" -Action Install
set "result=%errorlevel%"
pause
exit /b %result%
