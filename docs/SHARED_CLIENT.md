# Общий клиент: границы

Vue хранит состояние представления, не секреты. shared/api и публичные FSD API — граница REST/IPC; не импортировать внутренности чужой feature/entity. Использовать DTO и стабильные коды ошибок, не копировать транспорт между экранами.

Windows: auth/vault и scoped local_profile, profile_db владеет миграциями; native playback/download owns файловые операции. Android: Media3/MediaSessionService, WorkManager, Keystore, отдельно app-specific SQLite. Оба используют один серверный каталог, scoped проекцию и outbox, прямой Storage. Не моделировать нативные успехи статическими UI-заглушками.

При добавлении IPC одновременно обновить generate_handler!, AppManifest::commands, точечное разрешение main-runtime.json, генерацию TS и тест регистрации. Route/navigation и lifecycle не должны уничтожать очередь/плеер. Отмена и смена профиля fencing поздних ответов; проверка active scope на каждом результате.

[Sync](SYNC.md), [аудио](AUDIO_ENGINE.md), [Android](MOBILE.md).
