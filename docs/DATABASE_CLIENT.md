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
| analysis_queue | recording_id U, model_version S, asset_id U→audio_assets, state S, attempts I, retry_at T?; PK(recording_id,model_version); asset FK обнуляется либо задача отменяется до чистки. |
| local_settings | key S PK, value J, modified_at T; тема, язык, Wi-Fi, автоскачивание; секреты не в SQLite. |

Связь файлов с каталогом допускает локальные ещё не сопоставленные записи. Кеш-проекции могут временно отсутствовать; каталог восстанавливается из snapshot без потери файлов и outbox. Для действий хранения и очереди идентификатор представления и FK на файл валидируются локальной транзакцией. Снятие доступа к SAF даёт состояние missing, а не повод удалять запись. Обратная совместимость миграций проверяется на реальных схемах предыдущего релиза.

Действие в очереди Windows сохраняет привязку после открытия выбранного файла. Привязка принадлежит профилю сервера и аккаунта, сохраняется при обновлении снимка и используется только при действующем офлайн-допуске. Исходный файл остаётся по выбранному пути. При следующем открытии Windows проверяет файл заново и предлагает повторный выбор, если прежний файл недоступен.

Отчёт о доступности хранится в `outbox` с `kind=availability` и локальным ключом `device_id/recording_id`. В push идентификатором сущности служит UUID записи, а тело отчёта содержит только `state`. Очередь выбирается по устройству текущей сессии. Путь хранится отдельно в `local_audio_links`. Поле `conflict_revision` хранит версию сервера для повторного наблюдения. При миграции оно заполняется для прежнего конфликта, если в кеше есть отчёт этого устройства с версией, отличной от исходной. Остальные прежние операции остаются в очереди. Клиент читает отчёты для записей текущей страницы каталога из завершённой проекции `include_availability` через индекс по `payload.recording_id`.

Нативный клиент хранит снимок в `profiles/<profile UUID>/sync.sqlite`. UUID профиля вычисляется из адреса сервера и ID аккаунта. Строки снимка лежат в `cached_entities` с ключом `(kind, entity_id)`. Позиции плейлистов сохраняются в виде строк `playlist_item` с порядком в payload. Строки `like` хранят версию и состояние, включая снятые лайки с `active=false`. Для строк `availability` локальный `entity_id` имеет вид `device_id/recording_id`, поэтому отчёты разных устройств по одной записи сохраняются отдельно. Курсор и флаги `include_likes` и `include_availability` для следующего pull хранятся в `sync_state` со scope `library`. При миграции новый флаг прежнего курсора равен 0, локальная копия и очередь сохраняются. Временная таблица страниц принадлежит соединению загрузки. При обрыве соединение закрывается, а последняя завершённая проекция остаётся доступной.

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
