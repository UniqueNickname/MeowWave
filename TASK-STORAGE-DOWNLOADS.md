# Storage · Централизованная загрузка аудио

## Цель

Storage становится единственным механизмом загрузки аудио из внешних источников (Flacora, Monochrome, YouTube, SoundCloud и др.). Server управляет очередью заданий и приоритетами. Клиенты (Windows, Android) только воспроизводят и скачивают готовые файлы из Storage.

## Критерии приёмки

- [x] Ветка `feat/storage-centralized-downloads` от актуального `main` (4c1682ab); Conventional Commits; без merge в `main`.
- [ ] Все источники загружают аудио через Storage (Flacora, YouTube/SoundCloud, Monochrome, VK).
- [x] Server: единый контракт получения аудио, приоритеты 1–6, миграция старых значений, presence-сигнал «сейчас играет + следующий трек».
- [ ] Четыре типа хранения разделены: временные файлы загрузчиков (`temporary/`), кеш онлайн-воспроизведения, постоянное хранилище коллекции, локальные офлайн-копии клиентов. `temporary/` и постоянное хранилище готовы (этап 5); кеш онлайн-воспроизведения — этап 7.
- [ ] HTTP Range, resume, прогрессивная передача, дедупликация одновременных запросов одного трека.
- [ ] Кроссплатформенность: Windows x64, Linux x64, Linux ARM64, Android ARM64 (Termux); без жёстких Windows-путей; обнаружение FFmpeg/yt-dlp/расширений с диагностикой; недоступность одного загрузчика не ломает Storage.
- [ ] Внешний Download Worker полностью реализован (не только архитектурная возможность): лёгкий загрузчик с claim → SearchPlan → поиск/кандидаты/дескрипторы/качество → PUT в основной Storage; регистрация, heartbeat, preferred, параллельность, админка «Загрузчики».
- [ ] Сохранены: ручное скачивание, альбомы, импорт, автозагрузка, улучшение качества (сначала новый файл, затем замена), повторный поиск, настройки, очередь, прогресс, онлайн/офлайн, синхронизация, обложки.
- [ ] Клиентские загрузчики удалены после проверки новой реализации: прямого клиентского fallback для основных источников нет; VK — единственное согласованное исключение для ручной клиентской загрузки по ссылке; Monochrome скачивается через Storage или внешний Worker (клиент отвечает только за интерактивную авторизацию); остальные удалены.
- [ ] Тесты (~16 сценариев) и сборки Server/Storage/Windows/Android.
- [ ] README и профильная документация актуализированы.
- [ ] Отчёт: изменения, результаты тестов, ограничения, совместимость загрузчиков с платформами.

## Решения

| Вопрос | Решение |
| --- | --- |
| Что удалить у клиентов? | VK остаётся единственным согласованным исключением — ручная клиентская загрузка по ссылке. Flacora и прочие удаляются с клиента, работают через Storage. Monochrome скачивается через Storage или внешний Worker; клиент решает капчу (интерактивная авторизация), сессия передаётся на Storage через Server. Без флага STORAGE_ONLY. |
| Обмен сессией Monochrome | Клиент решает Turnstile, меняет токен на сессию (`exchange_challenge`) и пушит её account-scoped (`storage_monochrome_sessions`, миграция 0160). Storage забирает свежайшую неистёкшую сессию по Bearer-токену узла и инжектирует адаптеру (`set_session`). При истечении воркер получает `AUTH_REQUIRED` (retryable) — клиент повторно решает Turnstile. Сессия не привязана к IP/UA. |
| Шкала приоритетов | Хранимые приоритеты задания (`storage_jobs.priority`): 60 ручное скачивание / 40 импорт / 20 фоновая автозагрузка / 10 фоновое улучшение. Уровни «текущий трек» (100) и «предзагрузка очереди» (80) выражены временной сортировкой CASE в claim (см. «Поднятие приоритета»), хранимым значением не становятся. Миграция 0159: 20→10 (upgrade), 10→20, 0→20 одним CASE. |
| Промежуточный файл | `TASK-STORAGE-DOWNLOADS.md` в корне (по конвенции `TASK-MUSIC-SOURCES-05.md`). |
| Поднятие приоритета | Новый серверный эндпоинт `POST /v1/storage/playback-presence` (список треков, позиция 0 = сейчас играет, ≤8, TTL 60с), таблица `storage_playback_presence`; в claim — сортировка CASE (now-playing → queued → остальные) поверх `priority DESC`. Повышение временное: исходный приоритет задания в БД не изменяется, после истечения presence задание возвращается к своему приоритету. |
| Архитектура | Не создавать параллельную — расширять существующую (Storage worker + native-music адаптеры). |

