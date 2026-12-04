# Технологический стек MeowWave

**PROPOSED.** Rust, Tokio и Axum дают единый серверный бинарник и ограничиваемую асинхронную работу. SQLx с SQLite выбран за миграции, bind-параметры и контроль SQL. FTS5 проверить в фактической сборке; WAL и online backup проверять на каждом целевом окружении. Termux требует Android/Bionic-бинарник, отдельной проверки NDK/API level и сборки SQLite; Linux ARM64 на glibc или musl — отдельный артефакт. Нативные зависимости требуют проверки линковки на каждой цели.

Клиент: Tauri 2, Vue 3, TypeScript, Vite, Pinia. Windows использует WebView2, Android — системный WebView. Версии движков и поддержка CSS отличаются. Media3/MediaSessionService владеют фоновым воспроизведением; JS-таймеры, HTML audio, service workers и открытая Activity не дают требуемых гарантий. Kotlin-адаптер обрабатывает media session, audio focus, SAF, Android Keystore и фоновые задания. Windows проверяет CPAL/Symphonia или rodio и интеграцию системных медиаклавиш. Предпочтение зависит от прототипа gapless и устойчивости вывода на Windows.

**PROPOSED.** Vue I18n, Vitest, Vue Test Utils, Playwright и Steiger. Steiger проверяется на фактическом workspace и алиасах; ограничения импортов продублировать ESLint для путей, не охваченных проверкой. Платформенные smoke-тесты требуются отдельно. ONNX Runtime — кандидат для необязательного клиентского анализа без GPU; модель, лицензия и производительность оцениваются отдельно.

Источники: [Tauri Mobile Plugin](https://v2.tauri.app/develop/plugins/develop-mobile/), [Tauri Testing](https://v2.tauri.app/develop/tests/), [Tauri APK](https://v2.tauri.app/distribute/google-play/), [Media3](https://developer.android.com/media/media3/session/background-playback), [Steiger](https://github.com/feature-sliced/steiger).
