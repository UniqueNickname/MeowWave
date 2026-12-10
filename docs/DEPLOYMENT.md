# Развёртывание MeowWave

**PROPOSED.** Инструкция относится к будущим подписанным сборкам. Бэкенд платформонезависим ([ADR-11](DECISIONS.md)): обязательные варианты размещения — Windows x86-64, Linux x86-64/ARM64 и Docker; Termux Android — опциональный экспериментальный вариант. Дистрибутив содержит бинарник, sample config без секретов, manifest SHA-256, номер схемы и инструкции для платформы. Первичная настройка: проверить подпись, выбрать приватный data root, bootstrap admin при локальном доступе, настроить TLS, адрес и порт через конфигурацию, применить миграции, проверить readiness, опубликовать только HTTPS. Не использовать секрет в командной строке или истории shell.

| Сервер | Установка и эксплуатация |
|---|---|
| Linux ARM64/x86-64 | Взять артефакт нужного ABI, отдельный пользователь службы, data root в /var/lib, права только на конфигурацию/папку сервиса. systemd с Restart=on-failure, readiness, лимитами и без привилегий root. |
| Windows x86-64 | MSI либо подписанный бинарник сервера, отдельный непривилегированный service account, сервис с graceful stop или Task Scheduler для частного режима. Data root под ProgramData и ACL, доступ по TLS через согласованный reverse proxy. |
| Docker | Официальный образ с фиксированной версией; каталог данных и конфигурация — через volume и переменные окружения/файл конфигурации, порт публикуется пользователем. Обновление подменой тега образа после проверки снимка БД; миграции выполняются при старте контейнера. |
| Termux Android ARM64 (опционально) | Экспериментальный вариант вне обязательной приёмки. Установить совместимые по источнику подписи Termux/Termux:Boot. Собрать под Android Bionic (Termux toolchain), подтвердить ABI SQLite и отсутствие Linux/glibc зависимостей. Разместить бинарник и данные в приватном HOME/APP storage, обеспечить ограниченные права и проверку доступного пространства. Запустить termux-services или упрощённый supervisor. В `~/.termux/boot/` разместить старт supervisor, первый раз открыть Termux:Boot. При необходимости wake-lock и исключение энергосбережения, проверить запуск после reboot/unlock, Doze, сети и отключения питания. |

Перенос сервера между устройствами и хостами: остановить процесс, перенести каталог данных или применить backup/restore на новом хосте, указать в конфигурации путь и порт нового размещения, проверить номер схемы, readiness и smoke. Пользовательские данные (каталог, аккаунты, плейлисты, статистика) сохраняются полностью; клиенты только вводят новый base URL, локальные профили и библиотеки не теряются ([ADR-22](DECISIONS.md)). Сервер не должен хранить ничего, привязывающего его к конкретному устройству или IP-адресу; постоянный идентификатор сервера (`server_id`) при переносе сохраняется и не зависит от адреса.

Удалённый доступ настраивается на этом уровне и не меняет сервер: первоначальная публикация — Cloudflare Quick Tunnel без покупки домена, временный домен выдаётся на время сессии публикации ([ADR-21](DECISIONS.md)). Постоянный вариант — собственный домен с постоянным Cloudflare Tunnel, Tailscale, reverse proxy или прямое подключение; выбор задаётся инфраструктурой и конфигурацией (значения лимитов и доверенных proxy — T-08, T-09 в [OPEN_QUESTIONS.md](OPEN_QUESTIONS.md)). Клиент переключается на новый адрес в настройках; проверка TLS обязательна для всех вариантов ([SECURITY.md](SECURITY.md)).

