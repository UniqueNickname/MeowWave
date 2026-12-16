# Структура репозитория MeowWave

Репозиторий содержит Rust workspace с Server, отдельным Storage и общими музыкальными адаптерами. Нативный Windows-клиент Tauri собирается отдельно и использует общий Vue frontend. Android остаётся целевой платформой этого frontend.

| Путь | Владелец и назначение |
|---|---|
| `apps/server` | `app` собирает router; `auth`, `admin`, `backups`, `storage_coordination`, `catalog`, `collection`, `preferences`, `sync`, `recommendations` и `scheduler`; API, миграции и бинарник. |
| `apps/storage` | Отдельный Rust-процесс: регистрация, heartbeat, worker пополнения, локальный реестр, проверка файлов, авторизованная HTTP-раздача. |
| `apps/client/src` | FSD, общее состояние, дизайн-система и локализация. |
| `apps/client/src-tauri` | IPC, адаптеры и сборочные манифесты. Windows-адаптер реализует нативное аудио, загрузки и worker анализа готовых файлов. Целевой Android-сервис и воркеры описаны в [MOBILE.md](MOBILE.md). |
| `packages/api-client` | Сгенерированные типы и транспорт. Типы контракта поставляются из OpenAPI, доменные модели клиента располагаются в FSD. |
| `packages/native-music` | Общие нативные аудиоадаптеры и сопоставление записей для клиента и Storage. |
| `scripts/windows-analyzer` | Сборка и тестирование пакета модели и ONNX Runtime для Windows. |
| `docs` | Спецификация, контракты, критерии, служебные отчёты. |

UI-kit размещается в `shared/ui` внутри единственного frontend. Платформенные зависимости условные по target; Cargo-пакеты не связывают сервер с Media3 или WebView. Сборка сервера не требует Node/Android SDK. Структура frontend — в [FRONTEND_ARCHITECTURE.md](FRONTEND_ARCHITECTURE.md).
