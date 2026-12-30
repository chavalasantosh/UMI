@echo off
setlocal
cd /d "%~dp0"
where cargo >nul 2>&1
if errorlevel 1 (
  echo Install Rust from https://rust-lang.org/tools/install/ and the Visual Studio C++ build tools. Then reopen this launcher.
  pause
  exit /b 1
)
echo Preparing local UMI. First build requires Internet access and can take several minutes.
cargo build --locked --bin switch --bin provider --bin harbor --bin messenger --bin federation
if errorlevel 1 goto failed
cargo run --locked --bin federation
if errorlevel 1 goto failed
exit /b 0
:failed
echo Check Rust 1.88 or newer, C++ build tools and Windows SDK. See START-HERE.md.
pause
exit /b 1
