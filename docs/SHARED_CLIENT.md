# Общий клиент MeowWave

**REQUIRED.** Одна кодовая база Vue: UI-kit, дизайн-токены, темы, локаль, API/модели, метаданные, лайки и плейлисты, sync, логические переходы загрузок, представление playback state и ошибок. Объединение происходит в `app/providers`; UI обращается к контрактам. Отличаются layouts, навигация, жесты, каталоги, нативный player, системное поведение и permissions.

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
