# Ход реализации

Ветка `feat/roadmap-continuation`. Файл — рабочая заметка для восстановления контекста между сессиями; не является спецификацией.

## Текущее состояние

- Этап 4 (каталог): добавлены карточки исполнителя и релиза, список релизов исполнителя и записи релиза в порядке дисков/номеров (миграция 0026 `release_catalog`, модуль `apps/server/src/catalog/releases.rs`, новые коды `ARTIST_NOT_FOUND`, `RELEASE_NOT_FOUND`).
- Этап 4 (личные коллекции): сохранение альбомов и подписки на исполнителей — миграция 0027 `saved_collections`, эндпоинты `GET/PUT /v1/me/albums*` и `GET/PUT /v1/me/artists*`, офлайн-виды `save_album`/`follow_artist`; тесты `tests/me_collections.rs`.
- Этап 4 (поиск): вариант `release` в `/v1/catalog/search` — миграция 0028 `release_search` пересобирает подсистему FTS (документы вида `release`, вьюхи форм/зависимостей, триггеры релизов, групп и треков, бэкфилл); карточка результата содержит полный объект релиза; тест `search_returns_release_cards_for_group_names_credits_and_aliases` в `tests/catalog_releases.rs`.
- Этап 4 (недавнее прослушивание): `GET /v1/me/listening/recent` — чтение `playback_attempts` c группировкой по сущности контекста запуска (`recent.rs`, курсор привязан к аккаунту, эпохе и ревизии истории); контексты без идентификатора (`wave`, `queue`, `radio` без id) не отдаются; тесты `tests/listening_recent.rs`. Миграция не потребовалась.
- Этап 4 (авторизация): `POST /v1/auth/password` — смена пароля с проверкой текущего (`auth/password.rs`), Argon2id, политика 12–128, статус `must_change_password` допускает маршрут и снимается, сессии сохраняются, запись `password_change` в аудит; тесты `tests/password_change.rs`. Миграция не потребовалась.
- Этап 4 (администрирование): `/v1/admin/status`, `GET/POST /v1/admin/users`, `PATCH /v1/admin/users/{id}`, `POST /v1/admin/users/{id}/password-reset`, `GET/DELETE /v1/admin/users/{id}/devices*` — модуль `auth/admin.rs`, миграция 0029 `admin_action_receipts` (идемпотентность по `Idempotency-Key`, зашифрованные ответы и курсоры по администратору, временный пароль играбелен 60 с, далее 409 `AUTH_CREDENTIALS_ALREADY_ISSUED`), новые коды `USER_NOT_FOUND`, `AUTH_LAST_ADMIN_PROTECTED`, `AUTH_CREDENTIALS_ALREADY_ISSUED`; временные креды не журналируются; тесты `tests/admin_accounts.rs`.
- Этап 9 (рекомендации): `/v1/me/recommendations/collections*`, `/v1/me/recommendations/radios`, `POST /v1/me/recommendations/streams*` — модуль `apps/server/src/recommendations.rs` и `recommendations/pipeline.rs`, миграция 0030 `recommendation_snapshots` (`recommendation_templates` с шаблонами `decade_2010s`/`decade_2020s`, `recommendation_runs`/`recommendation_run_items`, `radio_stations`/`radio_station_items`, `recommendation_streams`/`recommendation_stream_batches`/`recommendation_stream_receipts`). Снимки публикуются лениво по детерминированным слотам (день — граница 05:00 UTC, неделя — понедельник), ID снимка — UUIDv5 от владельца, вида, слота и шаблона. Дневный микс смешивает знакомые и свежие источники 3:2 с релаксацией квот при нехватке пула (state partial/stale), недельная подборка берёт одну ведущую запись релиза окна, тематические шаблоны пропускаются при кандидатах ниже минимума. Волна и радио: батчи 8/10, `issued` исключает повторы сессии, `expected_revision` даёт 409 `SYNC_CONFLICT`, повтор по `Idempotency-Key` возвращает сохранённый батч (409 `IDEMPOTENCY_MISMATCH` при другом теле), семя радио открывает карусель и переиспользует станцию. Новые коды `RECOMMENDATION_NOT_FOUND`, `RECOMMENDATION_STREAM_NOT_FOUND`; курсоры зашиты по контексту пользователя. Источники только серверные (лайки, прослушивание, сохранённые альбомы, подписки, новинки групп); теги и эмбеддинги — после OQ-02/OQ-03. Тесты `tests/recommendations.rs`.
- Проверки: `cargo clippy -p meowwave-server --all-targets -- -D warnings` — чисто; `cargo test -p meowwave-server` — зелёные (90 тестов). Зависимость `fs2 0.4.3` (MIT / Apache-2.0) для `disk_free_bytes`; транзитивная `winapi` — MIT / Apache-2.0. UUIDv5 добавлен в features `uuid` — тянет `sha1_smol` (BSD-3-Clause, допустимо).

## Результаты проверок

| Проверка | Результат |
|---|---|
| `cargo test -p meowwave-server` | зелёные, 2026-12-07 |
| `cargo clippy --all-targets -- -D warnings` | без предупреждений |
| JS/vitest | локально не запускается (spawn EPERM в песочнице), только CI |

## Блокирующие проблемы

- OPEN_QUESTIONS: OQ-01 (Android), OQ-02 (источники/провайдеры), OQ-03 (эмбеддинги), OQ-05 (туннель), OQ-06 (тексты/импорт) — соответствующие срезы не реализуются до решения человека.

## Следующий шаг

- Этап 9 продолжение: фоновая публикация снимков через очередь `jobs` (сейчас снимки создаются лениво при чтении) и учёт истории выдач для диверсификации между днями — после решения OQ-02/OQ-03 либо как отдельный срез планировщика (Этап 7, `SCHEDULER.md`). Остальной админ-объём из ADMIN.md (jobs, бэкапы, слияние каталога, выдача аудита) — по дорожной карте.
