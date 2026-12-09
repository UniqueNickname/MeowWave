# API MeowWave

**PROPOSED.** Контракт [openapi.yaml](openapi.yaml) использует OpenAPI 3.1, JSON, base URL сервера и префикс `/v1`. UUID, время RFC 3339 в UTC. Health публичен и не раскрывает детали. Bootstrap использует пароль, приглашение или refresh. Остальные маршруты требуют bearer токен устройства. Для ресурсов вне области пользователя сервер возвращает 404; отсутствие роли для административного маршрута — 403. Изменения состояния через прямые маршруты фиксируются в том же change log, что sync. Клиент отправляет конкретное пользовательское действие по одному выбранному пути.

Курсор непрозрачен и привязан к пользователю, фильтру, сортировке и версии данных. `limit` по умолчанию 50, максимум 250. При `has_more=true` ответ содержит курсор продолжения. Snapshot и pull используют независимые курсоры. Запросы чтения безопасны для повтора. Объявленный в схеме `Idempotency-Key` привязан к устройству, маршруту и каноническому телу. Повтор возвращает исходный результат, конфликт digest даёт 409. Тело операции sync валидируется по её виду. Отсутствие after_item_id означает начало списка, recording_id обязателен при insert. Для wave поля семени опускаются, radio требует и seed_kind, и seed_id. Пропущенная дата указанной точности не заменяется фиктивной датой. Restore принимает ID ранее проверенного плана. Временные креды не журналируются и не попадают в общие receipts. Для одноразовой выдачи сервер хранит зашифрованный ответ отдельно на ограниченный срок. После истечения срока тот же ключ сообщает о состоявшейся операции, администратор может явно выдать новый код.

Ошибки: 400 `VALIDATION_FAILED`, 401 `AUTH_INVALID_CREDENTIALS/AUTH_SESSION_EXPIRED/ACCOUNT_DELETED`, 403 `AUTH_FORBIDDEN/EMBEDDING_MODEL_NOT_ADMITTED`, 404 `PLAYLIST_NOT_FOUND/TRACK_NOT_FOUND/ARTIST_NOT_FOUND/RELEASE_NOT_FOUND/EMBEDDING_MODEL_NOT_FOUND`, 409 `SYNC_CONFLICT/IDEMPOTENCY_MISMATCH/EMBEDDING_TRUST_CONFLICT`, 410 `CURSOR_EXPIRED`, 429 `RATE_LIMIT_EXCEEDED`, 503 `SERVICE_UNAVAILABLE`. Внешняя запись с отсутствующим источником допустима, приложение переводит это в `TRACK_SOURCE_UNAVAILABLE`. Клиент сам локализует code и safe params. Ошибки отдельной операции batch не превращают весь HTTP-ответ в 409.

При выдаче приглашения тот же `Idempotency-Key` возвращает исходный код в течение 60 секунд, пока приглашение активно. После использования приглашения или окончания окна повтор возвращает 409 `AUTH_INVITE_ALREADY_ISSUED`. Конфликт имени при регистрации возвращает 409 `AUTH_USERNAME_TAKEN` и сохраняет действие приглашения.

Каталог доступен активным аккаунтам. Список по умолчанию сортируется по дате добавления от новых к старым, параметр `sort=title` сортирует по ключу названия. ID служит вторичным ключом для записей с одинаковыми датами или названиями. Список возвращает канонические записи, а запрос по старому ID возвращает метаданные текущей канонической записи.

При добавлении записи `Idempotency-Key` привязан к аккаунту и устройству. Повтор с исходным телом возвращает сохранённый ответ `201`, в том числе после правки каталога. Повтор с изменённым телом возвращает `409 IDEMPOTENCY_MISMATCH`. Заявленные ISRC и MBID сохраняются для последующей проверки соответствия. Источник метаданных и сведения об отправителе отсутствуют в общедоступном ответе.

