# Локальная база MeowWave

**PROPOSED.** SQLite на профиль server identity + account ID, отдельные медиа-каталоги. Типы U/T/I/S/J совпадают с [серверной моделью](DATABASE_SERVER.md). Таблицы scoped по профилю физически; перечисленные поля обязательны, кроме «?». FK не ссылаются между профилями.

| Таблица | Поля, ключи и поведение |
|---|---|
| sync_state | scope S PK, cursor S?, epoch S?, snapshot_id U?, written_at T, include_likes I, include_availability I; сохранять в одной транзакции с проекцией. |
| cached_entities | kind S, entity_id S, version I, payload J, deleted I; PK(kind,entity_id); отдельный локальный FTS для каталога и коллекции. |
| playlist_items | item_id U PK, playlist_id U, recording_id U, order_key I, pending I; индекс (playlist_id,order_key,item_id); проекция snapshot + outbox. |
| outbox | op_id U PK, local_seq I UNIQUE, kind S, entity_id S, base_version I?, payload J, state S, next_retry T?, receipt J?; индекс (state,local_seq); durable. |
| local_audio_links | recording_id U PK, windows_path BLOB; выбранные вручную внешние файлы Windows. Путь хранится в UTF-16LE в базе профиля. |
| audio_assets | id U PK, recording_id U, media_key S UNIQUE, sha256 S, codec S, bytes I, duration_ms I?, state S, protection_zero_since T?, managed I; индекс (recording_id,state), (state,protection_zero_since). |
| storage_reasons | asset_id U→audio_assets, kind S, ref_id U; PK(asset_id,kind,ref_id); CASCADE при удалении записи файла, пересчитать в транзакции. |
| downloads | id U PK, recording_id U, source_id U?, scratch_key S?, bytes_done I, etag S?, state S, attempts I, retry_at T?, error_code S?, quality S; индекс (state,retry_at). |
| player_state | id I PK=1, queue_revision I, current_item_id U?, position_ms I, speed F, volume F, repeat S, shuffle_seed S?, updated_at T; настройки локальны. |
| queue_items | item_id U PK, recording_id U, order_key I, source_context J; UNIQUE order_key. |
| playback_journal | event_id U PK, attempt_id U, device_id U, seq I, payload J, pending I, wall_at T; UNIQUE(attempt_id,seq), индекс (pending,wall_at); в Windows триггер ставит событие с pending=1 в outbox в той же транзакции. Локальный ключ очереди имеет вид device_id/event_id. Подтверждение push снимает pending и удаляет операцию из outbox атомарно. wall_at хранится в миллисекундах Unix, а payload содержит время RFC 3339. |
| text_cache | recording_id U, provider S, locale S, version S, payload J, expires_at T?, offset_ms I; составной PK первых четырёх, удалять при истечении прав. |
| media_cache | key S PK, relative_path S, bytes I, hash S?, accessed_at T, expires_at T?; LRU для обложек. |
| analysis_queue | recording_id U, model_version S, asset_id U→audio_assets, state S, attempts I, retry_at T?; PK(recording_id,model_version); asset FK обнуляется либо задача отменяется до чистки. Строка подлежит переработке по [ADR-20](DECISIONS.md): аудиоанализ переносится в независимый фоновый воркер, обязательный механизм не требует локального анализа на клиенте. |
| local_settings | key S PK, value J, modified_at T; тема, язык, Wi-Fi, автоскачивание; секреты не в SQLite. |

Связь файлов с каталогом допускает локальные ещё не сопоставленные записи. Кеш-проекции могут временно отсутствовать; каталог восстанавливается из snapshot без потери файлов и outbox. Для действий хранения и очереди идентификатор представления и FK на файл валидируются локальной транзакцией. Снятие доступа к SAF даёт состояние missing, а не повод удалять запись. Обратная совместимость миграций проверяется на реальных схемах предыдущего релиза.

Действие в очереди Windows сохраняет привязку после открытия выбранного файла. Привязка принадлежит профилю сервера и аккаунта, сохраняется при обновлении снимка и используется только при действующем офлайн-допуске. Исходный файл остаётся по выбранному пути. При следующем открытии Windows проверяет файл заново и предлагает повторный выбор, если прежний файл недоступен.

