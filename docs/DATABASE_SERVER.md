# Центральная база данных MeowWave

**PROPOSED.** SQLite, `foreign_keys=ON`, WAL, busy timeout, контролируемые checkpoints. Нормативные форматы: U — UUID в TEXT, T — UTC epoch ms INTEGER, I — INTEGER, S — TEXT UTF-8, J — валидированный JSON TEXT, B — BLOB, F — REAL. Все перечисленные поля NOT NULL, если не помечены «?». Поля `created_at`, `updated_at` имеют тип T. Логические значения I ограничены 0/1. Публичные даты передаются в RFC 3339, календарные даты — ISO YYYY-MM-DD. FK ссылаются на PK, по умолчанию RESTRICT. Все FK индексируются при отсутствии покрывающего индекса.

| Таблица | Поля и связи | Ограничения, изменение и удаление |
|---|---|---|
| users | id U PK, username S, username_key S, password_hash S, role S, status S, version I, created_at T, updated_at T | UNIQUE username_key, enum ролей и статусов, версия от 1. Блокировка сохраняет данные и отзывает сессии. Часовой пояс пользователя хранится в preferences. |
| invites | id U PK, token_hash B, created_by U→users, expires_at T, used_by U?→users, revoked_at T?, used_at T?, label S? | UNIQUE token_hash, индекс expires_at; одноразовое потребление транзакционно. |
| invite_receipts | user_id U, device_id U, request_id U, invite_id U→invites, digest B, retry_until T, sealed_response B? | PK(user_id,device_id,request_id), FK устройства и владельца. Подтверждение выдачи остаётся после окончания окна выдачи секрета. |
| devices | id U PK, user_id U→users, name S, platform S, last_seen T, revoked_at T? | UNIQUE(user_id,id); отзыв прекращает авторизацию; связь с историей сохраняется. |
| sessions | id U PK, user_id U, device_id U, access_hash B, refresh_hash B, previous_refresh_hash B?, expires_at T, access_expires_at T, revoked_at T? | Составной FK (user_id,device_id); уникальные хеши, индекс срока; ротация транзакционно. |
| refresh_receipts | token_hash B PK, session_id U→sessions, request_id U, user_version I, expires_at T, retry_until T, sealed_response B? | UNIQUE(session_id,request_id); хеши погашенных токенов до окончания сессии, зашифрованный ответ доступен для повтора в течение 30 секунд. |
| preferences | user_id U PK→users, data J, privacy J, version I | Merge только поддержанных полей, синхронизация по владельцу. |
| preference_receipts | user_id U, device_id U, request_id U, digest B, response J | Ключ из трёх полей. Подтверждение PATCH сохраняется вместе с настройками. |
| works | id U PK, title S, created_at T | Идентичность произведения не достаточна для слияния записей. |
| artists | id U PK, name S, sort_key S, country S?, created_at T | Индекс sort_key; имя не уникально. |
| recordings | id U PK, work_id U?→works, title S, sort_key S, duration_ms I?, version_kind S, explicit I?, added_at T, revision I, merged_to U?→recordings | Положительная известная длительность, индекс (added_at,id); объединённый ID сохранён как redirect. |
| recording_credits | recording_id U→recordings, position I, artist_id U→artists, role S | PK(recording_id,position); обратный индекс artist_id, порядок ролей. |
| release_groups | id U PK, title S, type S, first_date S?, date_precision S | enum single/ep/album/other; индекс first_date,type. |
| releases | id U PK, group_id U→release_groups, title S, release_date S?, date_precision S, territory S?, cover_ref S?, revision I | Индекс (group_id,release_date); обложка разрешённая. |
| release_tracks | release_id U→releases, disc I, position I, recording_id U→recordings | PK(release_id,disc,position); позиции ≥1. |
| names | id U PK, kind S, entity_id U, value S, search_key S, language S?, name_kind S, origin S | Уникальность (kind,entity_id,search_key,name_kind); typed polymorphic FK через транзакционную валидацию и аудит. |
| external_ids | provider S, entity_kind S, external_id S, entity_id U, confidence F, verified_at T? | PK(provider,entity_kind,external_id); ISRC неоднозначный — хранить как evidence при конфликте, не переназначать ключ молча. |
| sources | id U PK, recording_id U→recordings, provider S, external_key S, entitlement S, capability S, availability S, last_checked T?, expires_at T? | UNIQUE(provider,external_key,recording_id); постоянные ID, защищённые URL не сохраняются. |
| tags | id U PK, dimension S, slug S, label S | UNIQUE(dimension,slug). Допустимы жанр, поджанр, язык, культура, настроение. |
| recording_tags | recording_id U→recordings, tag_id U→tags, origin S, confidence F | PK(recording_id,tag_id,origin), confidence 0…1. |
| fingerprints | recording_id U→recordings, algorithm S, digest B, duration_ms I?, provenance J | PK(recording_id,algorithm,digest); индекс algorithm,digest, размер ограничен. |
| embedding_models | model_id S, version S, dimensions I, config_digest S, active I | PK(model_id,version), только разрешённые модели. |
| embeddings | recording_id U→recordings, model_id S, version S, artifact_digest S, vector B, contributed_by U?, quality S, created_at T | PK(recording_id,model_id,version), FK модели, float32 LE; один активный валидированный вектор на версию. |
| metadata_evidence | id U PK, kind S, entity_id U, field S, value J, origin S, confidence F, observed_at T, locked_by U?→users | Источники и ручное исправление; индекс (kind,entity_id,field). |
| likes / saved_albums / followed_artists | user_id U→users, entity_id U→recordings/release_groups/artists, active I, version I, changed_at T | PK(user_id,entity_id), индекс (user_id,active,changed_at); снятие сохраняет версию. |
| like_receipts | user_id U, device_id U, recording_id U, request_id U, digest B, response J | PK(user_id,device_id,recording_id,request_id), FK устройства. recording_id обозначает исходный ID из пути PUT или операции push и может быть перенаправлением. Push использует op_id как request_id. Состояние лайка, строка журнала и оба подтверждения push записываются одной транзакцией. |
| playlists | id U PK, user_id U→users, title S, description S?, revision I, deleted_at T? | UNIQUE(user_id,id); индекс (user_id,deleted_at,id). Изменения карточки через push сверяют и повышают общую ревизию плейлиста. Новая карточка записывается в личный журнал вместе с подтверждением. |
| playlist_receipts | user_id U, device_id U, request_id U, playlist_id U→playlists, digest B, response J | PK(user_id,device_id,request_id), FK устройства и плейлиста в области владельца. Подтверждение хранит исходную карточку. Для создания через push `op_id` используется как `request_id`. Плейлист, запись журнала и оба подтверждения push сохраняются одной транзакцией. |
| playlist_items | id U PK, user_id U, playlist_id U, recording_id U→recordings, order_key I, deleted_at T? | FK (user_id,playlist_id), UNIQUE активной позиции в плейлисте; стабильный ID позиции, дубли записи допустимы. |
| device_availability | user_id U, device_id U, recording_id U→recordings, state S, version I, checked_at T | PK(device_id,recording_id), FK(user_id,device_id)→devices. Состояния available, missing и removed, версия от 1, серверное время изменения. Индекс по владельцу, устройству и записи. |
| listening_events | device_id U, event_id U, user_id U, attempt_id U, recording_id U→recordings, seq I, wall_at T, received_at T, payload J | PK(device_id,event_id), UNIQUE(device_id,attempt_id,seq), FK(user_id,device_id)→devices. Неизменяемые события с индексом (user_id,wall_at). Поля wall_at и received_at хранятся в миллисекундах Unix. |
| playback_attempts | device_id U, attempt_id U, user_id U, recording_id U→recordings, first_seq I, started_at T, ended_at T?, listened_ms I, duration_seq I?, duration_ms I?, unique_ms I, union_ranges J, context J, terminal S?, replay_of U? | PK(device_id,attempt_id), FK(user_id,device_id)→devices, индекс (user_id,started_at,device_id,attempt_id). Производные столбцы coverage, qualified, quick_skip и full. Обновляется из listening_events в транзакции приёма. |
| listening_history_revisions | user_id U PK→users, revision I | Триггеры продвигают ревизию порядка истории при добавлении, удалении и изменении started_at попытки. |
| listening_intervals | device_id U, attempt_id U, seq I, user_id U, recording_id U→recordings, started_at T, ended_at T | PK(device_id,attempt_id,seq), FK исходного события и владельца устройства. Интервал прироста played_ms хранится в UTC epoch ms. Индекс (user_id,ended_at). |
| listening_daily | user_id U→users, day S, dimension S, bucket S, listened_ms I, qualified I, skips I, full I, repeats I | PK(user_id,day,dimension,bucket). Для dimension=recording bucket содержит UUID записи, day — дату UTC в ISO. Затронутые суммы обновляются вместе с интервалами, а расхождение исправляет пакетный пересчёт задачи listening_aggregate по listening_dirty_days. Измерение context рассчитывается при чтении по listening_intervals и playback_attempts.context. |
| listening_dirty_days | user_id U→users, day S, marked_at T | PK(user_id,day), индекс (day,user_id). Миграция 0034: каждое применённое событие прослушивания помечает затронутые сутки; глобальная задача listening_aggregate пересчитывает такие дни из listening_intervals и playback_attempts и снимает метку (docs/SCHEDULER.md). |
| listening_stats_revisions | user_id U PK→users, revision I | Триггер продвигает ревизию после сохранения нового события. Курсоры статистики привязаны к ревизии аккаунта. |
| listening_credit_revision | singleton I PK, revision I | Триггеры продвигают ревизию при изменении связей recording_credits. Ревизия входит в область курсора статистики по исполнителям. |
| taste_like_revisions | user_id U PK→users, revision I | Триггеры продвигают ревизию при изменении активных лайков. Миграция учитывает уже сохранённые активные лайки. |
| taste_profiles | user_id U PK→users, version I, source_watermark I, credit_revision I, config_version S, profile J, updated_at T, valid_until T | Снимок владельца обновляется атомарно. source_watermark складывает слушательскую ревизию и ревизию лайков. credit_revision хранит ревизию связей каталога. |
| recommendation_templates | id S PK, version S, title_key S, predicate J, size I, min_candidates I | Системные шаблоны `decade_2010s` и `decade_2020s`; предикат содержит только поля каталога, предикаты по тегам появятся вместе с тегами. size и min_candidates положительны. |
| recommendation_runs | id U PK, user_id U→users, kind S, slot S, template_id S?→recommendation_templates, config_version S, state S, profile_version I?, title_vars J?, published_at T | kind: daily_mix, weekly_releases, thematic; state: ready, partial, stale. UNIQUE(user_id,kind,slot,template_id) и частичный UNIQUE(user_id,kind,slot) при template_id IS NULL. ID детерминирован по владельцу, виду, слоту и шаблону, поэтому перезапуск сервера не публикует новый снимок того же слота. Индекс (user_id,published_at,id). |
| recommendation_run_items | run_id U→recommendation_runs, position I, recording_id U | PK(run_id,position), позиция от 0. Запись хранится без FK: снимок остаётся после изменений каталога, доступность проверяется при выдаче. Индекс recording_id. |
| radio_stations | id U PK, user_id U→users, seed_kind S, seed_id S, config_version S, created_at T, updated_at T | seed_kind: recording, artist; UNIQUE(user_id,seed_kind,seed_id). Запуск того же семени переиспользует станцию. |
| radio_station_items | station_id U→radio_stations, position I, recording_id U | PK(station_id,position); карусель семени обновляется при запуске потока. |
| recommendation_streams | id U PK, user_id U→users, device_id U, station_id U?→radio_stations, kind S, config_version S, revision I, issued J, last_activity_at T, expires_at T | kind: wave, radio; составной FK (user_id,device_id)→devices, индекс (user_id,last_activity_at). revision от 1, issued — JSON-массив уже выданных записей сессии, срок жизни продлевается активностью. |
| recommendation_stream_batches | stream_id U→recommendation_streams, revision I, response J, created_at T | PK(stream_id,revision); сохранённый ответ батча для точного повтора по ключу идемпотентности. |
| recommendation_stream_receipts | user_id U, device_id U, request_id U, digest B, stream_id U, revision I | PK(user_id,device_id,request_id), FK устройства и батча. Повтор сверяет digest; чужой поток или другое тело дают конфликт. |
| recommendation_issuances | user_id U→users, mechanism S, day S, recording_id U, issued_at T | Миграция 0035: история выдач механизма; PK(user_id,mechanism,day,recording_id), mechanism: daily_mix, weekly_releases, thematic, wave, radio. Строки пишутся той же транзакцией, что публикация снимка и выдача батча потока: выдача не равна прослушиванию. По истории читаются мягкие временные исключения — кулдаун новой волны за 7 суток и окно 72 часа qualified-прослушиваний для радио; при нехватке кандидатов окно сужается до 1 суток и затем снимается. Записи старше 31 суток удаляются при записи. Индекс (user_id,day DESC); recording_id хранится без FK, как в run_items. |
| jobs | id U PK, kind S, scope S, slot S, status S, scheduled_at T, last_started_at T?, succeeded_at T?, attempt I, next_attempt_at T, lease_until T?, fence I, error_code S?, details J? | Очередь taste_refresh, daily_mix, weekly_releases, thematic, listening_aggregate, backup_create, db_restore; снимки публикует фоновый поллер, админский API ставит задачи в очередь и повторяет их. GLOBAL-задачи бэкапов используют scope='global', slot — id снимка (backup_create) или id плана (db_restore); listening_aggregate — scope='global' с дневным слотом, поллер ставит её сам при появлении меток в listening_dirty_days и исполняет до публикации снимков (ошибка LISTENING_AGGREGATE_FAILED). backup_create исполняет поллер; db_restore — модуль restore при запуске сервера (ошибка RESTORE_APPLY_FAILED, при откате задача получает retry). UNIQUE(kind,scope,slot): повторная постановка переоткрывает существующую строку вместо новой задачи. Индекс (kind,status,next_attempt_at); детали очищены от секретов. |
| schedule_config | id I PK=1, timezone S, daily_local_time S, backup_local_time S, version I, updated_at T | Единственная строка расписания планировщика (миграция 0031): daily_local_time — граница дневного слота в формате HH:MM по UTC, backup_local_time резервируется планировщику бэкапов. Имя часового пояса хранится как текст 1..64 символа и в текущем срезе не применяется (база временных зон не подключена). version даёт оптимистичную блокировку админского PUT: несовпадение версии даёт 409 `SYNC_CONFLICT`. |
| provider_cache | provider S, scope_key S, cache_key S, payload J, expires_at T, stale_until T, etag S? | PK(provider,scope_key,cache_key), индекс expiry; публичный кеш отделён от user scope. |
| change_log | seq I PK, audience_id U?→users, scope S, kind S, entity_key S, version I, payload J?, operation S, created_at T | seq монотонный, никогда не переиспользуется; персональный индекс (audience_id,seq). Tombstone при удалении. |
| sync_state | singleton I PK=1, epoch S, retained_through I | Эпоха курсоров pull и последняя последовательность удалённого префикса журнала. При очистке журнала граница обновляется в той же транзакции. |
| sync_snapshots | id U PK, user_id U, device_id U, request_id U, epoch S, watermark I, pull_cursor S, expires_at T, include_likes I, include_availability I | Владелец и устройство из сессии, уникальный ключ повтора (user_id,device_id,request_id). При повторе запроса проверяются оба флага режима. При миграции новый флаг существующего снимка равен 0. |
| sync_snapshot_entries | snapshot_id U, seq I, scope S, kind S, entity_id S, version I, payload J | PK(snapshot_id,seq), порядковый номер внутри снимка, удаление каскадом вместе со снимком. |
| operation_receipts | user_id U, device_id U, op_id U, local_seq I, digest B, result J, succeeded I, created_at T | PK(user_id,device_id,op_id), FK устройства. Порядок и результат нужны для проверки зависимостей. Подтверждение вставки, перемещения или удаления содержит фактическую ревизию после применения. Перемещение сверяет исходную ревизию и меняет ключ порядка существующей позиции. Срок и epoch в [SYNC.md](SYNC.md). |
| audit_log | id U PK, actor_id U?→users, action S, target_kind S, target_id S, request_id S, outcome S, created_at T | Индекс (created_at,id); без секретов и содержимого истории. |
| admin_action_receipts | actor_id U, device_id U, request_id U, action S, target_id S, digest B, sealed_response B?, status_code I, created_at T | PK(actor_id,device_id,request_id), FK(actor_id,device_id)→devices(user_id,id), индекс target_id. Повтор сверяет digest; зашифрованный ответ с временным паролем доступен только в окне выдачи, после чего столбец очищается и повтор сообщает о состоявшейся операции. Строка остаётся навсегда. Миграции 0032 и 0033 расширяют набор действий значениями `job_create`, `job_retry`, `schedule_update`, `backup_create`, `restore_plan`, `restore_commit` — таблица пересобрана с сохранением существующих квитанций. |
| backups | id U PK, created_at T, state S, size_bytes I?, sha256 S?, schema_version I, filename S, error_code S?, completed_at T | Снимки БД (миграция 0033): `POST /v1/admin/backups` создаёт строку state='queued' и задачу `backup_create`; исполнитель делает `VACUUM INTO` в серверный каталог `backups/` рядом с файлом БД, проверяет `quick_check`/`foreign_key_check`, записывает sha256 и размер — строка становится 'ready' либо 'failed'. Имя файла выводится политикой сервера из id и в API не публикуется. Перед физической заменой БД исполнитель создаёт защитный снимок — такую же готовую строку backups с проверенным файлом. Индекс (created_at DESC, id DESC) для keyset-выгрузки. |
| restore_plans | id U PK, backup_id U→backups, created_at T, expires_at T, schema_version I, summary S, committed_at T?, job_id S? | Preview-план восстановления с TTL 15 минут: создаётся только после проверки файла снимка (digest, `quick_check`, `foreign_key_check`, версия схемы, свободное место). `POST /v1/admin/restore-plans/{id}/commit` принимает план, пока он не просрочен, и ставит в очередь задачу `db_restore` (slot = id плана); подтверждение идемпотентно — повтор возвращает ту же задачу. summary — счётчики таблиц без персональных деталей. Подтверждённый план переживает рестарт и исполняется при запуске сервера до занимания порта (restore.rs — окно maintenance): повторная проверка файла, защитный снимок, замена файла БД, `quick_check`/`foreign_key_check`, смена epoch в sync_state и итог в audit_log (`restore_apply`, актёр NULL). Строки плана и задачи записываются в восстановленную базу заново — восстановленный файл старше плана. |
| service_config | config_key S PK, value J, revision I, updated_at T | Версионируемые несекретные параметры, аудит. |

