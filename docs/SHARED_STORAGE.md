# Общее хранилище MeowWave (ADR-23/24)

Архитектура и сценарии владельца определены в ADR-23/24/26. Реализованные маршруты описаны в [OpenAPI](openapi.yaml), текущие режимы пополнения — в разделе [автоматической сверки](#автоматическая-сверка-библиотеки), запуск — в [DEPLOYMENT.md](DEPLOYMENT.md).

## Распределение ответственности

- Центральный сервер (целевой хост старый телефон, платформа переносима): SQLite, пользователи, каталог, устойчивые дескрипторы источников, реестр общих копий, очередь, настройки пополнения, ссылки на обложки. Миниатюры возвращает без постоянного хранения. Не принимает, не проксирует и не сохраняет аудио. Рекомендации и очередь работают при выключенном ПК.
- Storage (на том же M51, на Windows-ПК или отдельно): отдельный Rust-процесс, музыка и обложки на выбранном диске, технический реестр SQLite, HTTP-раздача и worker пополнения. Не зависит от открытого клиента. Никаких обязательных облачных сервисов. Стабильный node_id, адрес может меняться. Первая версия — один узел; возможность нескольких в модели, без P2P/репликации.
- Клиент: локальное аудио, кэш обложек, получение по разрешению и проверка файлов, внешний fallback. Веб UI не получает credentials Storage или произвольные пути. Анализ только в Windows-клиенте над готовой локальной загрузкой (ADR-27).

## Сквозной сценарий (REQUIRED)

A ищет песню: каталог и провайдеры автоматически, без выбора/разрешения на запрос. Если неизвестная запись реально получена/воспроизведена, регистрируются каноническая или provisional запись, стабильный provider + external_key, исходная публичная страница (если есть), provenance, длительность и доказательства успешного получения; не сохранять истекающие CDN URLs, cookies, токены. Данные об источнике идемпотентно фиксируются на Server даже при выключенном Storage. Намерение пополнения появляется только при отдельном основании сохранения/скачивания, а не от факта прослушивания (0071/0091). При временно недоступном телефоне сохраняется локальный outbox, повтор при восстановлении связи; не блокировать звук.

B ищет ту же запись: сначала точный канон каталога; при воспроизведении локальная проверенная копия → последний успешно открытый дескриптор текущего профиля, если известен → подтверждённый объект доступного Storage → другие известные совместимые источники → новый поиск с проверкой версии. Не сканировать все источники заново, если достаточная идентичность и известный рабочий источник уже есть; общий пользовательский поиск всё равно может возвращать дополнительные релевантные записи. Если ПК выключен, обход без ожидания долгого сетевого timeout. В случае 404/timeout/обрыва/неверного digest переходим к следующему пути; не объединяем разные версии. При смене источника не склеивать байты разных объектов. Если все отказали — стабильная локализованная ошибка. При доступном хранилище B получает файл напрямую с ПК; телефон выдаёт только разрешение. Общее хранение и раздача допускаются для контента с соответствующими правами; наличие внешнего descriptor само по себе этого не доказывает. Никакого DRM или обхода контроля доступа.

## Управление пополнением (REQUIRED)

Главный аккаунт управляет постоянной политикой `auto_fill_enabled`, в том числе при недоступном узле. Выключение ставит пополнение на паузу, существующие файлы остаются доступны. Текущая панель использует автоматическую сверку, отдельный повтор ошибки и отмену задач владельцем. Отмена останавливает автоматическое пополнение для записи до явного повтора из истории; существующие файлы не удаляются. Список крупнейших файлов не показывается в настройках. Владелец может удалить отозванный узел из списка: сервер сохраняет его идентификатор, поколение и реестр файлов для безопасного повторного подключения, но исключает узел из обзора и инвентаря. Файлы на диске не удаляются. Ручной batch из исходного сценария ADR-24 и AC-25 сохранён как API совместимости, его кнопка удалена из панели. Смена настройки использует CAS, проверку роли владельца и аудит.

PROPOSED очередь: лайк, пользовательский download, добавление в личный плейлист, сохранённый альбом (известные треки) создают один intent на канон. Простое прослушивание, поиск, рекомендации, просмотр альбома и импорт каталога не ставят все результаты на загрузку. Если у track ещё нет проверенного источника — resolve job, не ложное ready. Снятие лайка не удаляет общий объект. Политика триггеров и максимальный размер диска конфигурируемы; автоматическое улучшение качества не включать без решения.

## Модель данных

Существующие recordings, recording_sources, releases, release_tracks остаются каноном. Ниже приведена логическая модель. Фактическая схема находится в [миграциях Server](../apps/server/migrations).

| Сущность | Поля и ограничения |
|---|---|
| storage_nodes | id, credential fingerprint, endpoint(s), generation, last_heartbeat, capabilities, disk summary, enabled/revoked. Online вычисляется по свежести heartbeat/health, отдельно от присутствия файла. |
| audio_assets | id, recording_id, originating_source_id, sha256, size_bytes, format/container/codec, bitrate, sample_rate, duration_ms, fingerprint, verification_state; разные кодеки — разные assets, уникальность digest для физической копии. |
| artwork_assets | id, release/artist/recording association, provenance, content digest, size, dimensions, variant, revision; подробности ARTWORK. |
| storage_objects | node_id, asset/object_id, opaque object_key, hash, size, status, verified_at, generation; unique(node_id,object_key). Абсолютные пути только в локальной конфигурации Storage. |
| storage_jobs | id, canonical target, kind (audio/artwork/resolve), priority, status, attempt, next_attempt_at, lease_until, fence, error_code, batch_id/intent, idempotency_key. Один активный intent на цель и профиль качества. |
| storage_policy | singleton/owner, auto_fill_enabled, revision, limits; ручные batches и audit отдельно. |

Отделить состояние файла ready/missing/corrupt от состояния узла online/stale/revoked. Истёкший heartbeat не стирает inventory. Merge канона сохраняет asset/source links и объединяет pending intents без потери истории. Восстановление центрального backup не доверяет старой ready-карточке до сверки node generation/inventory.

## Протокол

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
Server и Storage могут работать на одном телефоне/ПК или раздельно. Упоминания «телефон выдаёт, ПК раздаёт» — вариант размещения, не ограничение. При совместном размещении аудио в корне Storage, не в БД/API Server. При переезде остановить исходный writer, перенести и проверить snapshot, server_id/node_id, ключи авторизации, deletion journal, политику/очередь, storage.sqlite и объекты с digest; конфигурируемые пути/endpoint, reconcile, rollback. Не запускать две копии с одинаковым ID. Смена адреса клиента сохраняет профиль по ADR-22. M51: 6 ГБ RAM, 128 ГБ, 105,2 ГБ свободно после сброса по измерению владельца. PROPOSED: лимит 80 ГБ и резерв места. Проверить ARM64 Termux и Windows на реальных хостах, не считать Linux ARM64 бинарник доказательством Android-совместимости. Storage не выполняет inference даже на ПК.

## Реализованные сценарии и оставшаяся приёмка

- STORAGE-02: pairing, node credentials/generation, owner-only политика, миграции 0051–0056, claim/renew/fail/describe/complete/inventory, scoped audio/artwork tickets; OpenAPI и generated types.
- STORAGE-03/04: отдельный Storage, защищённый root и стабильный node ID, автоматический worker (одна задача за цикл) по устойчивым дескрипторам центрального каталога через общие нативные адаптеры. Проверка SHA-256, формата, длительности (ffprobe), декодирование изображений, disk budget/reserve, атомарная запись; completion receipt с fence, повтор ACK, manual batch, retry. Неизвестные права не означают разрешение на общее хранение.
- STORAGE-05: owner UI RU/EN с состоянием узлов, диском, политикой, очередью, pairing и инвентарём (ready/pending/missing/corrupt). Для retry после ошибки источника используется существующая кнопка.
- STORAGE-06: прямые GET/HEAD/Range, проверка ticket и текущего отзыва, SHA-256/ETag/size; Windows fallback local → Storage → до 8 известных совместимых дескрипторов, повторное наблюдение успешного источника; полноразмерная обложка загружается при открытии альбома с fallback на кэш/миниатюру. Android audio runtime остаётся в этапе 5.
- STORAGE-07: сверка известных digest по страницам, CAS по observed_at, восстановление lost/missing/corrupt, карантин вместо перезаписи повреждённого объекта; отдельная политика retention, SHA-256 не служит доказательством идентичности разных записей.
- STORAGE-08: scripts/storage/install-windows.ps1 (Task Scheduler, при входе пользователя) и install-termux.sh (Termux:Boot), конфиг путей и узлов, инструкции [DEPLOYMENT.md](DEPLOYMENT.md).

**Открыто:** подбор нового источника самим узлом после исчерпания известных совместимых дескрипторов и сквозные проверки на телефоне, ПК и двух клиентах. Один worker обрабатывает задачи последовательно. Работы по AC-24…26/29 отражены в [дорожной карте](ROADMAP.md#ближайшие-шаги).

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

## Наблюдения источников и управление очередью — реализация

Миграция 0071 удаляет триггеры создания намерений от playback и очищает незавершённые playback-only намерения без удаления готовых общих объектов. Успешное временное воспроизведение подтверждает источник (0091), но не выдаёт разрешение на постоянное хранение. Лайки, личные коллекции и явные загрузки остаются независимыми основаниями. Приёмочный сценарий: воспроизвести новую запись без лайка/скачивания, проверить отсутствие постоянных задач и сохранение возможности повторного воспроизведения; повторить с явным сохранением.

Панель владельца показывает состояние узлов, заполнение диска, политику, задачи и историю; настройки сохраняются при изменениях. Ошибочные задания можно повторить, очередь — отменять доступными действиями; история очищается отдельно. Не требуется вручную планировать недостающие объекты. Для отключённого отозванного узла доступно скрытие (forget, 0072): его идентичность и инвентарь сохраняются для fencing и повторного pairing. Удаление общей копии не является действием текущей панели; совместимые административные API остаются в контракте. [Панель](../apps/client/src/features/manage-storage/ui/StorageAdminPanel.vue).

## Тексты песен

Опциональный режим `MEOWWAVE_SHARED_LYRICS_ENABLED=1` на Server (выключен по умолчанию) разрешает Storage сверять тексты существующих и новых проверенных аудиообъектов. Запросы к LRCLIB используют общий с Client адаптер. Манифест и .lrc/.txt сохраняются рядом с аудио, включая прежние blob-объекты; неизвестные файлы не перезаписываются. Реестр Server содержит только состояние, метаданные сопоставления, digest, размер, формат, generation и срок повторной проверки. Клиент читает манифест напрямую через scope lyrics:read, проверяет его digest и метаданные. Центральный API не проксирует текст. При выключенной опции локальное получение остаётся доступным. См. [LYRICS.md](LYRICS.md).
