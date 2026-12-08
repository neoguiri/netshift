@echo off
REM Construit dist\NetShift-x64.exe (et dist\NetShift-arm64.exe si la cible est installée)
REM puis, si Inno Setup 6 est installé, l'installeur dist\NetShift-Setup-<version>.exe
setlocal
cd /d "%~dp0"
where cargo >nul 2>nul || set "PATH=%USERPROFILE%\.cargo\bin;%PATH%"
where cargo >nul 2>nul || (echo Rust introuvable : https://rustup.rs & pause & exit /b 1)

if not exist dist mkdir dist
rustup target add x86_64-pc-windows-msvc >nul 2>nul
cargo build --release --target x86_64-pc-windows-msvc || (pause & exit /b 1)
copy /y target\x86_64-pc-windows-msvc\release\NetShift.exe dist\NetShift-x64.exe >nul
echo Executable x64   : dist\NetShift-x64.exe

rustup target list --installed | findstr /c:"aarch64-pc-windows-msvc" >nul && (
  cargo build --release --target aarch64-pc-windows-msvc && (
    copy /y target\aarch64-pc-windows-msvc\release\NetShift.exe dist\NetShift-arm64.exe >nul
    echo Executable ARM64 : dist\NetShift-arm64.exe
  )
)

for /f "tokens=2 delims== " %%v in ('findstr /b /c:"version" Cargo.toml') do if not defined VERSION set "VERSION=%%~v"
set "ISCC=%ProgramFiles(x86)%\Inno Setup 6\ISCC.exe"
if not exist "%ISCC%" set "ISCC=%LOCALAPPDATA%\Programs\Inno Setup 6\ISCC.exe"
if not exist "%ISCC%" (
  echo Inno Setup 6 introuvable : installeur non genere ^(https://jrsoftware.org/isdl.php^).
  pause
  exit /b 0
)
"%ISCC%" /Qp "/DAppVersion=%VERSION%" installer\netshift.iss || (pause & exit /b 1)
echo Installeur : dist\NetShift-Setup-%VERSION%.exe
pause
