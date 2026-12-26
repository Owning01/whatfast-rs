@echo off
setlocal
set "SCRIPT_DIR=%~dp0"
if "%~1"=="" (
    echo uso: agent-test.cmd ^<slot-name^> [targets...]
    exit /b 2
)
set "SLOT=%~1"
shift
set "TARGETS="
:collect
if "%~1"=="" goto collected
set "TARGETS=%TARGETS% %1"
shift
goto collect
:collected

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

call blood --slot "%SLOT%" test --dev -x %TARGETS%
exit /b %ERRORLEVEL%
