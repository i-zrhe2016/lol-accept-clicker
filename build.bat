@echo off
chcp 65001 >nul
echo === Build LOL Accept Clicker (Rust) ===
echo.

cargo build --release
if errorlevel 1 goto :fail

if not exist dist mkdir dist
copy /Y target\release\lol-accept.exe dist\lol-accept.exe >nul

echo.
echo Done! dist\lol-accept.exe
pause
exit /b 0

:fail
echo.
echo Build failed. Make sure Rust is installed: https://rustup.rs
pause
exit /b 1