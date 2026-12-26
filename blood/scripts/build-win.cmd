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
if not exist build mkdir build

set "MODE=release"
set "TARGET=all"

:parse
if "%~1"=="" goto parsed
if /i "%~1"=="--fast" set "MODE=dev" & shift & goto parse
if /i "%~1"=="--dev" set "MODE=dev" & shift & goto parse
if /i "%~1"=="--release" set "MODE=release" & shift & goto parse
if /i "%~1"=="app" set "TARGET=app" & shift & goto parse
if /i "%~1"=="wa" set "TARGET=wa" & shift & goto parse
if /i "%~1"=="all" set "TARGET=all" & shift & goto parse
echo uso: build-win.cmd [--release^|--fast^|--dev] [app^|wa^|all]
exit /b 2

:parsed
if /i "%MODE%"=="dev" (
    set "BUILD_FLAGS=--dev --opt 0 --lto off"
) else (
    set "BLOOD_CPU=x86-64-v3"
    set "BUILD_FLAGS=--release --opt s --lto thin"
)

if /i "%TARGET%"=="all" goto do_both
if /i "%TARGET%"=="app" goto do_app
if /i "%TARGET%"=="wa" goto do_wa

:do_both
echo [1/2] Compilando whatfast-blood.exe (%BUILD_FLAGS%, CPU=%BLOOD_CPU%) ...
call blood build wf.app.main -o build\whatfast-blood.exe %BUILD_FLAGS%
if errorlevel 1 exit /b 1
powershell -NoProfile -ExecutionPolicy Bypass -File "scripts\gui-subsystem.ps1" -Exe "build\whatfast-blood.exe"
if errorlevel 1 exit /b 1
echo [2/2] Compilando whatfast-backend-blood.exe (%BUILD_FLAGS%, CPU=%BLOOD_CPU%) ...
call blood build wf.wa.main -o build\whatfast-backend-blood.exe %BUILD_FLAGS%
if errorlevel 1 exit /b 1
goto done

:do_app
echo Compilando whatfast-blood.exe (%BUILD_FLAGS%, CPU=%BLOOD_CPU%) ...
call blood build wf.app.main -o build\whatfast-blood.exe %BUILD_FLAGS%
if errorlevel 1 exit /b 1
powershell -NoProfile -ExecutionPolicy Bypass -File "scripts\gui-subsystem.ps1" -Exe "build\whatfast-blood.exe"
if errorlevel 1 exit /b 1
goto done

:do_wa
echo Compilando whatfast-backend-blood.exe (%BUILD_FLAGS%, CPU=%BLOOD_CPU%) ...
call blood build wf.wa.main -o build\whatfast-backend-blood.exe %BUILD_FLAGS%
if errorlevel 1 exit /b 1
goto done

:done
echo Listo (%MODE%):
dir /b build
exit /b 0