`PUT /v1/catalog/recordings/{recording_id}/embedding` доступен только из доверенной локальной сети и принимает конечные float до 2048 измерений, совпадающих с размерностью допущенной модели. Вектор публикуется под каноническим ID записи после `merged_to`; ответ `200 Applied` возвращает её версию, revision записи и change log при этом не меняются. Сервер нормализует вектор в float32 little-endian, отклоняет нулевую норму, NaN, Inf, неизвестную модель, модель вне статуса `allowed` и несовпадение digest артефакта. Проверенный вектор (роль администратора или воркера анализа) не понижается вкладом обычного контрибьютора — такой вклад даёт `409 EMBEDDING_TRUST_CONFLICT`; при равном доверии побеждает последний автор. Повтор под тем же `Idempotency-Key` с исходным телом возвращает сохранённый ответ и не тратит бюджет batch rate limit, изменённое тело — `409 IDEMPOTENCY_MISMATCH`.

Поиск по записям, исполнителям и изданиям релизов использует нормализованные префиксы слов из названий, имён в кредитах, алиасов и названий групп релизов. Результаты по каноническим строкам идут первыми. Издание сопоставляется с названием группы, исполнителями входящих записей и собственными алиасами, а карточка результата содержит полный объект релиза. Курсор привязан к нормализованному запросу и фильтрам.

Личный плейлист создаётся с клиентским UUID и версией 1. Сервер записывает личное изменение и подтверждение операции в одной транзакции. Повтор исходного создания с тем же ключом возвращает сохранённую карточку, а запрос карточки от другого аккаунта возвращает 404.

`GET /v1/me/preferences` возвращает настройки текущего аккаунта. Начальная версия равна 1, а видимость истории всегда `private`. `PATCH` сохраняет переданные поля и увеличивает версию при изменении значений. Устаревшая версия даёт `409 SYNC_CONFLICT`. Повтор с исходным телом и ключом на том же устройстве возвращает сохранённый ответ, даже если версия уже изменилась.

