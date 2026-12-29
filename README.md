# MeowWave

Частный музыкальный сервис для Windows и Android: общий каталог, личные коллекции, рекомендации, радио и синхронизированные локальные загрузки. Server (Rust/Axum/SQLite), отдельный Storage, Vue/Tauri-клиенты.

## Быстрый старт (Windows)

Требуются Node.js 24 LTS, Rust (CI — 1.100.1), MSVC Build Tools C++/Windows SDK, WebView2. Из корня репозитория:

    if (!(Test-Path .env)) { Copy-Item .env.example .env }
    .\meowwave.cmd build
    .\meowwave.cmd bootstrap
    .\meowwave.cmd server

Bootstrap нужен только для новой базы; пароль owner 12–128 символов. В другом терминале: .\meowwave.cmd client. Подключение на том же ПК: http://127.0.0.1:8787; проверка /health/ready. Не перезаписывайте существующий .env и не коммитьте его. Для MusicBrainz требуется MEOWWAVE_MUSICBRAINZ_CONTACT. База по умолчанию .tmp/local-dev.sqlite; при настройке собственного пути используйте его во всех командах.

### Только клиент

| Команда | Результат |
| --- | --- |
| .\meowwave.cmd build-exe | Windows release EXE, apps/client/src-tauri/target/release/ |
| .\meowwave.cmd build-apk | ARM64 debug APK, apps/client/src-tauri/gen/android/app/build/outputs/apk/ |
| .\meowwave.cmd build-apk release | APK для release-подписи |
| .\meowwave.cmd package | Windows NSIS/MSI |

Собирайте EXE и APK последовательно в одной рабочей копии. Эти клиентские команды не перезапускают Server/Storage. Для Android нужны SDK/NDK/JDK; debug может использовать сохранённое локальное HTTPS-доверие M51, release — нет. Обновляйте APK с прежней подписью. См. [Android](docs/MOBILE.md).

### Storage

.\meowwave.cmd storage-check выведет UUID/адрес. В desktop админке создайте одноразовый код привязки, затем .\meowwave.cmd storage-pair и .\meowwave.cmd storage. Для обновления — .\meowwave.cmd storage-build. Установите FFmpeg/FFprobe и необходимые зависимости на выполняющем работу узле; meowwave-storage doctor. [Команды и настройка](docs/DEPLOYMENT.md).

### Server и Storage на телефоне M51

    .\meowwave.cmd deploy status
    .\meowwave.cmd deploy --branch main
    .\meowwave.cmd deploy logs

Сборка ARM64 на ПК через WSL, доставка SSH в Debian/Termux. Для уже подготовленного телефона повторять init/migrate не нужно. Если изменился API fingerprint, обновляйте обе службы с одного коммита. [Полная инструкция M51](docs/server-migration.md).

### Дополнительные компоненты

- .\meowwave.cmd embeddings-setup — допуск выбранного Windows-устройства и установка анализатора; [подробности](docs/EMBEDDINGS.md).
- .\meowwave.cmd artwork-upscale-setup — необязательный Windows-апскейлер; [обложки](docs/ARTWORK.md).
- [Источники и диагностика](docs/MUSIC_PROVIDERS.md). [Загрузки](docs/DOWNLOADS.md).

## Разработка

[Документация по областям](docs/README.md) · [Правила для агентов](AGENTS.md) · [Проверки](docs/TESTING.md) · [OpenAPI](docs/openapi.yaml).