## Прогресс

### Этап 0 — ветка и файл

- [x] Ветка `feat/storage-centralized-downloads` от `main` (4c1682ab).
- [x] Создан этот файл.
- [x] Commit: `chore(plan): add storage downloads task tracker`.

### Этап 1 — сервер: приоритеты и presence

- [x] `PRIORITY_*` константы в `queue.rs` (хранимые 60/40/20/10; уровни 100/80 — временная сортировка claim); claim сортирует по priority DESC и live-presence (CASE now-playing → queued → остальные).
- [x] `enqueue_audio`/`enqueue_missing` — параметр priority; автозагрузка → `PRIORITY_AUTO_DOWNLOAD`, импорт → `PRIORITY_IMPORT`, ручное → `PRIORITY_MANUAL_DOWNLOAD`, улучшение → `PRIORITY_UPGRADE`.
- [x] Миграция `0159_storage_playback_priority.sql`: remap старых приоритетов (20→10, 10→20, 0→20) + таблица `storage_playback_presence`.
- [x] Эндпоинт `POST /v1/storage/playback-presence` (`playback.rs`): ≤8 треков, позиция 0 = сейчас играет, TTL 60с; поднятие приоритета заданий через `MAX(priority, …)`.
- [x] Тесты: remap приоритетов в миграции (`database.rs`), единая шкала + дедупликация (`storage_audio.rs`), claim по priority и presence (`storage_presence.rs`).
- [x] Проверки и commit.

### Этап 2 — Storage: Flacora и диагностика

- [x] Обнаружение FFmpeg/yt-dlp/расширений с диагностикой: команда `meowwave-storage doctor` (ffmpeg/ffprobe из `MEOWWAVE_FFMPEG_PATH` или PATH, yt-dlp из `MEOWWAVE_YTDLP_PATH` или PATH, конфигурация Flacora-расширений); публичный `flacora_configured()` в native-music.
- [x] Flacora-загрузка через Storage (кроссплатформенно): Flacora объявлена источником `Storage+Download`; `prepare` принимает подсказку «artist title» и переоткрывает каталог при холодном кеше Storage; серверный `describe` включает flacora-дескрипторы; flacora-сэмплы статистики не отсеиваются.
- [x] Недоступность одного загрузчика не останавливает Storage: `SourceUnavailable` → следующий источник (покрыто тестами `source_unavailable_falls_through_to_the_next_source` и цепочкой worker); `doctor` диагностирует без остановки.
- [x] Тесты: холодный кеш Flacora переоткрывается подсказкой (`storage_prepare_rediscovers_a_cold_catalog_by_the_artist_title_hint`, unix).
- [x] Проверки и commit.

### Этап 3 — Monochrome: обмен общей сессией

- [x] Адаптер native-music: внешний кеш сессии `EXTERNAL` + `set_session(Option<(String, u64)>)`; `exchange_challenge(turnstile) -> (session, expires_unix_ms)`; 401 сбрасывает оба кеша; после хука капчи сессия переиспользуется (одноразовый токен не тратится дважды). Тесты: 166 passed.
- [x] Сервер: миграция `0160_storage_monochrome_sessions.sql` (account-scoped, `user_id` PK); роуты `POST /v1/storage/monochrome-session` (клиентский пуш, Bearer сессии) и `POST /v1/storage/jobs/monochrome-session` (node-fetch, Bearer узла + generation; отдаёт свежайшую неистёкшую).
- [x] Клиент: после решения Turnstile `share_session` меняет токен на сессию, кешет локально и пушит на Server (`v1/storage/monochrome-session`).
- [x] Storage: воркер забирает сессию перед аудио-задачкой с источником monochrome и инжектирует `set_session`; отсутствие сессии не ломает загрузку.
- [x] Код ошибки `AUTH_REQUIRED` (retryable) в `worker/failure.rs` и `queue.rs`; маппинг `ProviderAuthenticationRequired`/`AuthRequired` → приоритет над сетевыми ошибками.
- [x] Тесты сервера (`monochrome_session.rs` — node читает свежайшую неистёкшую сессию после пуша клиента) и commit.