| Маршрут | Область | Назначение | Тело → ответ |
|---|---|---|---|
| `GET /health/live` | public | Процесс отвечает | — → 200 `Health` |
| `GET /health/ready` | public | Сервер готов принимать запросы | — → 200 `Health` |
| `GET /v1/server/info` | public | Стабильный идентификатор сервера и версия API; не зависит от base URL, который меняется при смене туннеля, домена или хоста — клиент привязывает локальный профиль к server_id ([ADR-22](DECISIONS.md)) | — → 200 `ServerInfo` |
| `POST /v1/auth/login` | bootstrap | Вход по логину и паролю | `Login` → 200 `Session` |
| `POST /v1/auth/register` | bootstrap | Регистрация по одноразовому приглашению | `Register` → 201 `Session` |
| `POST /v1/auth/refresh` | bootstrap | Ротация токена устройства | `Refresh` → 200 `Session` |
| `POST /v1/auth/logout` | user | Отзыв текущей сессии | — → 204 |
| `POST /v1/auth/password` | user | Смена пароля с проверкой текущего; статус обязательной смены снимается, сессии сохраняются | `PasswordChange` → 204 |
| `GET /v1/me` | user | Текущий аккаунт | — → 200 `User` |
| `GET /v1/me/devices` | user | Устройства аккаунта | — → 200 `Device` (страница) |
| `DELETE /v1/me/devices/{device_id}` | user | Отзыв устройства | — → 204 |
| `GET /v1/me/preferences` | user | Чтение настроек и приватности | — → 200 `Preferences` |
| `PATCH /v1/me/preferences` | user | Изменение настроек и приватности | `PreferencePatch` → 200 `Preferences` |
| `GET /v1/catalog/search` | user | Поиск в каталоге и разрешённых метаданных | — → 200 `SearchItem` (страница) |
| `GET /v1/catalog/recordings` | user | Общий каталог и последние поступления | — → 200 `Track` (страница) |
| `POST /v1/catalog/recordings` | user | Добавление или сопоставление метаданных записи | `MetadataProposal` → 201 `Track` |
| `GET /v1/catalog/recordings/{recording_id}` | user | Метаданные записи и разрешение canonical ID | — → 200 `Track` |
| `GET /v1/catalog/recordings/{recording_id}/sources` | user | Разрешённые дескрипторы источников | — → 200 `Source` (страница) |
| `GET /v1/catalog/artists/{artist_id}` | user | Информация об исполнителе | — → 200 `Artist` |
| `GET /v1/catalog/artists/{artist_id}/releases` | user | Дискография исполнителя | — → 200 `Release` (страница) |
| `GET /v1/catalog/releases/{release_id}` | user | Метаданные издания релиза | — → 200 `Release` |
| `GET /v1/catalog/releases/{release_id}/recordings` | user | Записи релиза в disc/track порядке | — → 200 `Track` (страница) |
| `PUT /v1/catalog/recordings/{recording_id}/embedding` | user | Загрузка вектора разрешённой модели; основной писатель — воркер аудиоанализа (пишет в базу напрямую, [ADR-20](DECISIONS.md)), маршрут остаётся для разрешённых внешних контрибьюторов | `EmbeddingInput` → 200 `Applied` |
| `PUT /v1/catalog/recordings/{recording_id}/fingerprint` | user | Передача отпечатка | `FingerprintInput` → 200 `Applied` |
| `GET /v1/me/likes` | user | Активные лайки аккаунта по убыванию даты изменения и ID | — → 200 `SavedEntity` (страница) |
| `PUT /v1/me/likes/{recording_id}` | user | Задать состояние лайка. При конфликте версии `params.current` возвращает текущее состояние | `SetSaved` → 200 `SavedEntity` |
| `GET /v1/me/albums` | user | Сохранённые группы релизов | — → 200 `SavedEntity` (страница) |
| `PUT /v1/me/albums/{group_id}` | user | Задать сохранение альбома | `SetSaved` → 200 `SavedEntity` |
| `GET /v1/me/artists` | user | Любимые исполнители | — → 200 `SavedEntity` (страница) |
| `PUT /v1/me/artists/{artist_id}` | user | Задать статус избранного исполнителя | `SetSaved` → 200 `SavedEntity` |
| `GET /v1/me/playlists` | user | Личные плейлисты | — → 200 `Playlist` (страница) |
| `POST /v1/me/playlists` | user | Создать плейлист с клиентским ID | `PlaylistInput` → 201 `Playlist` |
| `GET /v1/me/playlists/{playlist_id}` | user | Прочитать плейлист и его версию | — → 200 `Playlist` |
| `PATCH /v1/me/playlists/{playlist_id}` | user | Изменить свойства плейлиста | `PlaylistEdit` → 200 `Playlist` |
| `DELETE /v1/me/playlists/{playlist_id}` | user | Удалить плейлист с проверкой версии | — → 204 |
| `GET /v1/me/playlists/{playlist_id}/items` | user | Позиции стабильной версии плейлиста | — → 200 `PlaylistItem` (страница) |
| `POST /v1/me/playlists/{playlist_id}/items` | user | Добавить переместить или удалить позицию | `PlaylistOp` → 200 `Playlist` |
| `GET /v1/me/availability` | user | Последние статусы файлов на устройствах аккаунта по `(device_id, recording_id)` | — → 200 `Availability` (страница с курсором аккаунта) |
| `GET /v1/me/listening/history` | user | Попытки со всех устройств аккаунта по убыванию `started_at`, `device_id` и `id` | `cursor`, `limit` → 200 `Attempt` (страница) |
| `GET /v1/me/listening/stats` | user | Статистика аккаунта по записям, исполнителям и контексту запуска за последние 7, 30, 90 дней или за всё время | `days`, `dimension` (`recording`, `artist`, `context`), `cursor`, `limit` → 200 `StatRow` (страница) |
| `GET /v1/me/listening/recent` | user | Недавние сущности воспроизведения: попытки со всех устройств группируются по сущности контекста запуска, запуски записей сливаются по самой записи, контексты без собственного идентификатора не отдаются | `cursor`, `limit` → 200 `RecentItem` (страница) |
| `GET /v1/me/taste/profile` | user | Версионированный снимок профиля вкуса на двух горизонтах | — → 200 `TasteProfile` |
| `GET /v1/me/recommendations/collections` | user | Опубликованные персональные подборки | — → 200 `Collection` (страница) |
| `GET /v1/me/recommendations/collections/{collection_id}/items` | user | Упорядоченные записи или релизы подборки | — → 200 `CollectionItem` (страница) |
| `GET /v1/me/recommendations/radios` | user | Выбранные персональные радиостанции | — → 200 `Station` (страница) |
| `POST /v1/me/recommendations/streams` | user | Запуск волны или радио | `StreamCreate` → 201 `StreamBatch` |
| `POST /v1/me/recommendations/streams/{stream_id}/next` | user | Пополнение волны или радио | `StreamNext` → 200 `StreamBatch` |
| `POST /v1/sync/push` | user | Пакет изменений устройства, включая создание плейлистов с клиентскими UUID и редактирование карточек с проверкой ревизии | `SyncPush` → 200 `SyncResults` |
| `GET /v1/sync/pull` | user | Чтение изменений после курсора | — → 200 `Changes` |
| `POST /v1/sync/snapshots` | user | Начало чтения неизменяемого снимка. `include_likes=true` включает версии лайков, `include_availability=true` включает версии отчётов устройств | — → 201 `Snapshot` |
| `GET /v1/sync/snapshots/{snapshot_id}` | user | Страница снимка | — → 200 `SnapshotPage` |
| `GET /v1/admin/status` | admin | Состояние сервера и размер БД | — → 200 `Status` |
| `GET /v1/admin/users` | admin | Пользователи | — → 200 `User` (страница) |
| `POST /v1/admin/users` | admin | Создать аккаунт | `AdminUserInput` → 201 `InitialCredentials` |
| `PATCH /v1/admin/users/{user_id}` | admin | Блокировка или смена роли | `AdminUserUpdate` → 200 `User` |
| `POST /v1/admin/users/{user_id}/delete-preview` | admin | План удаления на 5 минут; счётчики персональных строк | — → 200 `AdminUserDeletePreview` |
| `POST /v1/admin/users/{user_id}/delete-validate` | admin | Подтвердить фразу из preview и текущий пароль администратора | `AdminUserDeleteConfirmation` → 204 |
| `DELETE /v1/admin/users/{user_id}` | admin | Удалить аккаунт после validate, отозвать токены, сохранить журнал и аудит | — → 204 |
| `POST /v1/admin/users/{user_id}/password-reset` | admin | Сброс и отзыв действующих сессий | — → 200 `InitialCredentials` |
| `GET /v1/admin/users/{user_id}/devices` | admin | Устройства пользователя | — → 200 `Device` (страница) |
| `DELETE /v1/admin/users/{user_id}/devices/{device_id}` | admin | Отозвать устройство пользователя | — → 204 |
| `GET /v1/admin/invites` | admin | Список приглашений | — → 200 `Invite` (страница) |
| `POST /v1/admin/invites` | admin | Выдать одноразовое приглашение | `InviteInput` → 201 `InviteCreated` |
| `DELETE /v1/admin/invites/{invite_id}` | admin | Отозвать приглашение | — → 204 |
| `GET /v1/admin/jobs` | admin | Состояние фоновых задач | — → 200 `Job` (страница) |
| `POST /v1/admin/jobs` | admin | Запустить разрешённую генерацию | `JobInput` → 202 `Job` |
| `POST /v1/admin/jobs/{job_id}/retry` | admin | Повторить фоновую задачу | — → 202 `Job` |
| `GET /v1/admin/schedule` | admin | Чтение расписания | — → 200 `Schedule` |
| `PUT /v1/admin/schedule` | admin | Изменение расписания | `Schedule` → 200 `Schedule` |
| `GET /v1/admin/providers` | admin | Статус и лимиты провайдеров | — → 200 `ProviderPolicy` (страница) |
| `PATCH /v1/admin/providers/{provider_id}` | admin | Изменить допуск и лимиты | `ProviderUpdate` → 200 `ProviderPolicy` |
| `GET /v1/admin/backups` | admin | Согласованные снимки БД | — → 200 `Backup` (страница) |
| `POST /v1/admin/backups` | admin | Запланировать создание резервной копии | — → 202 `Backup` |
| `POST /v1/admin/backups/{backup_id}/restore-plan` | admin | Предварительно проверить восстановление | — → 201 `RestorePlan` |
| `POST /v1/admin/restore-plans/{plan_id}/commit` | admin | Подтвердить восстановление | — → 202 `Job` |
| `GET /v1/admin/catalog/duplicates` | admin | Проверка потенциальных дубликатов | — → 200 `DuplicateReview` (страница) |
| `POST /v1/admin/catalog/merge` | admin | Объединить подтверждённые записи | `MergeConfirm` → 200 `Applied` |
| `PATCH /v1/admin/catalog/recordings/{recording_id}` | admin | Внести проверенное исправление | `MetadataPatch` → 200 `Track` |
| `POST /v1/admin/catalog/integrity` | admin | Запустить проверку целостности каталога | — → 202 `Job` |
| `GET /v1/admin/audit` | admin | Обезличенные административные события | — → 200 `AuditRow` (страница) |

