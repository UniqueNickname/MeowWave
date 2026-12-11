# Общее хранилище MeowWave (ADR-23/24)

Статус: REQUIRED для архитектуры и сценариев владельца; конкретные схемы/протоколы ниже PROPOSED до реализации. Telegram исключён. Не путать центральный сервер и отдельный Storage.

## Распределение ответственности

- Центральный сервер (целевой хост старый телефон, платформа переносима): SQLite, пользователи, каталог, устойчивые дескрипторы источников, реестр общих копий, очередь, настройки пополнения, миниатюры. Не принимает, не проксирует и не сохраняет аудио. Рекомендации и очередь работают при выключенном ПК.
- Storage (на том же M51, на Windows-ПК или отдельно): отдельный Rust-процесс, музыка и обложки на выбранном диске, технический реестр SQLite, HTTP-раздача и worker пополнения. Не зависит от открытого клиента. Никаких обязательных облачных сервисов. Стабильный node_id, адрес может меняться. Первая версия — один узел; возможность нескольких в модели, без P2P/репликации.
- Клиент: локальное аудио, кэш обложек, получение по разрешению и проверка файлов, внешний fallback. Веб UI не получает credentials Storage или произвольные пути. Анализ только в Windows-клиенте над готовой локальной загрузкой (ADR-27).

## Сквозной сценарий (REQUIRED)

A ищет песню: каталог и провайдеры автоматически, без выбора/разрешения на запрос. Если неизвестная запись реально получена/воспроизведена, регистрируются каноническая или provisional запись, стабильный provider + external_key, исходная публичная страница (если есть), provenance, длительность и доказательства успешного получения; не сохранять истекающие CDN URLs, cookies, токены. Данные и намерение пополнения идемпотентно фиксируются на телефоне даже при выключенном ПК. При временно недоступном телефоне сохраняется локальный outbox, повтор при восстановлении связи; не блокировать звук.

B ищет ту же запись: сначала точный канон каталога; при воспроизведении локальная проверенная копия → подтверждённый объект доступного Storage → ранее успешно использованный внешний дескриптор (fresh resolve) → другие совместимые известные источники → новый поиск с проверкой версии. Не сканировать все источники заново, если достаточная идентичность и известный рабочий источник уже есть; общий пользовательский поиск всё равно может возвращать дополнительные релевантные записи. Если ПК выключен, обход без ожидания долгого сетевого timeout. В случае 404/timeout/обрыва/неверного digest переходим к следующему пути; не объединяем разные версии. При смене источника не склеивать байты разных объектов. Если все отказали — стабильная локализованная ошибка. При доступном хранилище B получает файл напрямую с ПК; телефон выдаёт только разрешение. Общее хранение и раздача допускаются для контента с соответствующими правами; наличие внешнего descriptor само по себе этого не доказывает. Никакого DRM или обхода контроля доступа.

## Управление пополнением (REQUIRED)

Главный аккаунт переключает persistent auto_fill_enabled на телефоне в admin UI. Значение действует и при offline узле. Выключено — не брать новые автоматические задачи, очередь накапливается, существующие файлы раздаются. Включено — при online worker обрабатывает очередь с лимитами. Ручное действие «Скачать всё недостающее» создаёт batch с явным scope, может запланироваться при offline, не меняет auto_fill_enabled. PROPOSED: false при первом запуске; выключение останавливает активную автоматическую работу на безопасной точке; повторный ручной batch дедуплицируется; ручная отмена отдельна от auto_fill. Отсутствие свежей политики/аренды — не начинать новую загрузку. Смена настройки versioned/CAS, role+owner проверка сервером, аудит.

PROPOSED очередь: успешное получение/прослушивание, лайк, пользовательский download, добавление в личный плейлист, сохранённый альбом (известные треки) создают один intent на канон. Простой поиск, рекомендации, просмотр альбома и импорт каталога не ставят все результаты на загрузку. Если у track ещё нет проверенного источника — resolve job, не ложное ready. Снятие лайка не удаляет общий объект. Политика триггеров и максимальный размер диска конфигурируемы; автоматическое улучшение качества не включать без решения.

