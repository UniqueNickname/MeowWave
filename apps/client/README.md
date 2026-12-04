# Клиент MeowWave

Общий интерфейс для Windows и Android использует Vue и TypeScript. Начальный экран позволяет выбрать язык и тему. Выбор сохраняется на устройстве.

Для разработки интерфейса используйте Node.js 24 LTS. Выполните команды из каталога `apps/client`.

```text
npm ci
npm test
npm run build
npm run dev
```

## Windows

Для нативной сборки нужны Rust, MSVC Build Tools и WebView2. Из каталога `apps/client` выполните:

```text
npm run tauri -- dev
npm run tauri -- build -- --locked
```

Вторая команда собирает EXE-установщик NSIS для текущего пользователя и MSI. Артефакты находятся в `src-tauri/target/release/bundle`. Для быстрой локальной проверки можно добавить `--debug` после `build`. [Требования Tauri](https://v2.tauri.app/start/prerequisites/) · [Установщик Windows](https://v2.tauri.app/distribute/windows-installer/)

На экране «О приложении» нативный клиент показывает платформу, архитектуру сборки и версию через IPC. В браузере отображается статус предпросмотра.

Нативный клиент имеет отдельный Cargo lockfile. Сервер по-прежнему собирается из корневого Cargo workspace без зависимостей клиента.

Для Android задан пробный минимум API 24. При создании APK его нужно подтвердить на целевом устройстве вместе с выбранным ABI. [Требования Android-клиента](../../docs/MOBILE.md)
