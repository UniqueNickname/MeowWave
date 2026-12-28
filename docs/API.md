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
| `POST /v1/me/username` | active user | Смена собственного логина с подтверждением текущего пароля; UUID, устройства и сессии сохраняются | `UsernameChange` → 200 `User` |
| `GET /v1/me/devices` | user | Устройства аккаунта | — → 200 `Device` (страница) |
| `GET /v1/me/desktop-enrollment` | user | Серверная desktop capability текущего сеанса | — → 200 `DesktopAuthorization` |
| `POST /v1/me/desktop-enrollment` | trusted desktop | Записать хеш первого ключа или подтвердить существующий | `DesktopEnrollmentProof` → 204 |
| `DELETE /v1/me/devices/{device_id}` | user | Отзыв устройства | — → 204 |
| `POST /v1/me/device-pairings` | active desktop | Создание QR-заявки на 120 секунд | — → 201 `AccountPairingCreated` |
| `GET /v1/me/device-pairings/{id}` | issuer session | Состояние, имя нового устройства и код сравнения | — → 200 `AccountPairingStatus` |
| `POST /v1/me/device-pairings/{id}/approve` | issuer session | Подтверждение совпадающего кода | `AccountPairingApproval` → 200 `AccountPairingStatus` |
| `DELETE /v1/me/device-pairings/{id}` | issuer session | Отмена незавершённой заявки | — → 204 |
| `POST /v1/auth/device-pairings/claim` | pairing secret | Закрепление QR за установкой | `AccountPairingClaim` → 200 `AccountPairingClaimed` |
| `POST /v1/auth/device-pairings/redeem` | claimant proof | Выдача Android-сессии после подтверждения | `AccountPairingRedeem` → 200 `Session` |
| `GET /v1/me/preferences` | user | Чтение настроек и приватности | — → 200 `Preferences` |
| `PATCH /v1/me/preferences` | user | Изменение настроек и приватности | `PreferencePatch` → 200 `Preferences` |
| `GET /v1/catalog/search` | user | Поиск в каталоге и разрешённых метаданных | — → 200 `SearchItem` (страница) |
| `GET /v1/catalog/recordings` | user | Общий каталог и последние поступления | — → 200 `Track` (страница) |
| `POST /v1/catalog/recordings` | user | Добавление или сопоставление метаданных записи | `MetadataProposal` → 201 `Track` |
| `GET /v1/catalog/recordings/{recording_id}` | user | Метаданные записи и разрешение canonical ID | — → 200 `Track` |
| `GET /v1/catalog/recordings/{recording_id}/sources` | user | Разрешённые дескрипторы источников | — → 200 `Source` (страница) |
| `POST /v1/admin/exact-artist-links/{id}/preview` | admin | Проверить один точный профиль источника без записи | ID → 200 профиль и текущие ключи |
| `POST /v1/admin/exact-artist-links/{id}` | admin | Подтвердить только проверенный внешний ID при неизменной группе | ID, текущие ключи, `Idempotency-Key` → 200 |
| `POST /v1/admin/artist-release-equivalences/{id}/preview` | local admin | Сверить два точных издания одного исполнителя | Два ID → исходные названия, ревизия и отпечаток; у несовместимых изданий также `merge_blocker` и сопоставимые расхождения длительности в порядке `options`. Отпечаток заблокированного предпросмотра не позволяет выполнить общее объединение. |
| `POST /v1/admin/artist-release-equivalences/{id}` | local admin | Объединить карточки с сохранением маршрутов, обложек и данных источников | Исходный заголовок, ID, ревизия, отпечаток, `Idempotency-Key` → активное решение |
| `POST /v1/admin/artist-release-equivalences/{id}/revoke` | local admin | Отменить ручное объединение без изменения исходных изданий | Те же два ID, ревизия решения, `Idempotency-Key` → новая ревизия |
| `GET /v1/me/artist-discographies/{id}/release-visibility` | device token | Личные скрытые релизы на странице исполнителя | `private, no-store`: скрытые записи и точное соответствие ID |
| `PUT /v1/me/artist-discographies/{id}/release-visibility/{release_id}` | device token | Лично скрыть или восстановить релиз | `{hidden: boolean}` → актуальное личное состояние |
| `GET /v1/catalog/artists/{artist_id}` | user | Информация об исполнителе | — → 200 `Artist` |
| `GET /v1/catalog/artists/{artist_id}/releases` | user | Дискография исполнителя | — → 200 `Release` (страница) |
| `GET /v1/catalog/releases/{release_id}` | user | Метаданные издания релиза | — → 200 `Release` |
| `GET /v1/catalog/releases/{release_id}/recordings` | user | Записи релиза в disc/track порядке | — → 200 `Track` (страница) |
| `PUT /v1/catalog/recordings/{recording_id}/embedding` | user | Загрузка вектора разрешённой модели; основной писатель — воркер аудиоанализа (пишет в базу напрямую, [ADR-20](DECISIONS.md)), маршрут остаётся для разрешённых внешних контрибьюторов | `EmbeddingInput` → 200 `Applied` |
| `PUT /v1/catalog/recordings/{recording_id}/fingerprint` | user | Передача отпечатка | `FingerprintInput` → 200 `Applied` |
| `GET /v1/me/media-work/{kind}` | active user | Личная read-only сводка общего состояния текстов или эмбеддингов; без сведений о чужих аккаунтах, устройствах и узлах. Счётчики по всей области, до 40 строк по приоритету состояния | `kind=lyrics/embeddings` → 200 `PersonalMediaWork` |
| `POST /v1/storage/download-requests/{recording_id}` | active Android device | Явное персональное намерение пополнения при отсутствии готовой копии. Идемпотентный UUID операции и необязательный упорядоченный список допустимых источников | `operation_id, source_preferences?` → 200, принятое состояние и предпочтения общего задания |
| `GET /v1/storage/download-source-policy` | active Android device | Только чтение глобально допустимых операций download для Storage | 200, версия и правила |