Отчёт о доступности хранится в `outbox` с `kind=availability` и локальным ключом `device_id/recording_id`. В push идентификатором сущности служит UUID записи, а тело отчёта содержит только `state`. Очередь выбирается по устройству текущей сессии. Путь хранится отдельно в `local_audio_links`. Поле `conflict_revision` хранит версию сервера для повторного наблюдения. При миграции оно заполняется для прежнего конфликта, если в кеше есть отчёт этого устройства с версией, отличной от исходной. Остальные прежние операции остаются в очереди. Клиент читает отчёты для записей текущей страницы каталога из завершённой проекции `include_availability` через индекс по `payload.recording_id`.

Нативный клиент по умолчанию хранит снимок в `profiles/<profile UUID>/sync.sqlite` внутри AppData. В Windows пользователь может выбрать другой базовый каталог для всего профиля; UUID сохраняется, а база, журналы, профильные кеши, managed-audio и остальные профильные данные переезжают вместе. Фактический путь разрешается нативным клиентом единообразно; указатель хранится вне переносимой БД, отдельно для каждого профиля. Копирование и проверка идут до перезапуска при остановленных записях, указатель меняется только по явному подтверждению, старая копия очищается после нового запуска. UUID профиля вычисляется из адреса сервера и ID аккаунта. Схема подлежит переработке по [ADR-22](DECISIONS.md): профиль не должен зависеть от адреса сервера — ключом служит постоянный `server_id` сервера и ID аккаунта, поэтому смена адреса в настройках сохраняет локальную библиотеку, профиль и очередь. Строки снимка лежат в `cached_entities` с ключом `(kind, entity_id)`. Позиции плейлистов сохраняются в виде строк `playlist_item` с порядком в payload. Строки `like` хранят версию и состояние, включая снятые лайки с `active=false`. Для строк `availability` локальный `entity_id` имеет вид `device_id/recording_id`, поэтому отчёты разных устройств по одной записи сохраняются отдельно. Курсор и флаги `include_likes` и `include_availability` для следующего pull хранятся в `sync_state` со scope `library`. При миграции новый флаг прежнего курсора равен 0, локальная копия и очередь сохраняются. Временная таблица страниц принадлежит соединению загрузки. При обрыве соединение закрывается, а последняя завершённая проекция остаётся доступной.

При получении сведений об удалении аккаунта (401 `ACCOUNT_DELETED` либо ответ сервера об удалении при проверке состояния) клиент удаляет весь профиль: фактический каталог профиля (по умолчанию `profiles/<profile UUID>/`) с базой, `audio_assets` и управляемые аудиокопии, кеш текстов и обложек. Очередь `outbox` отбрасывается без отправки. Внешние файлы из `local_audio_links` не удаляются — удаляется только привязка. После очистки клиент показывает экран входа ([ADR-17](DECISIONS.md)).

Для локальной страницы недавних записей клиент читает строки `recording` из `cached_entities` в порядке убывания `added_at` и ID записи. Страница и версия из `sync_state` читаются в одной транзакции. Курсор страницы привязан к профилю и сохранённой версии.

Локальная очередь `outbox` хранит UUID операции, последовательность `local_seq`, ID плейлиста, исходную ревизию и действие `playlist_item/remove`, `playlist_item/insert` или `playlist_item/move`. Вставка содержит ID новой позиции и записи каталога, перемещение содержит ID позиции и при необходимости ID якоря. SQLite-представления скрывают ожидающие удаления, добавляют ожидающие вставки и пересчитывают количество видимых позиций. При наличии локальных перемещений клиент восстанавливает порядок из серверной основы, применяя вставки и перемещения по `local_seq` до отбора видимых позиций. Снимок и pull обновляют серверную основу в `cached_entities`.

Для `playlist_create` очередь хранит клиентский UUID плейлиста, UUID запроса, исходную версию 0 и название. Представление `projected_playlists` включает эти строки даже до первого снимка, выводит статус создания и показывает по одной карточке на UUID. При чтении страницы состояние локальных созданий входит в метку курсора. Подтверждение удаляется вместе с применением серверной карточки нужной или более новой ревизии.

Для переименования `playlist_edit` хранит новое название и исходную ревизию. Представление `playlist_cards` накладывает последнее название из очереди на серверную карточку и отмечает ожидание или конфликт. В метку локального курсора входит состояние правок карточки.

