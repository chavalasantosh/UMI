@echo off
cd /d "%~dp0"
cargo build --locked
if errorlevel 1 goto fail
start "Orbit" cmd /k target\debug\umi.exe orbit
start "Harbor" cmd /k target\debug\umi.exe harbor
exit /b 0
:fail
echo Build failed. Check Rust, Cargo and Visual Studio C++ build tools.
pause
exit /b 1
