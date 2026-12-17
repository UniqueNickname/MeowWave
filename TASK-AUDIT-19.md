# Задача 19. Устранить оставшийся технический долг FSD

Временное ТЗ для `refactor/audit-19-fsd-debt`; отдельный чат. Основание: повторный аудит main `acac4225` после PR #67–80. Наблюдения статические, проверить на актуальном main и воспроизвести/измерить до исправления.

## Контекст
P2. В apps/client/scripts/fsd-known-peer-edges.txt после задачи 14 остаётся семь peer-slice edges: entities/playback-queue/model/trackMenu.ts и usePlaybackQueue.ts → entities/catalog-entry; features/discover-music/ui/DiscoveryResults.vue и ExternalSearchPanel.vue → features/manage-downloads; features/recommendations/ui/RecommendationCollectionPage.vue → features/discover-music и features/manage-downloads; features/recommendations/ui/RecommendationMix.vue → features/manage-downloads. Проверить актуальный список после задач 16–18; они могут изменить зависимости.

## Требования
Устранить все оставшиеся peer-slice imports по фактическим владельцам. Изучить существующие FSD ADR, UI и доменные модели. Для связки playback-queue/catalog-entry выделить общий устойчивый domain contract только при наличии общей ответственности либо применить композицию на верхнем уровне/инъекцию; не переносить бизнес-логику в shared ради lint. Для discovery/recommendations/downloads выполнять композицию на уровне widgets/pages через slots/callbacks/typed view models, либо использовать действительно общую низкоуровневую сущность, не создавать универсальный god component. Переиспользовать CollectionTrackActions и общие компоненты, сохранять UI, действия, i18n, темы и текущие состояния. Удалить fsd-known-peer-edges.txt и механизм исключений (если список пуст; обновить проверку и тесты), не ослаблять правила FSD и не подменять реальные границы динамическими импортами/реэкспортами. Не создавать фиктивные слои, не переносить код механически без проверки responsibility. Проверить статические и динамические импорты, публичные API и runtime cycles; type-only связи должны соблюдать границы. Согласовать с единым DownloadInventory из задачи 16.

## Критерии приёмки
Ноль исключений peer-slice, check:architecture проходит без baseline; guard fixture подтверждает, что запрещённая связь реально обнаруживается. Нет новых циклов, upward/deep imports, дублирования бизнес-логики и необоснованных shared modules. Регрессии playback, discovery, recommendations, radio, download queue, album/playlist actions, navigation, theme/ru/en. Обновить FRONTEND_ARCHITECTURE и связанные правила; npm lint/typecheck/tests/e2e и соответствующие CI checks.

## Порядок работы
- После мержа задачи 18 и предыдущих. Актуализировать эту ветку из main, не мержить соседние task-ветки, не создавать новый PR. Реализация Android исключена из данного цикла.
- Читать AGENTS.md, docs/AGENTS.md, профильные спецификации и .agents/skills; Graphify до исследования кода, change-impact до/после. Переиспользовать существующие модули. Сохранить данные, безопасность, offline, API/IPC и поведение; изменения контракта согласовать с OpenAPI/типами/IPC ACL/тестами. Соблюдать лимит 500 строк, ru/en, общие компоненты и FSD.
- Conventional Commits, обновление канонической документации и Graphify по правилам репозитория. Проверить необходимые тесты и CI, явно указать непроверенные сценарии. Не ослаблять проверки ради зелёного CI.
- **Перед merge удалить `TASK-AUDIT-19.md` в этой ветке отдельным коммитом `chore: remove temporary audit task 19`. Проверить итоговый diff: временных TASK-AUDIT файлов нет. Не переносить файл в main, не мержить PR с одним ТЗ. Самостоятельно PR не мержить.**