### Этап 4 — Windows: Storage-only воспроизведение

- [x] Фаза `Waiting`: если ready-объекта Storage нет, джоба ждёт его (поллинг `catalog::storage::fetch` каждые 5 с, таймаут 120 с) и лишь затем падает на прямую клиентскую загрузку; отмена работает в любой момент. `Phase::Waiting` в `downloads/models.rs`, `running()`/`cancel()` в `downloads/windows.rs`, фронтенд `DownloadPhase`/`ACTIVE_PHASES`/кнопка отмены, i18n `download_waiting` ru/en. Регрессии: `job_run.rs` (waiting активна и отменяема), `download-inventory.test.ts` (waiting — активная загрузка), `downloads-page.test.ts` (рендер «Waiting for Storage» + кнопка отмены).
- [x] `catalog_playback.rs`: Storage-first путь уже реализован в `main` (локальная копия → `storage::fetch` по signed ticket → `OpenExternal`; далее дескрипторы и поиск). Изменений не потребовалось.
- [ ] Удаление клиентских загрузчиков (кроме Monochrome/VK) — этап 8.
- [~] Visual acceptance UI: фаза `waiting` проверена рендер-тестом DOM (en, светлая тема по умолчанию); полная визуальная приёмка WebView2 RU/EN Light/Dark остаётся открытой.

### Этап 5 — кеш и постоянное хранилище

- [x] Автоочистка кеша с лимитом.
- [x] Разделение: временный кеш / постоянное хранилище / локальные копии клиента. `temporary/` — рабочая область загрузок: сироты прерванного запуска удаляются при открытии узла под эксклюзивным lock (`open_runtime`), объём новых загрузок ограничен бюджетом и резервом диска. Постоянное хранилище (`audio/`, `artwork/`, карантин) накопительное, удаление только явным админским действием. Локальные копии клиента живут в профиле (managed-каталог, byte_budget, 14-дневный retention с защитой). Регрессионный тест `opening_clears_orphaned_temporary_files`; обновлён SHARED_STORAGE.md.
- [x] Проверка и commit.

### Этап 6 — внешний Download Worker

Переиспользуемый компонент Download Worker без дублей логики (загрузчики, SearchPlan, сопоставление кандидатов, выбор качества, ошибки).

**ТЗ (10 разделов):**

1. **Компонмент Worker.** Лёгкий загрузчик: claim задания → describe → полноценный SearchPlan на стороне Worker (самостоятельный поиск аудио, подбор кандидатов, формирование дескрипторов, улучшение качества) → скачивание во временный файл (native-music адаптеры, общий SearchPlan/сопоставление/выбор качества/ошибки) → PUT байтов в основной Storage со ticket (образец клиентского fallback `worker/fallback.rs::upload_fallback`/`receive`). Объект владеет основной Storage; claim и владение развязаны.
2. **Регистрация и авторизация.** admin создаёт pairing (`role` builtin/external + `display_name`); узел.pair по одноразовому токену; уникальный id + отображаемое имя; heartbeat (диск + зависимости ffmpeg/ffprobe/yt-dlp/Flacora + поддерживаемые источники); автопереподключение; отзыв доступа; обнаружение загрузчиков/зависимостей/возможностей; настройка параллельных заданий (`max_concurrent_jobs` 1..=16).
3. **Единая серверная очередь.** Учёт приоритета, доступности Worker, источников, зависимостей, нагрузки, preference встроенный/внешний, lease/heartbeat/fencing. Per-node лимит = min(глобальный, узловой); глобальный — потолок очереди. Незапрошенный узел берёт задание, только пока нет онлайн-узла с `preferred` и свободной ёмкостью.
4. **Передача аудио.** Подтверждение сохранения (PUT → download-claim → receive → complete) и очистка временных файлов.
5. **Отказоустойчивость.** Возврат задания в очередь при потере lease; сохранённые файлы доступны; полноценная работа без внешних Worker (встроенный Storage качает и хранит сам).
6. **Админка.** Раздел «Загрузчики» в десктопном клиенте (Ambient Glass): список Worker, статус, источники, зависимости, текущие задания, параллельность, активность/ошибки; подключение/отключение/настройка/preferred/отзыв.
7. **Кроссплатформенность.** Windows x64 / Linux x64 / Linux ARM64 / Android ARM64-Termux без GUI; интерактивная авторизация Monochrome отделена от загрузки; VK — исключение для ручной клиентской загрузки.
8. **Безопасность.** Worker без админ-доступа; токены не в логах.
9. **Тесты.** ~12 сценариев.
10. **Без Redis/RabbitMQ/Kubernetes**, не заглушки; обновить README/DEPLOYMENT/TASK-STORAGE-DOWNLOADS.md.

