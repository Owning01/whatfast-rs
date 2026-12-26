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

set "TARGET=%~1"
if "%TARGET%"=="" set "TARGET=all"

if /i "%TARGET%"=="all" goto do_both
if /i "%TARGET%"=="app" goto do_app
if /i "%TARGET%"=="wa" goto do_wa
echo uso: build-fast.cmd [app^|wa^|all]
exit /b 2

:do_both
echo [1/2] Compilando whatfast-blood.exe (dev --opt 0 --lto off) ...
call blood build wf.app.main -o build\whatfast-blood.exe --dev --opt 0 --lto off
if errorlevel 1 exit /b 1
powershell -NoProfile -ExecutionPolicy Bypass -File "scripts\gui-subsystem.ps1" -Exe "build\whatfast-blood.exe"
if errorlevel 1 exit /b 1
echo [2/2] Compilando whatfast-backend-blood.exe (dev --opt 0 --lto off) ...
call blood build wf.wa.main -o build\whatfast-backend-blood.exe --dev --opt 0 --lto off
if errorlevel 1 exit /b 1
goto done

:do_app
echo Compilando whatfast-blood.exe (dev --opt 0 --lto off) ...
call blood build wf.app.main -o build\whatfast-blood.exe --dev --opt 0 --lto off
if errorlevel 1 exit /b 1
powershell -NoProfile -ExecutionPolicy Bypass -File "scripts\gui-subsystem.ps1" -Exe "build\whatfast-blood.exe"
if errorlevel 1 exit /b 1
goto done

:do_wa
echo Compilando whatfast-backend-blood.exe (dev --opt 0 --lto off) ...
call blood build wf.wa.main -o build\whatfast-backend-blood.exe --dev --opt 0 --lto off
if errorlevel 1 exit /b 1
goto done

:done
echo Listo (fast dev):
dir /b build
exit /b 0