Лайк можно сохранить через PUT или отправить в `sync/push` с `kind=like`, `base_version=0` и `payload={"active":true}`. Подтверждение push содержит версию и состояние лайка в `current`. Последующий `GET /v1/sync/pull?include_likes=true` возвращает персональное изменение `kind=like` с состоянием `SavedEntity`. При старте или после истечения курсора `POST /v1/sync/snapshots?include_likes=true` возвращает курсор для этого режима pull. Страницы снимка содержат состояние и версию каждого лайка владельца на момент снимка, включая снятые. Snapshot ссылок плейлиста проверяет revision перед постраничным чтением.

Центральный сервер принимает только описанные контрактом структуры и не проксирует аудио; по ADR-23 допускается выдача миниатюр изображений. Импорт исходных файлов, загрузка, разрешение stream token и внешние lyrics запросы реализуются клиентом, если допущены используемые операции. API-события слушания передаются batch `listening_event` в sync, availability — `availability` там же. Серверный TLS и политика сессии описаны в [SECURITY.md](SECURITY.md) и [AUTH.md](AUTH.md).


Для трёх шагов используй один UUID в `Idempotency-Key`. План привязан к администратору, устройству, цели и версии аккаунта. 404 `ACCOUNT_DELETE_PLAN_NOT_FOUND`, 409 `ACCOUNT_DELETE_PLAN_EXPIRED` / `ACCOUNT_DELETE_PLAN_NOT_VALIDATED`, 409 `SYNC_CONFLICT` при изменении версии, 409 `AUTH_LAST_ADMIN_PROTECTED`. Повтор commit с тем же ключом возвращает 204, новый запрос к уже удалённому аккаунту — 404 `USER_NOT_FOUND`.

