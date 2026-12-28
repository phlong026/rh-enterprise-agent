@echo off
setlocal DisableDelayedExpansion
cd /d "%TEMP%" || exit /b 1
"%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe" -NoLogo -NoProfile -File "%~dp0Install-Trial.ps1" %*
set "InstallResult=%ERRORLEVEL%"
if not "%InstallResult%"=="0" echo Install failed. No policy changes were made. See the message above.
if "%~1"=="" pause
exit /b %InstallResult%