**Подтверждённые решения (4):**

1. Внешний Worker — лёгкий загрузчик + PUT в основной Storage со ticket; объект владеет основной Storage; claim у Worker, сохранение/завершение у основного Storage (сервер допускает завершение владельцем при claimant ≠ owner через `download-claim` — привязка задания к владельцу по ticket).
2. Preference — флаг `preferred` у узла; предпочтение учитывается только среди доступных исполнителей, совместимых с конкретным заданием (источники, зависимости); незапрошенный узел берёт задание, только пока нет онлайн-узла с preferred и свободной ёмкостью; флаг переключает владелец в админке.
3. Параллельность — per-node `max_concurrent_jobs` (1..=16); эффективный лимит = min(глобальный из `storage_policy`, узловой); глобальный остаётся потолком очереди.
4. Роль и возможности — роль (`builtin`/`external`) + `display_name` задаёт админ при pairing; heartbeat репортит зависимости (ffmpeg/ffprobe/yt-dlp/Flacora) и поддерживаемые источники; сервер хранит и показывает в админке «Загрузчики».

**Подплан:**

- [~] Сервер: миграция 0161, pairing, heartbeat, per-node лимит, совместимость preferred по типу задания, объединённый claim resolve/audio, передача права завершения только назначенному встроенному Storage. Реализация и регрессии готовы к CI; проверка передачи на двух реальных узлах ещё открыта.
- [~] Storage: режим `worker` для внешнего узла, claim resolve/audio → общий SearchPlan → временный файл → PUT с ticket в основной Storage; владелец заново проверяет байты/длительность и завершает fenced job. Heartbeat сообщает эффективные возможности. Код требует CI и сквозной проверки с двумя узлами.
- [~] Админка: pairing, настройки и диагностика Worker (сброс имени/узлового лимита через null, платформа/архитектура/версия, источники/зависимости, активные задания, слоты, последняя активность/ошибка) реализованы в коде; нужны CI и проверка отображения на реальном узле.
- [~] Добавлены регрессии сброса Worker-настроек, совместимости типов заданий и приоритета, doctor, диагностики, fencing/destination ticket и SearchPlan. Новые тесты ещё не подтверждены CI; сетевой сквозной сценарий с разрешённым тестовым файлом и платформы остаются открыты.

**Остаётся в этапе 6:** проверить сквозной поток на двух узлах, отказоустойчивость после передачи lease, полное сопоставление/качество (в том числе отдельный путь upgrade с гарантией «новый лучше старого»), фактическую параллельность, платформы Windows/Linux/ARM64/Termux. До этого этап и административную часть не считать полностью завершёнными.

### Этап 7 — кеш онлайн-воспроизведения (переработка хранения после этапа 5)

Этап 5 закрыт преждевременно: `temporary/` — не кеш онлайн-воспроизведения, а рабочая область загрузок. Требуется четвёртый тип хранения — кеш готовых аудиофайлов для онлайн-воспроизведения.

**Четыре типа хранения:**

1. Временные рабочие файлы загрузчиков (`temporary/`) — готовы (этап 5).
2. Кеш готовых аудиофайлов для онлайн-воспроизведения — этот этап.
3. Постоянное хранилище коллекции (`audio/`, `artwork/`, карантин) — готово.
4. Локальные офлайн-копии клиентов (профиль) — готовы.

**Требования к кешу:**

- [ ] Треки только для онлайн-прослушивания не попадают автоматически в постоянное хранилище.
- [ ] Настраиваемый лимит объёма кеша.
- [ ] Срок хранения (TTL) и вытеснение давно неиспользуемых файлов (LRU).
- [ ] Защита воспроизводимых треков и активных передач от удаления.
- [ ] Переиспользование уже скачанного файла при добавлении в постоянную коллекцию без повторной загрузки.
- [ ] Кеш учитывается в общем дисковом бюджете Storage.

**Подплан:**