## Модель данных (PROPOSED)

Существующие recordings, recording_sources, releases, release_tracks остаются каноном. Новые поля/таблицы — проект, не текущий SQL:

| Сущность | Поля и ограничения |
|---|---|
| storage_nodes | id, credential fingerprint, endpoint(s), generation, last_heartbeat, capabilities, disk summary, enabled/revoked. Online вычисляется по свежести heartbeat/health, отдельно от присутствия файла. |
| audio_assets | id, recording_id, originating_source_id, sha256, size_bytes, format/container/codec, bitrate, sample_rate, duration_ms, fingerprint, verification_state; разные кодеки — разные assets, уникальность digest для физической копии. |
| artwork_assets | id, release/artist/recording association, provenance, content digest, size, dimensions, variant, revision; подробности ARTWORK. |
| storage_objects | node_id, asset/object_id, opaque object_key, hash, size, status, verified_at, generation; unique(node_id,object_key). Абсолютные пути только в локальной конфигурации Storage. |
| storage_jobs | id, canonical target, kind (audio/artwork/resolve), priority, status, attempt, next_attempt_at, lease_until, fence, error_code, batch_id/intent, idempotency_key. Один активный intent на цель и профиль качества. |
| storage_policy | singleton/owner, auto_fill_enabled, revision, limits; ручные batches и audit отдельно. |

Отделить состояние файла ready/missing/corrupt от состояния узла online/stale/revoked. Истёкший heartbeat не стирает inventory. Merge канона сохраняет asset/source links и объединяет pending intents без потери истории. Восстановление центрального backup не доверяет старой ready-карточке до сверки node generation/inventory.

## Протокол (PROPOSED, API ещё не существует)

Регистрация узла через одноразовое административное pairing; отдельная от пользовательской сессии отзывная credential, least privilege: heartbeat, claim/renew/complete собственных jobs, scoped inventory. Сервер фиксирует trusted endpoint, проверяет identity узла и не принимает arbitrary URLs от обычных клиентов. Heartbeat сообщает instance generation, состояние worker, ёмкость и адрес; stale threshold и reconnect конфигурируемы. Job claim транзакционный, lease+fence; старый worker не завершает задачу после переаренды. Backoff с jitter/Retry-After, bounded attempts, явные retry/failed. Состояние persisted; после reboot недокачанные файлы reconciled, не ready.

Клиент получает на центральном API короткоживущее scoped read-разрешение на конкретный asset/node, связанное с account/device и expiry; Storage проверяет подпись, issuer, audience, scope, expiry и отзыв (короткий TTL, при отзыве/устаревшем состоянии deny). Не принимать абсолютный путь, произвольный URL или секрет в логах; HTTPS за проверенным туннелем или локальная согласованная схема доступа. Endpoint недоступен — быстрый fallback. GET/HEAD и Range, Content-Length, strong ETag на digest; 206/416, If-Range, resume только того же объекта. Полный файл проверяется до регистрации; существующий WinRT-плеер сначала может получать полную копию, реальный progressive stream отдельный срез. Центральный API никогда не становится relay. Проверить реальную доступность из внешней сети, пропускную способность и условия выбранного транспорта; ADR-21 не гарантирует пригодность Quick Tunnel для аудиораздачи.

## Диск и восстановление (PROPOSED)