## Будущие контракты каталога и Storage (не реализованы)

META-01…03: поиск/resolve метаданных, внешние ID, автоматическая идемпотентная регистрация source success, release/artist/tracklist и sync. ART-01: авторизованные миниатюры с ETag, references на крупные изображения. STORAGE-02…06: pairing/heartbeat/inventory, policy read/update главным администратором, manual batch, job claim/renew/complete с lease+fence, lookup/read ticket. Отдельный Storage HTTP data plane: GET/HEAD/Range/ETag по непрозрачному object key, без аудиобайтов через телефон. Точные маршруты, схемы, error codes и generated types вводить в соответствующих срезах, не считать их существующими. [CATALOG_STORAGE_PLAN.md](CATALOG_STORAGE_PLAN.md).

STORAGE-02/05 (частично): `GET/PUT /v1/admin/storage/policy` — чтение и CAS-изменение auto-fill, disk budget и concurrency только исходным bootstrap-admin с активной ролью admin; нет зависимости от online Storage. Используются текущие Idempotency-Key receipts и audit; повтор не меняет revision. При утрате owner доступ закрыт до отдельного решения о передаче владения. OpenAPI и типы обновлены; тесты добавлены, но не запущены в этом окружении. Pairing/heartbeat, admin UI и worker не закрыты.

