@echo off
setlocal
call "G:\Dev\toolchains\msvc\Install\VC\Auxiliary\Build\vcvars64.bat" >nul
set "PATH=G:\Dev\blood-win\src;G:\Dev\toolchains\llvm\bin;%PATH%"
set "BLOOD_CC=G:\Dev\toolchains\llvm\bin\clang.exe"
set "BLOOD_STD_STORE=G:\Dev\blood-win\src\std-store"
cd /d "%~dp0.."
if not exist build mkdir build
echo [1/2] Compilando whatfast-blood.exe ...
call blood build wf.app.main -o build\whatfast-blood.exe --release --opt s --lto thin
if errorlevel 1 exit /b 1
powershell -NoProfile -ExecutionPolicy Bypass -File "scripts\gui-subsystem.ps1" -Exe "build\whatfast-blood.exe"
echo [2/2] Compilando whatfast-backend-blood.exe ...
call blood build wf.wa.main -o build\whatfast-backend-blood.exe --release --opt s --lto thin
if errorlevel 1 exit /b 1
echo Listo:
dir /b build
exit /b 0
