@echo off
REM See scripts\test.cmd: the target directory is shared on purpose, and it is
REM resolved the same way here.
REM
REM sccache is NOT used here. It dies with exit code 0xfffffffe on the command
REM line that gpui-component builds on Windows, so a cached clippy of the
REM workspace always failed. The wrapper is turned off in the cargo call
REM itself, which wins over an inherited RUSTC_WRAPPER.
if "%CARGO_TARGET_DIR%"=="" if defined WHATFAST_TARGET_DIR set CARGO_TARGET_DIR=%WHATFAST_TARGET_DIR%
if "%CARGO_TARGET_DIR%"=="" call :resolve_shared_paths
setlocal
cd /d "%~dp0.."
cargo clippy --workspace --all-targets --locked --config "build.rustc-wrapper=''" -- -D warnings %*
exit /b %ERRORLEVEL%

:resolve_shared_paths
for /f "tokens=2 delims= " %%i in ('git worktree list --porcelain ^| findstr /b /c:"worktree "') do if not defined MAIN_REPO set "MAIN_REPO=%%i"
if defined MAIN_REPO if not exist "%MAIN_REPO%/.cache/target" mkdir "%MAIN_REPO%/.cache/target"
if defined MAIN_REPO if exist "%MAIN_REPO%/.cache/target" set "CARGO_TARGET_DIR=%MAIN_REPO%/.cache/target"
goto :eof
