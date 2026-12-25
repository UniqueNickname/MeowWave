# Storage · Централизованная загрузка аудио

## Цель

Storage становится единственным механизмом загрузки аудио из внешних источников (Flacora, Monochrome, YouTube, SoundCloud и др.). Server управляет очередью заданий и приоритетами. Клиенты (Windows, Android) только воспроизводят и скачивают готовые файлы из Storage.

## Критерии приёмки

- [x] Ветка `feat/storage-centralized-downloads` от актуального `main` (4c1682ab); Conventional Commits; без merge в `main`.
- [ ] Все источники загружают аудио через Storage (Flacora, YouTube/SoundCloud, Monochrome, VK).
- [x] Server: единый контракт получения аудио, приоритеты 1–6, миграция старых значений, presence-сигнал «сейчас играет + следующий трек».
- [ ] Кеш Storage (автоочистка + лимит), постоянное хранилище, локальные копии клиента — разделены.
- [ ] HTTP Range, resume, прогрессивная передача, дедупликация одновременных запросов одного трека.
- [ ] Кроссплатформенность: Windows x64, Linux x64, Linux ARM64, Android ARM64 (Termux); без жёстких Windows-путей; обнаружение FFmpeg/yt-dlp/расширений с диагностикой; недоступность одного загрузчика не ломает Storage.
- [ ] Архитектурная возможность внешнего Download Worker (без реализации сейчас).
- [ ] Сохранены: ручное скачивание, альбомы, импорт, автозагрузка, улучшение качества (сначала новый файл, затем замена), повторный поиск, настройки, очередь, прогресс, онлайн/офлайн, синхронизация, обложки.
- [ ] Клиентские загрузчики удалены после проверки новой реализации (Monochrome и VK — клиентские fallback-загрузчики; остальные удалены).
- [ ] Тесты (~16 сценариев) и сборки Server/Storage/Windows/Android.
- [ ] README и профильная документация актуализированы.
- [ ] Отчёт: изменения, результаты тестов, ограничения, совместимость загрузчиков с платформами.

## Решения

| Вопрос | Решение |
| --- | --- |
| Что удалить у клиентов? | Monochrome и VK остаются клиентскими (Turnstile только в GUI; manual API). Flacora и прочие — удаляются с клиента, работают через Storage. Без флага STORAGE_ONLY. |
| Шкала приоритетов | `storage_jobs.priority`: 100 текущий трек / 80 предзагрузка очереди / 60 ручное скачивание / 40 импорт / 20 фоновая автозагрузка / 10 фоновое улучшение. Миграция 0159: 20→10 (upgrade), 10→20, 0→20 одним CASE. |
| Промежуточный файл | `TASK-STORAGE-DOWNLOADS.md` в корне (по конвенции `TASK-MUSIC-SOURCES-05.md`). |
| Поднятие приоритета | Новый серверный эндпоинт `POST /v1/storage/playback-presence` (список треков, позиция 0 = сейчас играет, ≤8, TTL 60с), таблица `storage_playback_presence`; в claim — сортировка CASE (now-playing → queued → остальные) поверх `priority DESC`; при подаче presence приоритет задания поднимается через `MAX(priority, …)` (100/80). |
| Архитектура | Не создавать параллельную — расширять существующую (Storage worker + native-music адаптеры). |

## Прогресс

### Этап 0 — ветка и файл

- [x] Ветка `feat/storage-centralized-downloads` от `main` (4c1682ab).
- [x] Создан этот файл.
- [x] Commit: `chore(plan): add storage downloads task tracker`.

### Этап 1 — сервер: приоритеты и presence

- [x] `PRIORITY_*` константы в `queue.rs` (100/80/60/40/20/10); claim сортирует по priority DESC и live-presence (CASE now-playing → queued → остальные).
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

### Этап 3 — Windows: Storage-only воспроизведение

- [ ] Удаление клиентских загрузчиков (кроме Monochrome/VK).
- [ ] `catalog_playback.rs`: Storage-first путь.
- [ ] Visual acceptance UI.

### Этап 4 — кеш и постоянное хранилище

- [x] Автоочистка кеша с лимитом.
- [ ] Разделение: временный кеш / постоянное хранилище / локальные копии клиента.
- [ ] Проверка и commit.

### Этап 5 — внешний Download Worker (архитектура)

- [ ] Архитектурная возможность без реализации распределённой системы.

### Этап 6 — удаление устаревших клиентских загрузчиков

- [ ] Проверка новой реализации.
- [ ] Удаление кода.

### Этап 7 — тесты и сборки

- [ ] ~16 сценариев тестов.
- [ ] Сборки Server, Storage, Windows Client, Android Client.

### Этап 8 — документация

- [ ] README, профильная документация.

### Этап 9 — финальные проверки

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