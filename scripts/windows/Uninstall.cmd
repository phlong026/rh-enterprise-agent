@echo off
setlocal DisableDelayedExpansion
(
  cd /d "%TEMP%" || exit /b 1
  "%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe" -NoLogo -NoProfile -File "%~dp0Uninstall-Trial.ps1" %*
  if errorlevel 1 (
    echo Uninstall failed. No policy changes were made. See the message above.
    if "%~1"=="" pause
    exit /b 1
  )
  if "%~1"=="" pause
  exit /b 0
)
