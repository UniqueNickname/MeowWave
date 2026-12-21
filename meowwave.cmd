@echo off
setlocal DisableDelayedExpansion
pushd "%~dp0" || exit /b 1
call :load_env

if /i "%~1"=="build" goto build
if /i "%~1"=="server" goto server
if /i "%~1"=="client" goto client
if /i "%~1"=="bootstrap" goto bootstrap
if /i "%~1"=="package" goto package
if /i "%~1"=="lyrics-setup" goto lyrics_setup
if /i "%~1"=="embeddings-setup" goto embeddings_setup
if /i "%~1"=="embeddings-devices" goto embeddings_devices
if /i "%~1"=="storage-build" goto storage_build
if /i "%~1"=="storage-check" goto storage_check
if /i "%~1"=="storage-pair" goto storage_pair
if /i "%~1"=="storage" goto storage_serve
if /i "%~1"=="catalog-setup" goto catalog_setup
if /i "%~1"=="catalog-status" goto catalog_status

echo Usage: meowwave.cmd build ^| server ^| client ^| bootstrap ^| package
echo        meowwave.cmd lyrics-setup
echo        meowwave.cmd embeddings-setup [device-id] ^| embeddings-devices
echo        meowwave.cmd storage-build ^| storage-check ^| storage-pair ^| storage
echo        meowwave.cmd catalog-setup [--rebuild] ^| catalog-status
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

:lyrics_setup
py -3.12 scripts/lyrics-alignment/setup.py || goto failed
goto finish

:embeddings_setup
call :database || goto failed
if "%~2"=="" (
    pwsh -NoProfile -File scripts/windows-analyzer/install-package.ps1
) else (
    pwsh -NoProfile -File scripts/windows-analyzer/install-package.ps1 -DeviceId "%~2"
)
goto finish

:embeddings_devices
call :database || goto failed
cargo run --locked -p meowwave-server --bin meowwave-server -- embedding-devices
goto finish

:storage_build
cargo build --locked -p meowwave-storage --release
goto finish

:storage_check
call :storage_config || goto failed
cargo run --locked --release -p meowwave-storage -- check "%MEOWWAVE_STORAGE_ROOT%" "%MEOWWAVE_STORAGE_BUDGET_BYTES%" "%MEOWWAVE_STORAGE_RESERVE_BYTES%" || goto failed
echo Storage endpoint for pairing:
set MEOWWAVE_STORAGE_ENDPOINT
goto finish

:storage_pair
call :storage_config || goto failed
cargo run --locked --release -p meowwave-storage -- pair "%MEOWWAVE_STORAGE_ROOT%" "%MEOWWAVE_STORAGE_BUDGET_BYTES%" "%MEOWWAVE_STORAGE_RESERVE_BYTES%" "%MEOWWAVE_STORAGE_SERVER_ORIGIN%"
goto finish

:storage_serve
call :storage_config || goto failed
cargo run --locked --release -p meowwave-storage -- serve "%MEOWWAVE_STORAGE_ROOT%" "%MEOWWAVE_STORAGE_BUDGET_BYTES%" "%MEOWWAVE_STORAGE_RESERVE_BYTES%" "%MEOWWAVE_STORAGE_LISTEN%"
goto finish


:catalog_setup
if not "%~3"=="" goto failed
if /i "%~2"=="--rebuild" goto catalog_rebuild
if not "%~2"=="" goto failed
call :catalog_python setup
goto finish

:catalog_rebuild
call :catalog_python setup --rebuild
goto finish

:catalog_status
if not "%~2"=="" goto failed
call :catalog_python status
goto finish

:catalog_python
if not exist ".tmp\catalog-venv\Scripts\python.exe" goto catalog_system_python
".tmp\catalog-venv\Scripts\python.exe" "scripts\catalog_import\import_catalog.py" %*
exit /b %ERRORLEVEL%

:catalog_system_python
py -3 "scripts\catalog_import\import_catalog.py" %*
exit /b %ERRORLEVEL%

:storage_config
if not defined MEOWWAVE_STORAGE_ROOT set "MEOWWAVE_STORAGE_ROOT=%LOCALAPPDATA%\MeowWaveStorage"
if not defined MEOWWAVE_STORAGE_BUDGET_BYTES set "MEOWWAVE_STORAGE_BUDGET_BYTES=80000000000"
if not defined MEOWWAVE_STORAGE_RESERVE_BYTES set "MEOWWAVE_STORAGE_RESERVE_BYTES=5000000000"
if not defined MEOWWAVE_STORAGE_SERVER_ORIGIN set "MEOWWAVE_STORAGE_SERVER_ORIGIN=http://127.0.0.1:8787"
if not defined MEOWWAVE_STORAGE_LISTEN set "MEOWWAVE_STORAGE_LISTEN=127.0.0.1:8788"
if not defined MEOWWAVE_STORAGE_ENDPOINT set "MEOWWAVE_STORAGE_ENDPOINT=http://%MEOWWAVE_STORAGE_LISTEN%"
if not exist "%MEOWWAVE_STORAGE_ROOT%\" mkdir "%MEOWWAVE_STORAGE_ROOT%" || exit /b 1
exit /b 0

:load_env
if not exist ".env" exit /b 0
for /f "usebackq eol=# tokens=1,* delims==" %%A in (".env") do (
    for %%K in (MEOWWAVE_DB_PATH MEOWWAVE_BIND MEOWWAVE_DEEZER_ENABLED MEOWWAVE_YANDEX_METADATA_ENABLED MEOWWAVE_YANDEX_CLIENT_ID MEOWWAVE_YANDEX_CLIENT_SECRET MEOWWAVE_METADATA_DEBUG MEOWWAVE_MUSICBRAINZ_CONTACT MEOWWAVE_EMBEDDING_CPU_TIME_MS MEOWWAVE_EMBEDDING_MEMORY_BYTES MEOWWAVE_EMBEDDING_CONCURRENT_ANALYSES MEOWWAVE_EMBEDDING_ENQUEUE_RATE_PER_MINUTE MEOWWAVE_YTDLP_PATH MEOWWAVE_CRAWLORA_API_KEY MEOWWAVE_AUDIO_SEARCH_DEBUG MEOWWAVE_LRCLIB_ENABLED MEOWWAVE_LRCLIB_REQUESTS_PER_MINUTE MEOWWAVE_SHARED_LYRICS_ENABLED MEOWWAVE_STORAGE_ROOT MEOWWAVE_STORAGE_BUDGET_BYTES MEOWWAVE_STORAGE_RESERVE_BYTES MEOWWAVE_STORAGE_SERVER_ORIGIN MEOWWAVE_STORAGE_LISTEN MEOWWAVE_STORAGE_ENDPOINT) do (
        if "%%A"=="%%K" if not defined %%K if not "%%B"=="" set "%%K=%%B"
    )
    for %%K in (MEOWWAVE_LYRICS_ALIGNMENT_PYTHON MEOWWAVE_LYRICS_ALIGNMENT_MODEL MEOWWAVE_FFMPEG_PATH) do (
        if "%%A"=="%%K" if not defined %%K if not "%%~B"=="" set "%%K=%%~B"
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
