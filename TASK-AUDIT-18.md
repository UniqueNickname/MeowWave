# Задача 18. Завершить общие платформенные контракты без Android

Временное ТЗ для `refactor/audit-18-platform-playback-contracts`; отдельный чат. Основание: повторный аудит main `acac4225` после PR #67–80. Наблюдения статические, проверить на актуальном main и воспроизвести/измерить до исправления.

## Контекст
P2. playbackEngine.ts:15–23 использует PlatformAdapter только для части вызовов, openPlaybackAudio.ts обращается прямо к IPC. shared/platform/runtime.ts:82–118 предоставляет четыре bound services; services.ts описывает также media session, file access, notifications, background. usePlaybackController.ts:297–314 запускает опрос и останавливает playback при dispose. Это не подтверждённый Windows-баг, но граница transport/lifecycle неполная.

## Требования
Уточнить контракт PlaybackEngine/PlatformAdapter: все open/control/stop/prepare и необходимые события проходят через инъецированный transport, без обхода через глобальный IPC в controller/helpers. Не дублировать текущие source policies и разрешение каталога. Обеспечить согласованность service capabilities и bindings; для неподдерживаемых сервисов явно unavailable, без фиктивных success и ложных флагов. Разделить lifecycle presentation subscription от явного окончания профильной playback session: сохранить Windows stop при logout/profile switch/exit и существующую семантику, не останавливать трек только из-за перемонтирования presentation. Определить единый контракт owner/revision/queue ownership и события для будущего нативного режима, не переносить всю очередь в новый движок без реальной необходимости. Платформенный mock только в тестах. Не реализовывать Kotlin, Media3, Keystore, SAF, WorkManager, APK, Android UI/источники или другие платформенные features.

## Критерии приёмки
Contract tests с инъецированным fake adapter подтверждают отсутствие прямого IPC bypass у controller; unsupported capabilities возвращают стабильную ошибку; Windows open/stop/next/seek, Storage/local/discovery, repeat/radio, lyrics, профиль, remount/exit, события задачи 15 работают без регрессии. Документирован remaining Android-only owner/runtime и граница ответственности. Обновить SHARED_CLIENT/AUDIO_ENGINE, IPC registry/ACL при изменениях.

## Порядок работы
- После мержа задачи 17 и предыдущих. Актуализировать эту ветку из main, не мержить соседние task-ветки, не создавать новый PR. Реализация Android исключена из данного цикла.
- Читать AGENTS.md, docs/AGENTS.md, профильные спецификации и .agents/skills; Graphify до исследования кода, change-impact до/после. Переиспользовать существующие модули. Сохранить данные, безопасность, offline, API/IPC и поведение; изменения контракта согласовать с OpenAPI/типами/IPC ACL/тестами. Соблюдать лимит 500 строк, ru/en, общие компоненты и FSD.
- Conventional Commits, обновление канонической документации и Graphify по правилам репозитория. Проверить необходимые тесты и CI, явно указать непроверенные сценарии. Не ослаблять проверки ради зелёного CI.
- **Перед merge удалить `TASK-AUDIT-18.md` в этой ветке отдельным коммитом `chore: remove temporary audit task 18`. Проверить итоговый diff: временных TASK-AUDIT файлов нет. Не переносить файл в main, не мержить PR с одним ТЗ. Самостоятельно PR не мержить.**