Курсор страницы локальной копии учитывает курсор синхронизации, выбранный список, скрытые и локально вставленные позиции и перестановки. После изменения локальных правок запрос со старым курсором возвращает `SYNC_CONFLICT`. После этого список нужно перечитать с первой страницы.

После ответа сервера состояние становится `acknowledged`, а поле `confirmed_revision` хранит подтверждённую ревизию. Строка продолжает влиять на локальный список до применения соответствующего серверного изменения.

Состояние `conflict` сохраняет исходную правку и приостанавливает её отправку. Конфликтующие вставка и перестановка исключаются из локальной проекции и доступны для отмены на странице аккаунта. При подтверждении удаления клиент записывает новый UUID и выбранную ревизию, сохраняя исходное место операции в очереди. При отмене строка удаляется из очереди.

Нативные операции лайка хранятся в той же очереди с `kind=like`, ID записи, `base_version` и `payload.active`. Проекция читает последнее ожидающее состояние поверх серверной копии и учитывает его в курсоре списка. Подтверждение сохраняет версию и канонический ID из ответа сервера. Строка остаётся в очереди, пока снимок или pull не применит состояние канонической записи той же или более новой версии.

Конфликт лайка приостанавливает очередь этой записи. Нативный пересмотр возвращает последнюю сохранённую правку и текущее локальное серверное состояние. Отмена убирает конфликт и последующие ожидающие правки этой записи. Подтверждение сверяет показанную версию и записывает последнее намерение с новым UUID.

```mermaid
erDiagram
  AUDIO_ASSETS ||--o{ STORAGE_REASONS : retained_by
  AUDIO_ASSETS ||--o{ ANALYSIS_QUEUE : input
  CACHED_ENTITIES ||--o{ PLAYLIST_ITEMS : projects
  CACHED_ENTITIES ||--o{ QUEUE_ITEMS : resolves
  PLAYBACK_JOURNAL ||--o| OUTBOX : stages
```

## План расширения (ADR-23…25)

Локальные audio_assets и managed-audio остаются независимыми от общего реестра Storage. Кэшировать карточки релизов, ссылки на обложки и миниатюры, provenance источников и pending операции регистрации успешного получения. Не хранить долговечные read tickets и секреты узла в WebView. При удалении аккаунта локальный профиль удаляется по ADR-17, общий каталог и общие файлы остаются согласно отдельной политике Storage. [SHARED_STORAGE.md](SHARED_STORAGE.md).

`discovery_source_hints` (0031) — локальные заменяемые подсказки для кандидатов внешнего каталога. Ключ включает внешний ID, исполнителя, название и длительность; payload содержит только идентификатор аудиоисточника и его метаданные, TTL 7 дней, лимит 2048. Не входит в snapshot/outbox; не является доказательством канонической идентичности или наличия аудио. При отказе подсказки запускается обычный подбор.

## Дополнения к локальной схеме

- [0040](../apps/client/src-tauri/migrations/0040_local_embedding_analysis.sql): `local_embedding_analysis` хранит device_id, recording_id, asset_id, model_key, complete и retry_after для готового managed audio. Состояние анализа не является персональным сетевым вектором.
- [0042](../apps/client/src-tauri/migrations/0042_playlist_cover.sql): локальная проекция `local_playlist_metadata` объединяет последнее изменённое поле title/description/cover из outbox. [0045](../apps/client/src-tauri/migrations/0045_playlist_item_additions.sql) вычисляет `cover_tracks` (до 50 уникальных записей в порядке добавления, включая pending inserts), независимо от перестановки.
- [0043](../apps/client/src-tauri/migrations/0043_playlist_download_intents.sql): локальный PK (device_id, playlist_id), представление `playlist_download_tracks` читает видимые позиции и canonical redirects. Не входит в серверный sync.
- [0046](../apps/client/src-tauri/migrations/0046_playlist_creation_description.sql) сохраняет описание локального создания плейлиста в проекции.