- [ ] Сервер/Storage: каталог кеша, учёт использования, лимит/TTL/вытеснение, защита, переиспользование, дисковый бюджет.
- [ ] Тесты.
- [ ] Проверки и commit.

### Этап 8 — удаление устаревших клиентских загрузчиков

- [ ] Проверка новой реализации.
- [ ] Удаление кода.

### Этап 9 — тесты и сборки

- [ ] ~16 сценариев тестов.
- [ ] Сборки Server, Storage, Windows Client, Android Client.

### Этап 10 — документация

- [ ] README, профильная документация.

### Этап 11 — финальные проверки

- [ ] Форматирование, lint, типы, архитектура, контракты, размер файлов, сборка.
- [ ] `graphify update .`
- [ ] Итоговый diff.

## Результаты проверок

| Дата | Проверка | Результат |
| --- | --- | --- |
| 2026-12-25 | `cargo fmt --all -- --check` | ok |
| 2026-12-25 | `cargo test --locked -p meowwave-server` | ok; единственный сбой `recommendations::collections::weekly_releases_use_the_first_confirmed_day_and_canonical_group` воспроизводится на `main` (time-dependent: `date('now','-305 minutes')` уводит границу недельного окна при запуске до 05:05 UTC) |
| 2026-12-25 | `cargo clippy --locked -p meowwave-server --all-targets -- -D warnings` | ok |
| 2026-12-25 | `python scripts/check-file-length.py` | ok (1821 файл, лимит 500) |
| 2026-12-25 | `cargo test --locked -p meowwave-native-music` | ok (165+3+2; unix-тесты выполняются в CI) |
| 2026-12-25 | `cargo test --locked -p meowwave-storage` | ok (29+3) |
| 2026-12-25 | `cargo clippy -p meowwave-native-music -p meowwave-storage -p meowwave-server --all-targets -D warnings` | ok |
| 2026-12-25 | `cargo test --locked -p meowwave-server -j 2` | ok; единственный сбой — предсуществующий time-dependent `weekly_releases_use_the_first_confirmed_day_and_canonical_group` (воспроизводится на `main`) |
| 2026-12-25 | `meowwave-storage doctor` | ok (ffmpeg/ffprobe ok; yt-dlp и flacora — missing в текущем окружении) |
| 2026-12-25 | Этап 3 (Monochrome): `cargo test -p meowwave-server --test monochrome_session` | ok (1 passed) |
| 2026-12-25 | Этап 3: `cargo test --locked -p meowwave-server -j 2` | ok (346 unit + все интеграционные цели, 0 failed) |
| 2026-12-25 | Этап 3: `cargo test --locked -p meowwave-native-music` / `-p meowwave-storage` / `-p meowwave-client` | ok (166+3+2 / 29+3 / 258, 0 failed) |
| 2026-12-25 | Этап 3: fmt + clippy (server, storage, native-music, client) + check-file-length | ok |
| 2026-12-25 | Этап 4: `cargo test` client (262 запущено, 259 passed + 3 ignored; новый регрессионный тест waiting-фазы) | ok |
| 2026-12-25 | Этап 4: `cargo clippy --all-targets -D warnings` (client) + `cargo fmt --check` + check-file-length (1825 файлов) | ok |
| 2026-12-25 | Этап 4: `npm run typecheck` + `npm run lint` + `check:i18n` (2196 сообщений) + vitest 612/612 | ok |
| 2026-12-25 | Этап 4: `npm run test:e2e -- preview.spec.ts` | 2 предсуществующих падения `page.goto` (таймаут 15 с в данном окружении; воспроизводятся без изменений ветки) |
| 2026-12-25 | Этап 4: визуальная приёмка waiting-фазы | рендер-тест DOM (en): «Waiting for Storage», «Shared Storage», кнопка отмены; полная приёмка WebView2 остаётся открытой |
| 2026-12-25 | Этап 5: `cargo test --locked -p meowwave-storage` | ok (30 unit + 3 staging, 0 failed; новый регрессионный тест `opening_clears_orphaned_temporary_files`) |
| 2026-12-25 | Этап 5: `cargo clippy -p meowwave-storage --all-targets -D warnings` | ok |
| 2026-12-25 | Этап 5: `cargo test --locked -p meowwave-server -j 2` (после фикса presence-приоритета) | ok (1282 passed; единственный сбой — предсуществующий time-dependent, воспроизводится на `main`) |