Для администраторов `GET /v1/admin/source-policy` возвращает `hitmos_hosts` (встроенные домены) и `hitmos_mirrors` (порядок разрешённых страниц). В PUT отсутствие поля сохраняет текущий список, пустой массив запрещает страницы. Дубли и адреса вне реестра отклоняются. Клиент Windows запрашивает список заголовком `x-hitmos-mirrors: 1` при чтении `GET /v1/source-policy`. Storage получает его при heartbeat.
| `GET /v1/storage/downloads/{op_id}` | active user, own device operation | Фактическое состояние общего задания, доступное устройству через собственную операцию | 200, статус и известный этап/источник |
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
| `GET /v1/me/listening/recent` | user | Недавние сущности воспроизведения: попытки со всех устройств группируются по сущности контекста запуска, запуски записей сливаются по самой записи, контексты без собственного идентификатора не отдаются | `cursor`, `limit`, необязательный `view=collections` / `view=frequent` → 200 `RecentItem` (страница) |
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

## Каталог, метаданные и Storage

Авторизованное чтение метаданных и поиск каталога не расходуют поминутную квоту аккаунта. `429 RATE_LIMIT_EXCEEDED` с `Retry-After` остаётся возможным при ограничении внешнего провайдера или тяжёлой операции (например, импорте); он не означает потерю сессии. См. [METADATA.md](METADATA.md).

Текущие пути, схемы и коды ошибок определены в [OpenAPI](openapi.yaml).