- [0047](../apps/client/src-tauri/migrations/0047_lyrics_checks.sql): `lyrics_checks` сохраняет результат missing/retry/plain, исходный запрос, срок повторной проверки и число ошибок по записи/провайдеру в профильной БД.
- [0048](../apps/client/src-tauri/migrations/0048_managed_audio_unlimited_size.sql): пересоздаёт `managed_audio` без фиксированного максимума размера, сохраняя записи, retention, результаты анализа и триггеры.
- [0062](../apps/client/src-tauri/migrations/0062_managed_audio_legacy_formats.sql): допускает AAC/Ogg/Opus, сохраняя catalog_payload, реестр, retention, результаты анализа и триггеры.
- [0049](../apps/client/src-tauri/migrations/0049_embedding_analysis_timings.sql), [0050](../apps/client/src-tauri/migrations/0050_embedding_analysis_parallelism.sql), [0051](../apps/client/src-tauri/migrations/0051_embedding_analysis_rolling_pool.sql): история замеров по устройству и модели, настройка параллелизма 1–20, отдельные интервалы завершения скользящего пула; групповые замеры остаются историческими. Старые завершённые задачи без замера не получают фиктивную длительность.
- [0052](../apps/client/src-tauri/migrations/0052_lyrics_lookup_timings.sql): история длительности и интервалов фоновых проверок текстов по устройству; сохранённые тексты и результаты поиска не изменяются.

- [0053](../apps/client/src-tauri/migrations/0053_catalog_read_indexes.sql): индексы для canonical redirects и чтения display metadata/URL обложек из provider_observations; данные и идентичность записей не меняются.
- [0054](../apps/client/src-tauri/migrations/0054_prefetched_catalog_sources.sql): `prefetched_catalog_sources` с PK (device_id, recording_id), title, artist, duration_ms, provider, external_key. Это локальная подсказка источника после фоновой проверки, не доказательство успешного воспроизведения, не аудиофайл и не синхронизируемое намерение скачивания.

Семантика синхронизации и загрузок — [SYNC.md](SYNC.md), [DOWNLOADS.md](DOWNLOADS.md).

- [0055](../apps/client/src-tauri/migrations/0055_lyrics_retry_diagnostics.sql): `lyrics_checks.last_error` и `checked_at` для диагностики фонового поиска. Для профилей, созданных на незавершённой ветке с прежним номером 0054, при открытии проверяется точный checksum и наличие обеих колонок; только известная успешная запись журнала переносится на 0055, а миграция prefetch 0054 выполняется штатно. Данные не удаляются, неизвестные checksum не исправляются автоматически.
- [0056](../apps/client/src-tauri/migrations/0056_manual_youtube_download.sql): добавляет флаг `provider_observations.manual_youtube` (0/1, по умолчанию 0). Для явного запроса discovery-загрузки выбранный YouTube ID сохраняется в существующем `external_key`, а флаг запрещает автоматическую замену источника при нативном скачивании. Существующие намерения не меняются.

- [0058](../apps/client/src-tauri/migrations/0058_manual_youtube_ignore_duration.sql): локальный флаг `provider_observations.ignore_duration` (0/1, по умолчанию 0), действует только для явно выбранного YouTube-источника. Новое намерение без галочки сбрасывает флаг; автоматические загрузки его не используют.
- [0064](../apps/client/src-tauri/migrations/0064_auto_cleanup_policy.sql): добавляет в локальную `auto_download_policy` поле `auto_cleanup_enabled` с default 1 и проверкой 0/1; существующие настройки, реестр аудио и данные сохраняются. Отключение через IPC транзакционно сбрасывает `managed_retention` текущего профиля.

В нативном коде единственный владелец вычисления пути и запуска миграций
профиля — `library::profile_db`. `library::local_profile` сначала проверяет
сессию и устройство и удерживает доступ до конца локальной операции.
`library::sync_snapshot` публикует проекцию, `library::playlists::outbox`
записывает и воспроизводит локальные изменения; проверка ключей строк общая
в `library::projection_keys`. Данные на диске не перемещаются.

Миграция 0066 ускоряет сопоставление Discovery. Индекс пропускает старые ключи подсказок, которые не являются JSON; строки подсказок сохраняются. Для базы, уже открывавшейся на раннем Audit 21, точный известный checksum и форма индекса проверяются, после чего этот индекс и отметка миграции заменяются одной транзакцией. Неизвестные миграции автоматически не переписываются.
