@echo off
REM ===========================================================================
REM  BSTweaker Reborn - build the release executables (Windows).
REM  Double-click, or run from a terminal:  build.bat [run]
REM    build.bat        - build GUI + CLI in release, copy them into dist\
REM    build.bat run    - build, then launch dist\BSTweakerReborn.exe
REM  Requires the Rust toolchain (https://rustup.rs). Nothing else.
REM ===========================================================================
setlocal EnableDelayedExpansion
cd /d "%~dp0"

where cargo >nul 2>nul
if errorlevel 1 (
    echo [error] cargo was not found on PATH.
    echo         Install the Rust toolchain from https://rustup.rs and reopen this window.
    goto :end
)

echo [1/3] Building BSTweaker Reborn ^(release^)...
cargo build --release -p bst-gui -p bst-cli
if errorlevel 1 (
    echo.
    echo [error] Build failed - see the messages above.
    goto :end
)

set "TARGET=target\release"
set "DIST=dist"

echo [2/3] Collecting into %DIST%\ ...
if not exist "%DIST%" mkdir "%DIST%"
copy /y "%TARGET%\BSTweakerReborn.exe" "%DIST%\" >nul
copy /y "%TARGET%\bst-cli.exe"        "%DIST%\" >nul

REM Icons are baked into the exe at build time from src\crates\bst-gui\icons\ (if present); nothing to copy.
REM Utils\ holds third-party Xposed assets (apk + framework zips) loaded at runtime for Root -> Xposed.
REM   Pre-fetch the installer apk with:  dist\bst-cli.exe fetch-assets
if exist "Utils" xcopy /e /i /y "Utils" "%DIST%\Utils" >nul

echo [3/3] Done.
echo.
echo   %DIST%\BSTweakerReborn.exe   ^(GUI, single-file^)
echo   %DIST%\bst-cli.exe           ^(command line^)
echo.

if /i "%~1"=="run" (
    echo Launching...
    start "" "%DIST%\BSTweakerReborn.exe"
    goto :quiet_end
)

:end
echo.
pause
:quiet_end
endlocal
