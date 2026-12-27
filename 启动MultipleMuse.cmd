@echo off
setlocal
cd /d "%~dp0"
title MultipleMuse Launcher

rem Build cache follows the drive this folder was extracted to,
rem overriding any inherited CARGO_TARGET_DIR (e.g. an old full drive).
set "CARGO_TARGET_DIR=%~d0\cargo-target"
if not exist "%CARGO_TARGET_DIR%" mkdir "%CARGO_TARGET_DIR%" >nul 2>nul

echo ============================================
echo   MultipleMuse Launcher v0.10.1
echo   Folder: %CD%
echo   Build cache: %CARGO_TARGET_DIR%
echo ============================================
echo.

where node >nul 2>nul
if errorlevel 1 goto :no_node
for /f "tokens=*" %%v in ('node --version') do echo [OK] Node.js %%v

where cargo >nul 2>nul
if errorlevel 1 goto :no_cargo
for /f "tokens=*" %%v in ('cargo --version') do echo [OK] %%v
echo.

if not exist "package.json" goto :no_pkg

rem --- Port 1420 pre-check: old dev server still running? ---
netstat -ano | findstr /R /C:":1420 .*LISTENING" >nul 2>nul
if not errorlevel 1 goto :port_busy

if exist "node_modules" goto :start
echo [First run] Installing frontend dependencies with npm install...
call npm install
if errorlevel 1 goto :install_fail
echo.

:start
echo Starting MultipleMuse. First Rust build may take a few minutes.
echo Build cache goes to %CARGO_TARGET_DIR% (same drive as this folder),
echo so make sure that drive has a few GB free.
echo Accounts and logins live in the system app-data folder, unaffected.
echo.
call npm run tauri dev
if errorlevel 1 goto :run_fail
endlocal
exit /b 0

:no_node
echo [Missing] Node.js not found.
echo Install Node.js 22 or newer: https://nodejs.org/
echo Then run this script again.
pause
exit /b 1

:no_cargo
echo [Missing] Rust/cargo not found.
echo Install Rust: https://rustup.rs/
echo You also need Visual Studio C++ Build Tools.
echo Then open a new window so PATH updates, and run this script again.
pause
exit /b 1

:no_pkg
echo [Error] package.json not found in this folder.
echo Keep this script in the same folder as package.json.
pause
exit /b 1

:port_busy
echo [Port busy] Port 1420 is already in use.
echo An old MultipleMuse dev server is probably still running.
echo Close the old MultipleMuse window and its PowerShell or cmd window,
echo then run this script again.
echo.
echo Or free the port in PowerShell:
echo   Get-NetTCPConnection -LocalPort 1420 -State Listen ^| Select-Object OwningProcess
echo   Stop-Process -Id PID_FROM_ABOVE
echo Replace PID_FROM_ABOVE with the OwningProcess number shown.
pause
exit /b 1

:install_fail
echo [Failed] npm install failed. See the error above.
pause
exit /b 1

:run_fail
echo.
echo [Exit] The app ended with an error.
echo If it says insufficient disk space, check free space on the build
echo cache drive shown above (%CARGO_TARGET_DIR%), delete old version
echo folders and old build cache, or move this folder to a drive with
echo more space and run this script again. No manual setup needed:
echo the cache follows the drive this folder is on.
pause
exit /b 1
