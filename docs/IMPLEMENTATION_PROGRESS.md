# Ход реализации

Ветка `feat/roadmap-continuation`. Файл — рабочая заметка для восстановления контекста между сессиями; не является спецификацией.

## Текущее состояние

- Этап 4 (каталог): добавлены карточки исполнителя и релиза, список релизов исполнителя и записи релиза в порядке дисков/номеров (миграция 0026 `release_catalog`, модуль `apps/server/src/catalog/releases.rs`, новые коды `ARTIST_NOT_FOUND`, `RELEASE_NOT_FOUND`).
- Этап 4 (личные коллекции): сохранение альбомов и подписки на исполнителей — миграция 0027 `saved_collections` (`saved_albums`, `followed_artists` + квитанции), модуль `apps/server/src/collection.rs` с эндпоинтами `GET/PUT /v1/me/albums*` и `GET/PUT /v1/me/artists*`, офлайн-виды `save_album`/`follow_artist` в `sync/push` и живой change_log; тесты `apps/server/tests/me_collections.rs`.
- Проверки: `cargo clippy -p meowwave-server --all-targets -- -D warnings` — чисто; `cargo test -p meowwave-server` — зелёные (76 тестов, включая `tests/me_collections.rs`).

## Результаты проверок

| Проверка | Результат |
|---|---|
| `cargo test -p meowwave-server` | зелёные, 2026-12-06 |
| `cargo clippy --all-targets -- -D warnings` | без предупреждений |
| JS/vitest | локально не запускается (spawn EPERM в песочнице), только CI |

## Блокирующие проблемы

- OPEN_QUESTIONS: OQ-01 (Android), OQ-02 (источники/провайдеры), OQ-03 (эмбеддинги), OQ-05 (туннель), OQ-06 (тексты/импорт) — соответствующие срезы не реализуются до решения человека.

## Следующий шаг

- Вариант `release` в поиске каталога (FTS kind `release`) — следующий мелкий срез этапа 4.
- Далее: `/v1/me/listening/recent` (таблицы 0017–0022 уже есть), `/v1/auth/password`, админ-срезы.
