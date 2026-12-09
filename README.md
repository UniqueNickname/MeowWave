# MeowWave

MeowWave — частный музыкальный сервис. Сервер хранит каталог, аккаунты и коллекции. Windows-клиент работает с локальными аудиофайлами и синхронизирует коллекции с сервером.

## Сборка и запуск на Windows

Понадобятся Node.js 24 LTS с npm, Rust с целью `x86_64-pc-windows-msvc`, Visual Studio Build Tools с компонентами C++ и Windows SDK, а также WebView2 Runtime. В CI используется Rust 1.100.1. При первой сборке нужен доступ к реестрам Cargo и npm либо заполненный локальный кеш.

Из корня проекта в PowerShell или cmd соберите сервер и нативный клиент:

```powershell
.\meowwave.cmd build
```

Для новой локальной базы один раз создайте администратора `owner`. Команда запросит пароль из 12–128 символов и его подтверждение.

```powershell
.\meowwave.cmd bootstrap
```

Откройте два терминала в корне проекта. В первом запустите сервер, во втором — клиент:

```powershell
.\meowwave.cmd server
```

```powershell
.\meowwave.cmd client
```

В клиенте подключитесь к `http://127.0.0.1:8787` и войдите под созданным аккаунтом. База по умолчанию находится в `.tmp/local-dev.sqlite`, ключ офлайн-допуска создаётся рядом. Чтобы использовать другую базу, задайте одинаковый `MEOWWAVE_DB_PATH` перед `bootstrap` и `server`. Готовность сервера можно проверить в PowerShell:

```powershell
Invoke-RestMethod http://127.0.0.1:8787/health/ready
```

## Установщики и разработка

`build` собирает отладочные исполняемые файлы. Для сборки EXE-установщика NSIS и MSI выполните `.\meowwave.cmd package`. По умолчанию установщики появятся в `apps/client/src-tauri/target/release/bundle`.

Для горячей перезагрузки нативного интерфейса после установки npm-зависимостей запустите из корня:

```powershell
npm.cmd --prefix apps/client run tauri -- dev
```

Серверные тесты запускаются из корня, клиентские — через npm:

```powershell
cargo test --locked --workspace
npm.cmd --prefix apps/client test
```

- [Настройки сервера и первый администратор](apps/server/README.md)
- [Разработка клиента и платформенные требования](apps/client/README.md)
- [Документация проекта](docs/README.md)
- [Дорожная карта](docs/ROADMAP.md)

## Следующий этап (план)

[Каталог, метаданные, обложки и Storage](docs/CATALOG_STORAGE_PLAN.md): центральный сервер на телефоне и независимое файловое хранилище на ПК. Это утверждённая архитектура будущих срезов, а не описание уже доступной сборки.
