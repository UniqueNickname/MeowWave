@echo off
setlocal DisableDelayedExpansion
pushd "%~dp0" || exit /b 1
call :load_env

if /i "%~1"=="build" goto build
if /i "%~1"=="server" goto server
if /i "%~1"=="client" goto client
if /i "%~1"=="bootstrap" goto bootstrap
if /i "%~1"=="package" goto package

echo Usage: meowwave.cmd build ^| server ^| client ^| bootstrap ^| package
popd
exit /b 2

:build
cargo build --locked -p meowwave-server --bin meowwave-server || goto failed
cd apps\client || goto failed
call npm.cmd ci || goto failed
call npm.cmd run tauri -- build --debug --no-bundle -- --locked
goto finish

:package
cd apps\client || goto failed
call npm.cmd ci || goto failed
call npm.cmd run tauri -- build -- --locked
goto finish

:server
call :database || goto failed
cargo run --locked -p meowwave-server --bin meowwave-server
goto finish

:bootstrap
call :database || goto failed
cargo run --locked -p meowwave-server --bin meowwave-server -- bootstrap-admin owner
goto finish

:client
if not exist "apps\client\dist\index.html" (
    echo Run meowwave.cmd build first.
    goto failed
)
cargo run --locked --manifest-path apps/client/src-tauri/Cargo.toml --features custom-protocol
goto finish

:load_env
if not exist ".env" exit /b 0
for /f "usebackq eol=# tokens=1,* delims==" %%A in (".env") do (
    for %%K in (MEOWWAVE_DB_PATH MEOWWAVE_BIND MEOWWAVE_DEEZER_ENABLED MEOWWAVE_MUSICBRAINZ_CONTACT MEOWWAVE_ARTWORK_DIR MEOWWAVE_EMBEDDING_CPU_TIME_MS MEOWWAVE_EMBEDDING_MEMORY_BYTES MEOWWAVE_EMBEDDING_CONCURRENT_ANALYSES MEOWWAVE_EMBEDDING_ENQUEUE_RATE_PER_MINUTE MEOWWAVE_YTDLP_PATH MEOWWAVE_LRCLIB_ENABLED MEOWWAVE_LRCLIB_REQUESTS_PER_MINUTE) do (
        if "%%A"=="%%K" if not defined %%K if not "%%B"=="" set "%%K=%%B"
    )
)
exit /b 0

:database
if defined MEOWWAVE_DB_PATH exit /b 0
if not exist ".tmp\" mkdir ".tmp" || exit /b 1
set "MEOWWAVE_DB_PATH=%CD%\.tmp\local-dev.sqlite"
exit /b 0

:failed
popd
exit /b 1

:finish
set "result=%ERRORLEVEL%"
popd
exit /b %result%
