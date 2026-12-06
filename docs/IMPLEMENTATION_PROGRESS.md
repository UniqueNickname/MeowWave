# Ход реализации

Ветка `feat/roadmap-continuation`. Файл — рабочая заметка для восстановления контекста между сессиями; не является спецификацией.

## Текущее состояние

- Этап 4 (каталог): добавлены карточки исполнителя и релиза, список релизов исполнителя и записи релиза в порядке дисков/номеров (миграция 0026 `release_catalog`, модуль `apps/server/src/catalog/releases.rs`, новые коды `ARTIST_NOT_FOUND`, `RELEASE_NOT_FOUND`).
- Этап 4 (личные коллекции): сохранение альбомов и подписки на исполнителей — миграция 0027 `saved_collections`, эндпоинты `GET/PUT /v1/me/albums*` и `GET/PUT /v1/me/artists*`, офлайн-виды `save_album`/`follow_artist`; тесты `tests/me_collections.rs`.
- Этап 4 (поиск): вариант `release` в `/v1/catalog/search` — миграция 0028 `release_search` пересобирает подсистему FTS (документы вида `release`, вьюхи форм/зависимостей, триггеры релизов, групп и треков, бэкфилл); карточка результата содержит полный объект релиза; тест `search_returns_release_cards_for_group_names_credits_and_aliases` в `tests/catalog_releases.rs`.
- Этап 4 (недавнее прослушивание): `GET /v1/me/listening/recent` — чтение `playback_attempts` c группировкой по сущности контекста запуска (`recent.rs`, курсор привязан к аккаунту, эпохе и ревизии истории); контексты без идентификатора (`wave`, `queue`, `radio` без id) не отдаются; тесты `tests/listening_recent.rs`. Миграция не потребовалась.
- Этап 4 (авторизация): `POST /v1/auth/password` — смена пароля с проверкой текущего (`auth/password.rs`), Argon2id, политика 12–128, статус `must_change_password` допускает маршрут и снимается, сессии сохраняются, запись `password_change` в аудит; тесты `tests/password_change.rs`. Миграция не потребовалась.
- Этап 4 (администрирование): `/v1/admin/status`, `GET/POST /v1/admin/users`, `PATCH /v1/admin/users/{id}`, `POST /v1/admin/users/{id}/password-reset`, `GET/DELETE /v1/admin/users/{id}/devices*` — модуль `auth/admin.rs`, миграция 0029 `admin_action_receipts` (идемпотентность по `Idempotency-Key`, зашифрованные ответы и курсоры по администратору, временный пароль играбелен 60 с, далее 409 `AUTH_CREDENTIALS_ALREADY_ISSUED`), новые коды `USER_NOT_FOUND`, `AUTH_LAST_ADMIN_PROTECTED`, `AUTH_CREDENTIALS_ALREADY_ISSUED`; временные креды не журналируются; тесты `tests/admin_accounts.rs`.
- Проверки: `cargo clippy -p meowwave-server --all-targets -- -D warnings` — чисто; `cargo test -p meowwave-server` — зелёные (85 тестов). Зависимость `fs2 0.4.3` (MIT / Apache-2.0) для `disk_free_bytes`; транзитивная `winapi` — MIT / Apache-2.0.

## Результаты проверок

| Проверка | Результат |
|---|---|
| `cargo test -p meowwave-server` | зелёные, 2026-12-07 |
| `cargo clippy --all-targets -- -D warnings` | без предупреждений |
| JS/vitest | локально не запускается (spawn EPERM в песочнице), только CI |

## Блокирующие проблемы

- OPEN_QUESTIONS: OQ-01 (Android), OQ-02 (источники/провайдеры), OQ-03 (эмбеддинги), OQ-05 (туннель), OQ-06 (тексты/импорт) — соответствующие срезы не реализуются до решения человека.

## Следующий шаг

- Рекомендации: `/v1/me/recommendations/*` на таблицах вкуса 0023–0024 (`docs/RECOMMENDATIONS.md`); остальной админ-объём из ADMIN.md (инвайты, jobs, бэкапы, слияние каталога, выдача аудита) — по дорожной карте.