```text
D:/MeowWaveStorage/
  audio/<hash-prefix>/<sha256>.<ext>
  artwork/<hash-prefix>/<sha256>.<ext>
  temporary/
  quarantine/
  storage.sqlite
  config.toml
````

Проверять actual MIME/container/codec, размер, длительность, допустимость версии, SHA-256, по возможности fingerprint; digest равен только идентичным байтам, не доказательство идентичности записи. Не маркировать MP3 как M4A и не выдавать транскодированный lossy за lossless. Писать .part в том же FS, fsync, atomic rename, commit inventory, затем ack; crash между шагами восстанавливать сверкой. Не перезаписывать ручные файлы; symlink/reparse/path traversal отклоняются. При недостатке диска не запускать новые jobs, показать состояние. Общее хранилище накопительное, не применять 14-дневную очистку. Удаление общего файла только явным админским действием с проверкой references/lease; метаданные остаются. Бэкап центральной БД и резервная копия общего диска — разные операции; восстановление через inventory reconcile, потерянные объекты ставятся в retry при наличии допустимого источника.

## Приёмка

AC-22…26; задачи [CATALOG_STORAGE_PLAN.md](CATALOG_STORAGE_PLAN.md). Реальное тестирование на телефоне и Windows-ПК с выключением/включением, двумя пользователями, сменой endpoint, повреждёнными файлами, недостатком диска и сетевыми обрывами обязательно.

## Переносимость (ADR-26, приоритет над предыдущими примерами)
Server и Storage могут работать на одном телефоне/ПК или раздельно. Упоминания «телефон выдаёт, ПК раздаёт» — вариант размещения, не ограничение. При совместном размещении аудио в корне Storage, не в БД/API Server. При переезде остановить исходный writer, перенести и проверить snapshot, server_id/node_id, ключи авторизации, deletion journal, политику/очередь, миниатюры, storage.sqlite и объекты с digest; конфигурируемые пути/endpoint, reconcile, rollback. Не запускать две копии с одинаковым ID. Смена адреса клиента сохраняет профиль по ADR-22. M51: 6 ГБ RAM, 128 ГБ, 105,2 ГБ свободно после сброса по измерению владельца. PROPOSED: лимит 80 ГБ и резерв места. Проверить ARM64 Termux и Windows на реальных хостах, не считать Linux ARM64 бинарник доказательством Android-совместимости. Storage не выполняет inference даже на ПК.

### Блок 3: начальный срез STORAGE-02 (частично)

Миграция `0051_shared_storage.sql`: отдельные таблицы политики, pairing, узлов, assets, физических объектов, связей, batches и очереди. Auto-fill выключен по умолчанию, heartbeat не меняет физический inventory, активные jobs дедуплицируются. Тест `shared_storage.rs` проверяет upgrade с версии 50, ограничения и повторное открытие. API, авторизация, worker, reconciliation и UI ещё не реализованы; CI не подтверждён. AC-25/26 открыты.

STORAGE-04 (частично): `0052_storage_intents.sql` сохраняет общие намерения пополнения транзакционно при лайке, доступной локальной копии, плейлисте, сохранении альбома и положительном playback; backfill существующей коллекции. Наличие provider descriptor само по себе не создаёт job и не разрешает раздачу. Resolve и artwork jobs ещё не исполняются; lease/claim, источники, manual batch и worker остаются открыты. `storage_intents.rs` проверяет дедупликацию, сохранение после reopen, upgrade и отсутствие job от простой публикации. CI не проверен.

STORAGE-03 (частично): `apps/storage` — отдельный workspace binary и локальный реестр, стабильный node_id, эксклюзивная блокировка корня, лимит/резерв диска, проверка SHA-256 и атомарное сохранение `.blob`, сверка после restart, отказ от symlink/reparse и перезаписи corrupt объекта. `check`/`stage` — локальные диагностические команды; `verified_bytes` не означает проверку формата, версии или прав и не публикуется в центральный реестр. Heartbeat, pairing, MIME/codec validation, cleanup orphan .part, перенос и HTTP остаются открыты. Rust CI и реальные хосты не проверены.

STORAGE-02/05 (частично): `GET/PUT /v1/admin/storage/policy` — чтение и CAS-изменение auto-fill, disk budget и concurrency только исходным bootstrap-admin с активной ролью admin; нет зависимости от online Storage. Используются текущие Idempotency-Key receipts и audit; повтор не меняет revision. При утрате owner доступ закрыт до отдельного решения о передаче владения. OpenAPI и типы обновлены; тесты добавлены, но не запущены в этом окружении. Pairing/heartbeat, admin UI и worker не закрыты.

STORAGE-02 (протокол, частично): owner выдаёт одноразовый pairing на 5 минут для конкретного node_id и доверенного endpoint (HTTPS или loopback HTTP); отдельная credential хранится в виде hash, повторный pairing меняет generation и credential. Heartbeat обновляет disk summary и возвращает политику; stale через 60 секунд, отзыв не удаляет inventory. Endpoint может измениться только через повторное pairing владельцем. OpenAPI/types и тесты добавлены. Клиент Storage ещё не вызывает эти API; restart generation, scoped read tickets, claim/fence и реальная сеть не подтверждены.

STORAGE-03 (продолжение): CI 48333365758 для 2853af6 прошёл. Нативные `pair` и `run` в `apps/storage`: pairing через скрытый ввод, credential в отдельном локальном файле `node-credential.json` (корень должен принадлежать выделенному пользователю; на Windows ACL наследуются), HTTPS/loopback HTTP, запрет redirects, ограничение тела/timeout, heartbeat 15 секунд и reconnect с backoff до 30 секунд. При 401/403 необходим повторный pairing. `run` пока только heartbeat, не HTTP-раздача и не worker; реальные Windows/Termux и новый CI ещё открыты.

STORAGE-04 (серверная аренда, частично): `0054_storage_job_leases.sql`, `storage_queue.rs` — transactional claim по kind и актуальной policy revision, heartbeat/disk/concurrency gates, lease 60 секунд, generation/fence, восстановление просроченных/отозванных leases с backoff+jitter, максимум 6 попыток. `renew` прекращается при отключении auto-fill (исключение — действующий manual batch). `fail` сохраняет receipt, повтор ACK не меняет состояние; старый fence не может изменить текущий job. OpenAPI/types и integration fixture добавлены. Success completion и получение/валидация файлов, manual batch/UI ещё не подключены. Новый CI не подтверждён.

STORAGE-04/05 (manual batch и мониторинг, частично): `0055_storage_batch_receipts.sql`, `storage_queue_admin.rs` — owner API `GET /v1/admin/storage/queue` (counts, последние 100 приоритетных задач и 50 batches), `POST /v1/admin/storage/batches` с scope `all_intents`, отдельные cancel/retry, idempotency и audit. Batch не включает auto-fill, сохраняется offline, дедуплицирует активные задачи и не перезагружает ready при offline node; отмена отзывает running lease, оставляет автоматические намерения. Тесты/контракты добавлены; UI и полноценная загрузка ещё открыты, CI не подтверждён.

STORAGE-05 (клиентский admin-срез): `features/manage-storage` в AccountPage, нативные Tauri commands с действующей сессией, запрет доступа владельца проверяется на сервере; 403 скрывает панель без выдачи node credential. Политика, лимиты, узлы и диск, выдача одноразового pairing, отзыв, counts, batch/cancel/retry и явное обновление. RU/EN, UI-kit, семантические токены. Успешный worker ещё не подключён, поэтому ручная кнопка планирует, а не обещает скачанные файлы; инвентарь объектов и реальная UI-приёмка остаются открыты. Новый CI не подтверждён.

STORAGE-06 (начальный срез): CI 48338767576 для 862fe14 зелёный. Server выдаёт подписанный Ed25519 ticket на 60 секунд только для verified/ready, свежего узла и актуальной generation, точного digest/size, поддерживаемого codec/container. В ticket scope, issuer (ключ Server), node, asset, account/device/session; отдельный node API проверяет подпись и текущий отзыв/состояние. Pairing передаёт публичный ключ для pinning. Нет аудиобайтов в Server. Пока не подключены HTTP-раздача Storage, клиентский fallback и публикация ready из worker; новый CI не подтверждён.

STORAGE-06 (direct HTTP): отдельная команда `serve` слушает loopback; локально проверяет подпись Ed25519, scope/issuer/audience/expiry, затем live authorization Server перед каждым GET/HEAD. Только известный digest и локальный verified_bytes с повторной SHA-256 проверкой; размер до 40 MiB, поток 64 KiB, до 4 одновременных read, Range/If-Range/ETag/206/416. При отказе Server fail-closed; HTTPS завершается доверенным туннелем. Старые pairing без read_public_key требуют повторного pairing. Фактическая публикация, client fallback и новый CI ещё открыты.

STORAGE-06 (Windows client): нативный fetch scoped ticket, прямой HTTPS/loopback GET с коротким connect timeout, без redirect/proxy; сверка Content-Length/MIME/ETag/SHA-256, временный файл, WinRT duration check и profile scope. Playback пробует Storage после managed local, затем существующий external source; download также пробует Storage, но managed persistence пока только M4A/AAC (другие форматы не переименовываются). При неудаче временный файл удаляется, без склеивания байтов. Server integration fixture проверяет unauthorized, digest scope, tamper, stale node, logout; локальный range test и URL validation добавлены. Worker публикации, fallback между всеми провайдерами, Android и живой сквозной тест остаются открыты; CI нового среза не подтверждён.

### Блок 3: worker, публикация, сверка и эксплуатация (текущий статус)

- STORAGE-02: pairing, node credentials/generation, owner-only политика, миграции 0051–0056, claim/renew/fail/describe/complete/inventory, scoped audio/artwork tickets; OpenAPI и generated types.
- STORAGE-03/04: отдельный Storage, защищённый root и стабильный node ID, автоматический worker (одна задача за цикл) по устойчивым дескрипторам центрального каталога через общие нативные адаптеры. Проверка SHA-256, формата, длительности (ffprobe), декодирование изображений, disk budget/reserve, атомарная запись; completion receipt с fence, повтор ACK, manual batch, retry. Неизвестные права не означают разрешение на общее хранение.
- STORAGE-05: owner UI RU/EN с состоянием узлов, диском, политикой, очередью, pairing и инвентарём (ready/pending/missing/corrupt). Для retry после ошибки источника используется существующая кнопка.
- STORAGE-06: прямые GET/HEAD/Range, проверка ticket и текущего отзыва, SHA-256/ETag/size; Windows fallback local → Storage → до 8 известных совместимых дескрипторов, повторное наблюдение успешного источника; полноразмерная обложка загружается при открытии альбома с fallback на кэш/миниатюру. Android audio runtime остаётся в этапе 5.
- STORAGE-07: сверка известных digest по страницам, CAS по observed_at, восстановление lost/missing/corrupt, карантин вместо перезаписи повреждённого объекта; отдельная политика retention, SHA-256 не служит доказательством идентичности разных записей.
- STORAGE-08: scripts/storage/install-windows.ps1 (Task Scheduler, при входе пользователя) и install-termux.sh (Termux:Boot), конфиг путей и узлов, инструкции [DEPLOYMENT.md](DEPLOYMENT.md).

**Не закрыто:** автоматический поиск и подтверждение идентичности ранее неизвестного источника; более широкий поиск по версии после исчерпания известных источников; сквозные проверки реального телефона, ПК, двух клиентов, переезда, внешней сети, reboot, производительности. Один последовательный worker не обещает параллельность выше 1. Реальные AC-24…26 не считаются пройденными по fixture. Полный CI текущей версии ещё не подтверждён; Graphify AST rebuild требуется в рабочем checkout.

STORAGE-07: owner-only удаление физической копии добавлено (0057_storage_deletions). UI показывает до 50 крупнейших готовых/повреждённых объектов, количество связей и подтверждение полным SHA-256. Сервер сверяет размер и число ссылок, запрещает действие при активной задаче на узле или связанной записи/релизе, пишет audit и idempotency receipt, сразу блокирует чтение и publication на узле до завершения удаления. Узел получает намерение по credential, ждёт освобождения всех read slots, удаляет только зарегистрированный регулярный файл внутри управляемого корня, ACK повторяемый; stale inventory не восстанавливает ready. После ACK физические связи удаляются, audio/artwork assets, запись, коллекции и история остаются; ручной batch может снова получить допустимую копию. При недоступном узле операция остаётся pending, при утрате локального реестра неизвестный файл не удаляется. Тесты: ссылка/lease conflict, revoke read, ACK replay, metadata preservation, отказ от незарегистрированного пути. CI базового коммита 7b01162 (48368602345) прошёл; новый CI не подтверждён.

STORAGE-04/06: automatic acquisition from stable provider IDs through the shared native adapters; no per-track manifest or separate resolver. Owner policy controls scheduling, the operator is responsible for restricting the library to authorized media, and exact source/duration observations prioritize verified client downloads. Unknown sources are not silently attached. Live provider and device acceptance remain open.

STORAGE-04 (автоматическое пополнение): прежние sources.json и source-catalog.json удалены из runtime без режима совместимости. `packages/native-music` содержит общие адаптеры клиента и Storage. Новый успешный native download атомарно записывает availability в outbox вместе с точным provider/external_key и проверенной длительностью; Server (0060) сохраняет наблюдение отдельно от канонических метаданных, ставит/приоритизирует resolve, не дублирует активную задачу или готовый объект. Storage получает дескрипторы по node lease, скачивает независимо от клиента, проверяет ffprobe, SHA-256, диск, продлевает heartbeat/lease и публикует completion. Обложки разрешаются по MusicBrainz release/release-group MBID. Переменные разрешений не требуются; оператор отвечает за разрешённый объём библиотеки. Доступность источника не является правом распространения. Реальные тесты провайдеров, Termux и Windows CI ещё требуют подтверждения. Graphify rebuild в рабочем checkout.

Новые worker-загрузки хранятся в именованном дереве исполнителя и релиза, с реальным расширением файла. Локальный реестр сопоставляет SHA-256 с относительным путём. Служебная команда stage сохраняет прежний диагностический формат. Старые blob-объекты остаются читаемыми, автоматический перенос не выполняется.

Artist/album sidecars: a bounded Deezer metadata lookup matches artist, recording title and duration. Unambiguous artwork is decoded and staged with the correct extension and counted against the disk budget; missing or ambiguous artwork does not fail the audio job. A unique matched album name can fill a missing display placement without changing canonical catalog identity. Local sidecars are not advertised as shared artwork assets; separately scheduled release artwork retains the existing shared publication protocol.

Очистка истории очереди (owner-only): скрывает failed/completed/cancelled задачи и ручные пакеты без активных задач из списка и счётчиков. Queued/running/retry, durable intents, файлы и служебные receipts остаются неизменными. Операция идемпотентна и записывается в audit log.

Storage placement fallback: successful client downloads include the actual display artist/album/year/disc/track used for local placement. The server persists these hints only with the verified source observation and uses them when catalog metadata is missing. Existing files are not relocated automatically; older clients can omit these hints.

Storage reuses the exact allowlisted artwork URLs observed by the client when the album/artist names agree. Missing files may be assigned a corrected path on re-download; files still present are never silently moved or overwritten. Remove an incorrect shared copy through the admin deletion flow and schedule the missing object again.

New nodes create only the temporary working directory at startup; legacy audio/artwork directories and quarantine are created on demand. The unused incoming directory is no longer created. Existing directories are not automatically deleted.

При первом heartbeat, восстановлении после offline или изменении ревизии включённой политики узел инициирует сверку недостающих копий известных серверу локально доступных записей. Ready на отозванном/выключенном узле не препятствует восстановлению; временно offline включённые узлы сохраняют учёт копий. Активные задачи дедуплицируются, обычный heartbeat не перезапускает failed бесконечно. Автопополнение не включает политику самостоятельно. Storage получает аудио из источника, не копирует байты напрямую с клиентского диска.

### Автоматическая сверка библиотеки

Автопополнение включено по умолчанию (миграция 0064 также включает ранее выключенную политику с новой ревизией). Каждый heartbeat сверяет все сохранённые намерения, независимо от текущей доступности локального файла. Активные задания и готовые копии на действующих узлах дедуплицируются. Окончательно неудачные задания повторно планируются при новом подключении или смене ревизии политики, но не на каждом heartbeat. Явное удаление администратором не должно немедленно восстанавливать удалённый объект; новое наблюдение успешной клиентской загрузки сохраняет прежнюю возможность пополнения. Ручное планирование и отображение пакетов убраны из интерфейса; API совместимости и отдельный повтор ошибочной задачи сохранены. Выключатель автопополнения остаётся ручной паузой.
