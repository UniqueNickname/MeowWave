# Ход реализации

Ветка `feat/roadmap-continuation`. Файл — рабочая заметка для восстановления контекста между сессиями; не является спецификацией.

## Текущее состояние

- Этап 4 (каталог): добавлены карточки исполнителя и релиза, список релизов исполнителя и записи релиза в порядке дисков/номеров (миграция 0026 `release_catalog`, модуль `apps/server/src/catalog/releases.rs`, новые коды `ARTIST_NOT_FOUND`, `RELEASE_NOT_FOUND`).
- Проверки: `cargo fmt`, `cargo clippy -p meowwave-server --all-targets` — чисто; `cargo test -p meowwave-server` — 73 теста зелёные (включая `tests/catalog_releases.rs`).

## Результаты проверок

| Проверка | Результат |
|---|---|
| `cargo test -p meowwave-server` | зелёные, 2026-12-06 |
| `cargo clippy --all-targets` | без предупреждений |
| JS/vitest | локально не запускается (spawn EPERM в песочнице), только CI |

## Блокирующие проблемы

- OPEN_QUESTIONS: OQ-01 (Android), OQ-02 (источники/провайдеры), OQ-03 (эмбеддинги), OQ-05 (туннель), OQ-06 (тексты/импорт) — соответствующие срезы не реализуются до решения человека.

## Следующий шаг

- Срез «личные альбомы и исполнители»: миграция `saved_albums`/`followed_artists` + квитанции (по образцу 0013/likes), эндпоинты `/v1/me/albums*`, `/v1/me/artists*`, снимок и change_log, тесты.
- Далее: `/v1/me/listening/recent` (таблицы 0017–0022 уже есть), вариант `release` в поиске, `/v1/auth/password`, админ-срезы.
