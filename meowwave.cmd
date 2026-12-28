@echo off
setlocal DisableDelayedExpansion
pushd "%~dp0" || exit /b 1
if /i "%~1"=="deploy" goto deploy
if /i "%~1"=="build-exe" goto build_exe
if /i "%~1"=="build-apk" goto build_apk
call :load_env

if /i "%~1"=="build" goto build
if /i "%~1"=="server" goto server
if /i "%~1"=="client" goto client
if /i "%~1"=="bootstrap" goto bootstrap
if /i "%~1"=="desktop-enroll" goto desktop_enroll
if /i "%~1"=="package" goto package
if /i "%~1"=="embeddings-setup" goto embeddings_setup
if /i "%~1"=="artwork-upscale-setup" goto artwork_upscale_setup
if /i "%~1"=="embeddings-devices" goto embeddings_devices
if /i "%~1"=="storage-build" goto storage_build
if /i "%~1"=="storage-check" goto storage_check
if /i "%~1"=="storage-repair-layout" goto storage_repair_layout
if /i "%~1"=="storage-pair" goto storage_pair
if /i "%~1"=="storage" goto storage_serve

echo Usage: meowwave.cmd build ^| server ^| client ^| bootstrap ^| package
echo        meowwave.cmd build-exe ^| build-apk [release]
echo        meowwave.cmd desktop-enroll ^<username^>
echo        meowwave.cmd embeddings-setup [device-id] ^| embeddings-devices ^| artwork-upscale-setup
echo        meowwave.cmd storage-build ^| storage-check ^| storage-repair-layout ^| storage-pair ^| storage
echo        meowwave.cmd deploy [init^|build^|status^|logs^|restart^|rollback] [--branch BRANCH] [--server^|--storage]
popd
exit /b 2

:deploy
if /i "%~2"=="setup" (
    wsl.exe -- bash scripts/deploy/setup-wsl.sh
    goto finish
)
wsl.exe -- python3 scripts/deploy/host.py --from-cmd %*
goto finish

:build
cargo build --locked -p meowwave-server --bin meowwave-server || goto failed
set "client_mode=debug"
goto client_build

rem Client-only builds intentionally bypass :load_env and all server/Storage labels.
:build_exe
if not defined RUSTUP_TOOLCHAIN set "RUSTUP_TOOLCHAIN=1.100.1"
set "client_mode=exe"
goto client_build

:build_apk
if not "%~2"=="" if /i not "%~2"=="release" (
    echo Usage: meowwave.cmd build-apk [release]
    goto failed
)
rem Only a local debug build may use the saved private-LAN trust overlay.
set "MEOWWAVE_ANDROID_DEBUG_OVERLAY="
if /i not "%~2"=="release" (
    call :local_apk_trust || goto failed
)
if not defined ANDROID_HOME if defined ANDROID_SDK_ROOT set "ANDROID_HOME=%ANDROID_SDK_ROOT%"
if not defined ANDROID_HOME set "ANDROID_HOME=%LOCALAPPDATA%\Android\Sdk"
if not defined NDK_HOME set "NDK_HOME=%ANDROID_HOME%\ndk\28.2.13676358"
if not exist "%ANDROID_HOME%\" (
    echo Android SDK not found. Set ANDROID_HOME to your SDK directory.
    goto failed
)
if not exist "%NDK_HOME%\" (
    echo Android NDK not found. Install NDK 28.2.13676358 or set NDK_HOME.
    goto failed
)
if not defined RUSTUP_TOOLCHAIN set "RUSTUP_TOOLCHAIN=1.100.1"
set "client_mode=apk"
if /i "%~2"=="release" set "client_mode=apk_release"
goto client_build

:client_build
cd apps\client || goto failed
rem npm ci removes node_modules. Keep the handle open until Tauri exits.
set "client_started="
call :client_locked 9>>".meowwave-build.tmp"
if defined client_started goto finish
echo Cannot lock apps\client. Wait for the other build to finish and retry. 1>&2
goto failed

:client_locked
set "client_started=1"
call npm.cmd ci --include=dev || exit /b 1
if "%client_mode%"=="exe" goto client_exe
if "%client_mode%"=="debug" goto client_debug
if "%client_mode%"=="package" goto client_package
call cargo metadata --locked --format-version 1 --manifest-path src-tauri/Cargo.toml >nul || exit /b 1
if "%client_mode%"=="apk_release" goto build_apk_release
call npm.cmd run tauri -- android build --ci --debug --apk --target aarch64 --split-per-abi
exit /b %ERRORLEVEL%

