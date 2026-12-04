# MeowWave Server

Для сборки нужны Rust и нативный C-компилятор под выбранную цель. SQLx собирает SQLite из исходников, включённых в зависимость. [SQLx SQLite](https://docs.rs/sqlx/0.9.1/sqlx/sqlite/)

## Проба SQLite

Из корня репозитория запустите пробу с отдельным файлом базы в существующем каталоге. Процесс переводит файл в WAL, создаёт временный FTS5-индекс и проверяет поиск по кириллице.

```text
cargo run --locked -p meowwave-server --bin sqlite-probe -- target/probe.sqlite
cargo test --locked --workspace
```

Для Termux выполните пробу на ARM64 с Bionic-сборкой в приватном каталоге Termux. Зафиксируйте API level/ABI, версию SQLite и результат запуска для критериев этапа 1. [Развёртывание](../../docs/DEPLOYMENT.md)

## Запуск серверного прототипа

Укажите путь к SQLite в существующем приватном каталоге через `MEOWWAVE_DB_PATH`. По умолчанию сервер слушает `127.0.0.1:8787`. Чтобы задать другой адрес и порт, используйте `MEOWWAVE_BIND`.

Пример запуска из корня репозитория в PowerShell.

```powershell
New-Item -ItemType Directory -Force .tmp | Out-Null
$env:MEOWWAVE_DB_PATH = Join-Path $PWD .tmp/server.sqlite
cargo run --locked -p meowwave-server
```

`GET /health/live` проверяет, что HTTP-процесс отвечает. `GET /health/ready` выполняет запрос к SQLite и возвращает `503`, если проверка не прошла за секунду. [Контракт API](../../docs/API.md)

Сервер применяет встроенные миграции SQLite до открытия HTTP-порта. Пустая база раннего прототипа обновляется при запуске. Для базы с данными до обновления сделайте согласованный SQLite-снимок. Если новая версия не запускается, восстановите снимок перед возвратом к предыдущему бинарнику. [Процедура обновления](../../docs/DEPLOYMENT.md)