FTS5 хранит поисковые формы для исполнителей, записей, релизов и алиасов. Обновлять в одной транзакции с каноном. Перенос ссылок при merge и переиндексация имеют журнальную операцию. Персональные таблицы удаляются по согласованной политике аккаунта; общие сущности и аудиторские агрегаты обрабатываются отдельно. SQLite online backup, `quick_check`, `foreign_key_check` и пробное восстановление обязательны.

Миграция `0005_recording_catalog` добавляет произведения, исполнителей, записи, упорядоченные кредиты и альтернативные имена. Частичные индексы для списка по дате и названию охватывают канонические записи.

Миграция `0006_recording_proposals` добавляет `metadata_evidence` и `recording_receipts`. Подтверждение хранит хеш тела и исходную карточку для каждого ключа операции устройства. Сервер записывает карточку, кредиты, происхождение и подтверждение в одной транзакции.

Миграция `0007_catalog_search` индексирует имеющиеся записи, исполнителей и алиасы в FTS5. Триггеры обновляют индекс в транзакции изменения записи, имени, кредита или алиаса и удаляют из выдачи объединённые записи.

Миграция `0008_playlists` добавляет личные плейлисты, их позиции, подтверждения создания и журнал изменений. Запись о создании в журнале принадлежит владельцу плейлиста.

