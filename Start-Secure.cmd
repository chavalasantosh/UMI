@echo off
setlocal
cd /d "%~dp0"
echo UMI encrypted pair - requires Rust 1.94+ and MSVC C++ Build Tools with Windows SDK
cargo build --locked --bin provider --bin harbor --bin switch
if errorlevel 1 goto fail
cargo run --locked --example secure_pair
if errorlevel 1 goto fail
exit /b 0
:fail
echo Check Rust version, build tools and internet access for the initial dependency download.
pause
exit /b 1
