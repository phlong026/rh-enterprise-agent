@echo off
setlocal DisableDelayedExpansion
set "RUNTIME=%RH_KIT_NODE%"
if not defined RUNTIME if exist "%LOCALAPPDATA%\Programs\Ronghe Enterprise Agent Trial\runtime\node.exe" set "RUNTIME=%LOCALAPPDATA%\Programs\Ronghe Enterprise Agent Trial\runtime\node.exe"
if not defined RUNTIME for %%I in (node.exe) do set "RUNTIME=%%~$PATH:I"
if not defined RUNTIME (
  echo Install the Ronghe desktop trial, or set RH_KIT_NODE to an existing Node.js 24 executable.
  exit /b 1
)
"%RUNTIME%" "%~dp0start.mjs"
if errorlevel 1 exit /b 1
exit /b 0