:build_apk_release
call npm.cmd run tauri -- android build --ci --apk --target aarch64 --split-per-abi
exit /b %ERRORLEVEL%

:client_exe
call npm.cmd run tauri -- build --no-bundle -- --locked
exit /b %ERRORLEVEL%

:client_debug
call npm.cmd run tauri -- build --debug --no-bundle -- --locked
exit /b %ERRORLEVEL%

:client_package
call npm.cmd run tauri -- build -- --locked
exit /b %ERRORLEVEL%

:local_apk_trust
set "local_apk_trust_dir=%LOCALAPPDATA%\MeowWave\deploy\m51-debug"
if not exist "%local_apk_trust_dir%\" (
    echo Local HTTPS trust overlay not found; building with the default debug sources.
    exit /b 0
)
if not exist "%local_apk_trust_dir%\AndroidManifest.xml" goto incomplete_apk_trust
if not exist "%local_apk_trust_dir%\res\xml\*.xml" goto incomplete_apk_trust
if not exist "%local_apk_trust_dir%\res\raw\" goto incomplete_apk_trust
set "MEOWWAVE_ANDROID_DEBUG_OVERLAY=%local_apk_trust_dir%"
echo Using local HTTPS trust overlay for debug APK.
exit /b 0

:incomplete_apk_trust
echo Local HTTPS trust overlay is incomplete: "%local_apk_trust_dir%"
echo Restore the AndroidManifest.xml and res directory from your saved deployment settings.
exit /b 1

:package
set "client_mode=package"
goto client_build

:server
call :database || goto failed
cargo run --locked -p meowwave-server --bin meowwave-server
goto finish

:bootstrap
call :database || goto failed
cargo run --locked -p meowwave-server --bin meowwave-server -- bootstrap-admin owner
goto finish

:desktop_enroll
call :database || goto failed
if "%~2"=="" goto failed
cargo run --locked -p meowwave-server --bin meowwave-server -- desktop-enroll "%~2"
goto finish

:client
if not exist "apps\client\dist\index.html" (
    echo Run meowwave.cmd build first.
    goto failed
)
cargo run --locked --manifest-path apps/client/src-tauri/Cargo.toml --features custom-protocol
goto finish

:embeddings_setup
call :database || goto failed
if "%~2"=="" (
    pwsh -NoProfile -File scripts/windows-analyzer/install-package.ps1
) else (
    pwsh -NoProfile -File scripts/windows-analyzer/install-package.ps1 -DeviceId "%~2"
)
goto finish

:artwork_upscale_setup
pwsh -NoProfile -File scripts/windows-artwork-upscale/install.ps1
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

:storage_repair_layout
call :storage_config || goto failed
cargo run --locked --release -p meowwave-storage -- repair-layout "%MEOWWAVE_STORAGE_ROOT%" "%MEOWWAVE_STORAGE_BUDGET_BYTES%" "%MEOWWAVE_STORAGE_RESERVE_BYTES%"
goto finish

:storage_pair
call :storage_config || goto failed
cargo run --locked --release -p meowwave-storage -- pair "%MEOWWAVE_STORAGE_ROOT%" "%MEOWWAVE_STORAGE_BUDGET_BYTES%" "%MEOWWAVE_STORAGE_RESERVE_BYTES%" "%MEOWWAVE_STORAGE_SERVER_ORIGIN%"
goto finish

:storage_serve
call :storage_config || goto failed
cargo run --locked --release -p meowwave-storage -- serve "%MEOWWAVE_STORAGE_ROOT%" "%MEOWWAVE_STORAGE_BUDGET_BYTES%" "%MEOWWAVE_STORAGE_RESERVE_BYTES%" "%MEOWWAVE_STORAGE_LISTEN%"
goto finish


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
    for %%K in (MEOWWAVE_DB_PATH MEOWWAVE_BIND MEOWWAVE_MUSICBRAINZ_CONTACT MEOWWAVE_YTDLP_PATH MEOWWAVE_ARTWORK_UPSCALER MEOWWAVE_ARTWORK_UPSCALE_MODEL MEOWWAVE_CRAWLORA_API_KEY MEOWWAVE_FLACORA_HOME MEOWWAVE_FLACORA_EXTENSIONS MEOWWAVE_AUDIO_SEARCH_DEBUG MEOWWAVE_STORAGE_ROOT MEOWWAVE_STORAGE_BUDGET_BYTES MEOWWAVE_STORAGE_RESERVE_BYTES MEOWWAVE_STORAGE_SERVER_ORIGIN MEOWWAVE_STORAGE_LISTEN MEOWWAVE_STORAGE_ENDPOINT) do (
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