- `POST /v1/catalog/discovery/albums/{provider_id}/import-recordings` — активному пользователю по bearer-токену. Один запрос расходует одну операцию общего лимита импорта (10 за 60 секунд). Сервер сам запрашивает треклист релиза, проверяет принадлежность записей и сохраняет метаданные одной транзакцией. Возвращает массив `Track` в порядке издания с повторами. Пустой релиз даёт 404, неполные данные и превышение 1000 позиций — 503, исчерпание квоты — 429. Запрос не загружает аудио и не добавляет лайки.
- `GET /v1/catalog/artists/{artist_id}/albums/{provider_id}/artwork` возвращает активному пользователю WebP для точной карточки из текущего снимка дискографии исполнителя. URL клиент не задаёт. Сервер проверяет источник и политику обложек. Без снимка, карточки или разрешённого изображения возвращается 204. Запрос не обновляет дискографию и не импортирует релиз. При 429 клиент ждёт `Retry-After`.
- Каталог: `GET /v1/catalog/discovery`, импорт артистов и альбомов из discovery, `GET /v1/catalog/metadata/recordings` и импорт релиза по MBID, страницы артистов и релизов, треклист, миниатюры с ETag. `GET /v1/catalog/sources/lookup` сопоставляет точные пары provider/external key. Клиенты могут запросить проекции релизов в sync.
- Управление Storage: `/v1/admin/storage/*` содержит политику, pairing, узлы, очередь, историю, индивидуальный retry и удаление объектов. Политика меняется через CAS, доступ проверяется по роли владельца. Пакеты остаются в контракте для совместимости. Текущая панель использует автоматическое пополнение и отдельный повтор задания.
- Узел Storage: `/v1/storage/*` обслуживает credential узла, heartbeat, claim/renew/describe/fail/complete и inventory. Generation, lease, fence и квитанции защищают от повторной публикации. Смена статуса узла сама по себе не стирает inventory.
- Выдача: Server выдаёт ограниченный ticket для аудио или изображения. Отдельный узел Storage обслуживает авторизованные GET/HEAD/Range и ETag. Подробности и эксплуатационные проверки описаны в [SHARED_STORAGE.md](SHARED_STORAGE.md).

Для ранее опубликованного `provider_observation` клиент может повторно вызвать POST каталога с новым Idempotency-Key и необязательным `discovery_id` (Deezer). Сервер независимо получает метаданные, сверяет название и длительность наблюдения и сохраняет только рекомендательную связь с исполнителем. Это не объединяет записи, не меняет канонические credits и не регистрирует новый источник аудио. Карточка Station может содержать `artwork_url` из метаданных провайдера.

## Уточнения действующих контрактов

- `GET /v1/me/listening/recent`: без `view` сохраняется legacy-выдача. `collections` группирует квалифицированные попытки по коллекционным контекстам, `frequent` ранжирует их в фиксированном для курсора 30-дневном окне. Поддерживаются личные плейлисты, альбомы, канонические исполнители, лайки текущего аккаунта, радио и снимки микса/новинок/тем. Для обновляемых подборок используется стабильный ключ, возвращается последний прослушанный снимок. См. [LISTENING_STATS.md](LISTENING_STATS.md) и точные схемы `RecentItem` в [OpenAPI](openapi.yaml).
- `PlaylistEdit` и `playlist_edit` поддерживают `cover` (UUID записи плейлиста или `auto`); отсутствие поля сохраняет текущий выбор. Обложка не передаётся байтами. Порядок добавления и необязательная дата позиции описаны в [DATABASE_SERVER.md](DATABASE_SERVER.md), синхронизация — в [SYNC.md](SYNC.md).
- Локальное намерение скачивания плейлиста не является API сервера и не синхронизируется на другие устройства. См. [DOWNLOADS.md](DOWNLOADS.md).

Машиночитаемый контракт остаётся каноническим; здесь описываются уже существующие поля.

### Персональное исключение исполнителя

`GET /v1/me/taste/disliked-artists/{artist_id}` возвращает `{active: boolean}`; `PUT` добавляет и `DELETE` снимает исключение (204, идемпотентно). Идентификатор — канонический UUID или числовой Deezer ID, разрешаемый в общую идентичность. Для ещё не импортированного Deezer ID GET возвращает false; перед PUT клиент импортирует идентичность без подготовки радио. Требуется токен активного устройства; состояние не влияет на подписку. Контракт — [OpenAPI](openapi.yaml).

### Личная видимость релизов

Настройка относится только к дискографии канонического исполнителя. Скрытие доступно и обычному активному пользователю, в том числе для единственного источника, если у сервера есть точная карточка этого исполнителя. Произвольные UUID каталогов, совпадение по названию и карточки без проверенного источника не используются. Подтверждённые эквивалентные карточки считаются одной группой; восстановление использует сохранённый точный идентификатор, даже если источник уже недоступен. Поиск, плейлисты, сохранённые альбомы, лайки и файлы не меняются. Личные данные не входят в общий discovery-кеш.