STORAGE-02 (протокол, частично): owner выдаёт одноразовый pairing на 5 минут для конкретного node_id и доверенного endpoint (HTTPS или loopback HTTP); отдельная credential хранится в виде hash, повторный pairing меняет generation и credential. Heartbeat обновляет disk summary и возвращает политику; stale через 60 секунд, отзыв не удаляет inventory. Endpoint может измениться только через повторное pairing владельцем. OpenAPI/types и тесты добавлены. Клиент Storage ещё не вызывает эти API; restart generation, scoped read tickets, claim/fence и реальная сеть не подтверждены.

STORAGE-04 (серверная аренда, частично): `0054_storage_job_leases.sql`, `storage_queue.rs` — transactional claim по kind и актуальной policy revision, heartbeat/disk/concurrency gates, lease 60 секунд, generation/fence, восстановление просроченных/отозванных leases с backoff+jitter, максимум 6 попыток. `renew` прекращается при отключении auto-fill (исключение — действующий manual batch). `fail` сохраняет receipt, повтор ACK не меняет состояние; старый fence не может изменить текущий job. OpenAPI/types и integration fixture добавлены. Success completion и получение/валидация файлов, manual batch/UI ещё не подключены. Новый CI не подтверждён.

STORAGE-04/05 (manual batch и мониторинг, частично): `0055_storage_batch_receipts.sql`, `storage_queue_admin.rs` — owner API `GET /v1/admin/storage/queue` (counts, последние 100 приоритетных задач и 50 batches), `POST /v1/admin/storage/batches` с scope `all_intents`, отдельные cancel/retry, idempotency и audit. Batch не включает auto-fill, сохраняется offline, дедуплицирует активные задачи и не перезагружает ready при offline node; отмена отзывает running lease, оставляет автоматические намерения. Тесты/контракты добавлены; UI и полноценная загрузка ещё открыты, CI не подтверждён.

STORAGE-06 (начальный срез): CI 48338767576 для 862fe14 зелёный. Server выдаёт подписанный Ed25519 ticket на 60 секунд только для verified/ready, свежего узла и актуальной generation, точного digest/size, поддерживаемого codec/container. В ticket scope, issuer (ключ Server), node, asset, account/device/session; отдельный node API проверяет подпись и текущий отзыв/состояние. Pairing передаёт публичный ключ для pinning. Нет аудиобайтов в Server. Пока не подключены HTTP-раздача Storage, клиентский fallback и публикация ready из worker; новый CI не подтверждён.

Storage node: POST /v1/storage/jobs/describe, /complete и /v1/storage/inventory (страницы до 8 объектов, observed_at CAS), пользовательский POST /v1/storage/artwork-ticket (release_id). Owner queue добавляет inventory summary. Direct Storage GET/HEAD /v1/objects/{audio|artwork}/{digest} с bearer scoped ticket, live authorization, Range/ETag. Метаданные и ошибки — в OpenAPI; прямой data-plane не является relay Server.

Owner deletion: POST /v1/admin/storage/objects/delete (node_id, object_key, size_bytes, references, Idempotency-Key), POST /v1/storage/deletions (node generation, completed_id/null) для подтверждения и следующего намерения. Queue возвращает deletion_candidates. Pending закрывает доступ; ACK убирает только связи физического узла, не метаданные.