Обновление сервера: drain, online backup, проверить версию/подпись, запустить миграцию на копии, заменить бинарник, проверить health и smoke, хранить предыдущую версию и снимок для rollback. Нельзя запускать старый бинарник поверх несовместимой новой схемы. Сервер создаёт резервные копии ежедневно автоматически, доступно и ручное создание; срок хранения по умолчанию 30 суток и задаётся конфигурацией, просроченные снимки удаляются автоматически ([ADR-18](DECISIONS.md)). Бэкап вне устройства, шифрование, ротация, проверка восстановления. Восстановление из старого снимка не возвращает удалённые аккаунты и их персональные данные: журнал удалений применяется к восстановленной базе ([ADR-17](DECISIONS.md), [DATABASE_SERVER.md](DATABASE_SERVER.md)). Для опционального Termux не считать wake-lock гарантией 24/7: провести минимум 48 ч soak и reboot, при неудовлетворительном результате выбрать Linux ARM64/x86-64 или Docker.

Клиенты: Windows подписанный EXE/MSI с WebView2 deployment policy, Android APK `tauri android build --apk` через сборочную машину с JDK/SDK/NDK и подписанием, ABI согласован со списком устройств. Подпись пакета сохраняется между обновлениями. Для API major `/v1`, minor только additive, клиент сообщает версию; при несовместимости UI предлагает обновление, локальное аудио продолжает играть. Локальная миграция сначала резервирует БД и не меняет каталог аудио; откат проверяется. [Termux:Boot](https://github.com/termux/termux-boot), [Tauri Windows installer](https://v2.tauri.app/distribute/windows-installer/), [Tauri APK](https://v2.tauri.app/distribute/google-play/).

## Целевое размещение владельца (ADR-23/24)

Server и Storage могут работать совместно на Samsung M51 или Windows-ПК либо раздельно (ADR-26). Центральный процесс хранит БД и миниатюры, Storage — файлы на выбранном диске. Проверить устойчивость Termux/фонового процесса, питание, охлаждение, перезапуск и доступность API; ПК может выключаться каждую ночь. Раздельные endpoints и стабильные IDs, TLS, без привязки к домену или туннелю; проверить прямую раздачу из внешней сети и условия транспортного провайдера. Storage autostart независимо от клиента, но пополнение только по сохранённой политике главного администратора. Резервное копирование БД и диска отдельно, reconcile после восстановления. [SHARED_STORAGE.md](SHARED_STORAGE.md).

ADR-26, DEPLOY-01/02: проверить native Android ARM64/Termux или совместимый статический build, не предполагать совместимость обычного Linux ARM64. Перенос: остановить writer, проверить snapshot/ключи/deletion journal, скопировать storage registry и объекты с digest, сохранить server_id/node_id, сменить пути/endpoint, reconcile и rollback. Не запускать два одинаковых ID. Клиентский профиль сохраняется по ADR-22. Runtime модели только в Windows-клиенте, не в Android, Server или Storage.

STORAGE-03 (продолжение): CI 48333365758 для 2853af6 прошёл. Нативные `pair` и `run` в `apps/storage`: pairing через скрытый ввод, credential в отдельном локальном файле `node-credential.json` (корень должен принадлежать выделенному пользователю; на Windows ACL наследуются), HTTPS/loopback HTTP, запрет redirects, ограничение тела/timeout, heartbeat 15 секунд и reconnect с backoff до 30 секунд. При 401/403 необходим повторный pairing. `run` пока только heartbeat, не HTTP-раздача и не worker; реальные Windows/Termux и новый CI ещё открыты.

Пример для PowerShell (заранее создайте приватный корень, не размещайте в публичной папке):

```powershell
cargo run --locked -p meowwave-storage -- check D:/MeowWaveStorage 80000000000 5000000000
# В owner API выдайте pairing для напечатанного node_id и endpoint Storage.
cargo run --locked -p meowwave-storage -- pair D:/MeowWaveStorage 80000000000 5000000000 https://server.example
cargo run --locked -p meowwave-storage -- run D:/MeowWaveStorage 80000000000 5000000000
```

Токен не передавать аргументом; процесс `run` держит эксклюзивную блокировку корня. Не публиковать credential и SQLite/WAL; переносить их в защищённом backup. На Windows ограничить ACL корня, на Unix создать корень с mode 0700. Endpoint для раздачи не равен адресу центрального Server; HTTP-раздача пока отсутствует.

STORAGE-06 (direct HTTP): отдельная команда `serve` слушает loopback; локально проверяет подпись Ed25519, scope/issuer/audience/expiry, затем live authorization Server перед каждым GET/HEAD. Только известный digest и локальный verified_bytes с повторной SHA-256 проверкой; размер до 40 MiB, поток 64 KiB, до 4 одновременных read, Range/If-Range/ETag/206/416. При отказе Server fail-closed; HTTPS завершается доверенным туннелем. Старые pairing без read_public_key требуют повторного pairing. Фактическая публикация, client fallback и новый CI ещё открыты.

Для прямой раздачи после нового pairing: `cargo run --locked -p meowwave-storage -- serve D:/MeowWaveStorage 80000000000 5000000000 127.0.0.1:8788`. HTTPS endpoint Storage направляется на этот loopback порт. Не логировать Authorization и тела контрольных запросов. `run` остаётся heartbeat-only диагностикой.

## Запуск текущего Storage на Windows и Termux

Для аудио worker необходим ffprobe в PATH пользователя, от которого запускается Storage; для изображений встроен декодер. Сервер не хранит аудиобайты. Подготовьте приватный существующий каталог (на Termux предпочтительно внутренний каталог приложения, не shared storage) и выполните сборку `cargo build --locked -p meowwave-storage --release` для целевой ОС. Обычный Linux ARM64 binary не гарантирует совместимость Termux.

Команда `check` печатает стабильный node ID. Создайте pairing в owner UI, затем `pair ROOT BUDGET_BYTES RESERVE_BYTES SERVER_ORIGIN`; код вводится скрыто. Повторите pairing старых узлов без read_public_key. `serve ROOT BUDGET_BYTES RESERVE_BYTES 127.0.0.1:8788` запускает heartbeat, сверку, worker и прямую HTTP-раздачу. `run` выполняет heartbeat/сверку/worker без HTTP. Публичный HTTPS адрес Storage должен вести на его loopback endpoint через доверенный туннель, отдельный от API Server. Не публикуйте credential или sources.json и не логируйте Authorization.

### Разрешённые источники

Worker использует приватный файл ROOT/sources.json. Пример ниже — схема, НЕ действующая запись. Замените digest на SHA-256 своего файла, provider/external_key — на существующий стабильный дескриптор записи, permission — на документированное основание права хранения и раздачи. Для обложки указывается конкретный release_id. Наличие ID YouTube/SoundCloud не подтверждает право на раздачу; автоматическая загрузка без основания запрещена.

```json
{
  "entries": [
    {
      "provider": "youtube",
      "external_key": "abcdefghijk",
      "file": "my-track.m4a",
      "sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
      "permission": "Собственная запись, разрешена раздача указанным пользователям"
    },
    {
      "release_id": "00000000-0000-0000-0000-000000000001",
      "file": "cover.png",
      "sha256": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
      "permission": "Собственная обложка, разрешено распространение"
    }
  ]
}
```

Вместо file допустим явно разрешённый HTTPS url без query/redirect/credentials. Локальные file берутся только из ROOT/incoming и должны быть простыми именами. Хеш в Windows: `(Get-FileHash -Algorithm SHA256 -LiteralPath "D:/MeowWaveStorage/incoming/my-track.m4a").Hash.ToLowerInvariant()`; Termux: `sha256sum FILE`. Файл манифеста перечитывается на каждом цикле. Без него задания остаются в очереди, с несовпадающим descriptor — RIGHTS_UNVERIFIED; после исправления повторите failed job или ручной batch. Максимальный размер аудио 40 MiB, изображения 8 MiB. Конкурентность текущего worker 1, даже если общий серверный лимит выше. Автопополнение off приостанавливает автоматические задачи, но не запрещает чтение или явный manual batch.

### Автозапуск

Windows PowerShell (под выделенным пользователем, после pairing, не запускайте одновременно ручной процесс):

```powershell
.\scripts\storage\install-windows.ps1 -Binary ".\target\release\meowwave-storage.exe" -Root "D:\MeowWaveStorage"
Start-ScheduledTask -TaskName "MeowWave Storage"
# Stop-ScheduledTask -TaskName "MeowWave Storage"
# Unregister-ScheduledTask -TaskName "MeowWave Storage" -Confirm
```

Запуск при входе пользователя; Task Scheduler перезапускает до трёх раз с интервалом 1 минута. Это не системная служба до входа пользователя.

Termux (установите Termux:Boot из совместимого источника и откройте один раз; используйте нативный бинарник и ffprobe):

```sh
bash scripts/storage/install-termux.sh "$HOME/bin/meowwave-storage" "$HOME/meowwave-storage"
```

Boot launcher не содержит секретов; wake-lock не гарантирует 24/7. Для отключения удалить только launcher `~/.termux/boot/meowwave-storage` и остановить собственный процесс. Проверить reboot и 48h soak отдельно.

### Проверка и резервное копирование

1. Сохранить server backup, ключи, storage root (включая registry, credential, manifest и объекты) в защищённое место после остановки writer. Не копировать активную SQLite без согласованного backup.
2. Восстановить на новом хосте с тем же ID; при смене адреса повторно выполнить pairing. Не запускать два узла с одним ID.
3. Проверить inventory ready/pending, вручную запланировать допустимый файл, проверить completion, скачать с двух разных клиентов.
4. Остановить Storage во время чтения, убедиться, что клиент переходит на известные источники; перезапустить, проверить сохранение policy и очередь. Тестировать повреждённую копию только на отдельной тестовой базе.
5. Проверить реальный внешний HTTPS endpoint, RAM/диск/скорость на телефоне и ПК. Пока это ручная приёмка, не выполненная в CI.

Удаление общей копии: owner UI → выбрать конкретный объект и подтвердить полный SHA-256. Операция ставится в очередь даже при offline Storage; после подключения выполняется только над зарегистрированным управляемым путём при отсутствии read streams. Не удалять файлы вручную при активном процессе. Pending при ошибке локального реестра требует диагностики root и восстановления registry; не удалять произвольные файлы или обходить проверку. Ручной batch восстанавливает допустимые копии при необходимости.

### Автоматическое разрешение известных дескрипторов

Вместо записи каждого трека в sources.json можно настроить доверенный каталог прав в ROOT/source-catalog.json (пример схемы, не реальный сервис):

```json
{
  "resolve_url": "https://licensed.example/resolve",
  "providers": ["youtube", "soundcloud"],
  "artwork": true,
  "authority": "Документированное разрешение правообладателя"
}
```

Запрос GET передаёт только provider + external_key либо release_id; ответ 200 JSON содержит url (HTTPS, тот же origin, без query/credentials/redirect), sha256 и permission (основание разрешения на общее хранение/раздачу). 204/404 означают отсутствие разрешённой копии. Worker проверяет digest и фактический media независимо от ответа. 5xx/timeout — retry. Конфигурация только в приватном root, не в публичном API/клиенте. Без разрешённого каталога или индивидуального источника произвольный ID не скачивается на общий Storage. Этот механизм требует реального доверенного каталога владельца; не является автоматически действующей интеграцией YouTube/SoundCloud.

### Короткие команды Windows

`meowwave.cmd storage-build` собирает release; `storage-check` создаёт приватный root при необходимости и печатает ID и endpoint; `storage-pair` читает код интерактивно; `storage` запускает `serve` (heartbeat, worker, HTTP). Настройки `MEOWWAVE_STORAGE_ROOT`, `MEOWWAVE_STORAGE_BUDGET_BYTES`, `MEOWWAVE_STORAGE_RESERVE_BYTES`, `MEOWWAVE_STORAGE_SERVER_ORIGIN`, `MEOWWAVE_STORAGE_LISTEN`, `MEOWWAVE_STORAGE_ENDPOINT` описаны в корневом `.env.example`. Они предназначены для Windows launcher, не меняют CLI Storage и не заменяют owner policy. Endpoint в настройках владельца должен совпадать с доступным клиентам адресом; переменная ENDPOINT лишь печатается при check. Pairing token и credential не передаются через env. Автозапуск по-прежнему настраивается отдельно через `scripts/storage/install-windows.ps1`.