Миграция `0009_playlist_item_receipts` добавляет подтверждения изменения позиций плейлиста. Вставка, обновление версии, запись в журнал и подтверждение входят в одну транзакцию.

Музыкальный альбом в пользовательской коллекции ссылается на группу релизов типа album. Конкретное издание хранится в releases, где один и тот же альбом может иметь разные даты, территорию и порядок композиций.

```mermaid
erDiagram
  USERS ||--o{ DEVICES : owns
  DEVICES ||--o{ SESSIONS : authorizes
  USERS ||--o{ PLAYLISTS : owns
  PLAYLISTS ||--o{ PLAYLIST_ITEMS : contains
  RECORDINGS ||--o{ PLAYLIST_ITEMS : references
  WORKS o|--o{ RECORDINGS : has
  ARTISTS ||--o{ RECORDING_CREDITS : credited
  RECORDINGS ||--o{ RECORDING_CREDITS : has
  RELEASE_GROUPS ||--o{ RELEASES : groups
  RELEASES ||--o{ RELEASE_TRACKS : lists
  RECORDINGS ||--o{ RELEASE_TRACKS : listed
  RECORDINGS ||--o{ SOURCES : available_via
  RECORDINGS ||--o{ EMBEDDINGS : described_by
  DEVICES ||--o{ LISTENING_EVENTS : produces
  USERS ||--o{ RECOMMENDATION_RUNS : receives
  RECOMMENDATION_RUNS ||--o{ RECOMMENDATION_RUN_ITEMS : contains
  USERS ||--o{ RADIO_STATIONS : seeds
  RADIO_STATIONS ||--o{ RADIO_STATION_ITEMS : rotates
  USERS ||--o{ RECOMMENDATION_STREAMS : plays
  RECOMMENDATION_STREAMS ||--o{ RECOMMENDATION_STREAM_BATCHES : issues
```
