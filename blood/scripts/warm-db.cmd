@echo off
setlocal
set "SCRIPT_DIR=%~dp0"
if exist "%USERPROFILE%\.local\bin\blood-env-fast.cmd" (
    call "%USERPROFILE%\.local\bin\blood-env-fast.cmd"
) else (
    if not exist "%SCRIPT_DIR%env-fast.cmd" (
        powershell -NoProfile -ExecutionPolicy Bypass -File "%SCRIPT_DIR%gen-env-fast.ps1"
        if errorlevel 1 exit /b 1
    )
    call "%SCRIPT_DIR%env-fast.cmd"
)
cd /d "%SCRIPT_DIR%.."
echo Precalentando store para los 12 paquetes ...
call blood check
exit /b %ERRORLEVEL%
