# Общий клиент MeowWave

**REQUIRED.** Одна кодовая база Vue: UI-kit, дизайн-токены, темы, локаль, API/модели, метаданные, лайки и плейлисты, sync, логические переходы загрузок, представление playback state и ошибок. Платформенный адаптер подключается в `App.vue`; UI обращается к контрактам. Отличаются layouts, навигация, жесты, каталоги, нативный player, системное поведение и permissions.

| Контракт | Вход/выход | Windows / Android |
|---|---|---|
| AudioEngine | load/play/pause/seek/queue/snapshot, события с revision | Rust audio / Kotlin Media3 |
| FileSystem | handle файлов и read/commit/remove для managed root; typed failures | app data / app-specific + SAF |
| DownloadService | enqueue/cancel/retry/subscribe, task/progress | Rust HTTP / нативный worker |
| SecureStorage | get/set/delete scope secret | DPAPI/Credential Manager / Android Keystore |
| MediaSession | publish metadata, receive system action | SMTC через нативную реализацию / MediaSessionService |
| Notifications | show/update/dismiss по ID | toast / NotificationManager |
| NetworkStatus | reachable, metered, transport, subscribe | OS + API probe / ConnectivityManager |
| BackgroundTasks | schedule/cancel keyed job, snapshot | процесс приложения / WorkManager |
| DeviceInformation | stable app instance, platform, capabilities | OS adapter / Android adapter |
| AppLifecycle | start/resume/suspend/quit notifications | Tauri events / Activity + native service |

Shared хранит интерфейсы платформ и IPC transport, бизнес-решения находятся в прикладных FSD-слайсах. Векторы и персональное ранжирование не рассчитываются в браузерном UI. Отдельные Rust feature flags по target не требуют наличия desktop CPAL/ONNX на Android. Публичный API платформы тестируется с эталонной последовательностью команд и типизированными ошибками.

`UiModal` — общий нативный dialog-компонент Vue: `dismissible` управляет закрытием через Escape и клик по фону, `blur` — размытием фона. Все модальные окна клиента используют этот компонент. Появление — перспективный 3D-поворот, подъём и плавное проявление, закрытие — обратное затухание; учитывается prefers-reduced-motion. Миграция загрузок использует незакрываемый размытый режим до завершения и обычный закрываемый режим результата.

После закрытия модалки успешного переезда `launchConfetti` из общего UI-kit воспроизводит одноразовый полноэкранный canvas-эффект, не перехватывая ввод. При ошибке, неполной очистке или `prefers-reduced-motion: reduce` эффект не запускается.

## Граница платформенного адаптера

`App.vue` предоставляет `PlatformAdapter` через Vue DI. Нативный `native_runtime` возвращает возможности вместе с информацией о сборке. Плеер, форма входа и настройки загрузок опираются на возможности, а не на имя ОС. При неполном новом payload отсутствующие возможности считаются выключенными; совместимость со старым Windows bridge ограничена прежним набором реализованных функций.

Windows сохраняет Rust audio и SMTC, DPAPI, локальные загрузки и управляемое хранилище. SMTC пока передаёт системные команды через snapshot с идентификатором поколения. При отсутствии активного WebView автономное продолжение очереди не заявляется. В браузерном preview нет нативных действий. Для Android пока не заявлены воспроизведение, media session, SAF, фоновые задачи, нативные уведомления или защищённое хранилище. Неактивная возможность не должна выдавать успешный результат: граница сервиса возвращает `PLATFORM_FEATURE_UNAVAILABLE`, неподдерживаемый нативный vault не подтверждает сохранение, Android не создаёт серверную сессию до появления постоянного защищённого хранилища.

Дальнейшая реализация по ADR-29: Media3/MediaSessionService владеет нативным жизненным циклом и очередью, события содержат поколение; SAF хранит разрешённые URI, а не пути desktop; Keystore обеспечивает сохранение и отзыв сессии; NotificationManager идентифицирует обновляемые уведомления, WorkManager отменяет и дедуплицирует задания по ключу. Реализации и проверка на устройстве остаются отдельной работой. Текущий PR не подтверждает работоспособность Android-сборки.

## Границы нативных модулей

`auth` проверяет сессию, отзывает доступ, обновляет токены и управляет vault.
Нативные сценарии каталога, плейлистов, рекомендаций, импорта, Storage,
текстов и локальных медиа находятся в `library`. Аудиодвижок и загрузки
остаются в `audio` и `downloads`; они получают профиль через
`library::local_profile`, а не через каталог. Для открытия файла можно
удержать scoped-lease без SQLite; сама БД и миграции принадлежат
`library::profile_db`. Snapshot/pull и outbox используют общие ключи и
правила проверки проекций, не вызывая друг друга для доступа к БД.
Нативные команды, права IPC, каталог файлов и схемы SQLite не меняются.
[Правила нативного клиента](../apps/client/src-tauri/AGENTS.md).
