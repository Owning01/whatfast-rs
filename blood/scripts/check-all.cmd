@echo off
setlocal
call "G:\Dev\toolchains\msvc\Install\VC\Auxiliary\Build\vcvars64.bat" >nul
set "PATH=G:\Dev\blood-win\src;G:\Dev\toolchains\llvm\bin;%PATH%"
set "BLOOD_CC=G:\Dev\toolchains\llvm\bin\clang.exe"
set "BLOOD_STD_STORE=G:\Dev\blood-win\src\std-store"
cd /d "%~dp0.."
call blood check %*
exit /b %ERRORLEVEL%
