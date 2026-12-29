# Клиент MeowWave

Vue/TypeScript + Tauri 2. Windows — Rust/WebView2, Android — Kotlin/Media3/System WebView. Продуктовые правила: [общий клиент](../../docs/SHARED_CLIENT.md), [дизайн](../../docs/UI_GUIDELINES.md).

Из apps/client (Node.js 24 LTS):

    npm ci
    npm run dev
    npm run lint
    npm test
    npm run build
    npm run tauri -- dev

Для Windows native нужны Rust, MSVC Build Tools и WebView2. Из корня: .\meowwave.cmd build-exe или .\meowwave.cmd package (NSIS/MSI в src-tauri/target/release/bundle). Android: .\meowwave.cmd build-apk, см. [сборку и подпись](../../docs/MOBILE.md). Не собирать обе цели одновременно в одной рабочей копии.

Адрес сервера: http://127.0.0.1:8787 для локального dev, HTTPS в сети. Логин/пароль, инвайт или QR; DPAPI/Keystore защищают native session. .env используется корневым launcher; при прямом запуске передавайте параметры в окружение. Профиль хранит настройки и локальную библиотеку.

Обычный аудиопоиск выполняет Storage/Worker, не клиент. Windows ручной импорт/явная ссылка — отдельные операции. Офлайн использует готовую проверенную локальную копию. См. [загрузки](../../docs/DOWNLOADS.md) и [проверки](../../docs/TESTING.md).
