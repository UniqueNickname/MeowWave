# MeowWave Server

Для сборки нужны Rust и нативный C-компилятор под выбранную цель. SQLx собирает SQLite из исходников, включённых в зависимость. [SQLx SQLite](https://docs.rs/sqlx/0.9.1/sqlx/sqlite/)

## Проба SQLite

Из корня репозитория запустите пробу с отдельным файлом базы в существующем каталоге. Процесс переводит файл в WAL, создаёт временный FTS5-индекс и проверяет поиск по кириллице.

```text
cargo run --locked -p meowwave-server --bin sqlite-probe -- target/probe.sqlite
cargo test --locked --workspace
```

Для Termux выполните пробу на ARM64 с Bionic-сборкой в приватном каталоге Termux. Зафиксируйте API level/ABI, версию SQLite и результат запуска для критериев этапа 1. [Развёртывание](../../docs/DEPLOYMENT.md)
