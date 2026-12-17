# Задача 09. Подготовить получение аудио через Storage для платформозависимых источников

Временное ТЗ для `feat/sources-09-storage-remote-acquisition`; отдельный чат. Серия Sources, основание: обсуждение управления источниками и происхождения аудио, main acac4225. Реализация Android исключена.

## Контекст
SHARED_STORAGE.md, storage_coordination, Storage worker, существующие durable jobs/lease/fence/tickets и client fallback. Central Server не принимает аудио. Не реализовывать Android runtime. Задача не зависит от go/no-go SpotiDownloader.

## Требования
- Проверить и переиспользовать текущий механизм заказа пополнения Storage; если нужен новый клиентский запрос, минимально расширить существующий контракт для canonical recording и разрешённого download capability. Никаких произвольных URL, команд или пользовательских путей. Проверять auth, entitlement, владельца, quotas, device/platform, availability.
- Дедуплицировать активные задачи и готовые assets; переиспользовать lease/fence, retries, cancellation, storage heartbeat и клиентские availability/outbox. Выбирать совместимый узел; offline/unsupported/disabled отражать явно, не запускать браузер на Server. Если ПК выключен, состояние ожидает доступного узла или допускает существующий fallback; не обещать мгновенную загрузку.
- После получения и проверок публиковать ready по существующему контракту; клиент читает байты напрямую с Storage по scoped ticket, сохраняет origin и downloaded_via. Не создавать новый аудиопрокси. Сохранить существующие download/playback приоритеты, retention и безопасность. Windows — первый клиент для проверки; будущему Android достаточно общего контракта.
- Проверить необходимость и границы отдельного on-demand заказа: если существующий механизм уже удовлетворяет критериям, ограничиться переиспользованием и документацией. Не расширять область до полноценной реализации Android.

## Приёмка
Контрактные и интеграционные тесты с mock допустимым provider: запрос, dedup, offline/reconnect, отсутствующая capability, отмена, stale lease, auth, сохранение provenance, direct Storage delivery и отсутствие аудио на Server. Проверить регрессии прежней очереди и итоговые CI/Annotations, документацию и Graphify всей серии.

## Порядок работы
- После завершения audit PR #82–87, #89; выполнить по порядку Sources 01–09, актуализировать эту ветку из main после merge предыдущих задач. Не мержить соседние task-ветки и не создавать новый PR.
- Читать AGENTS.md, docs/AGENTS.md, профильные спецификации и .agents/skills; Graphify до исследования, change-impact до/после. Переиспользовать текущую архитектуру; сохранить offline, безопасность, данные, совместимость. Central Server не принимает/не проксирует аудио. Android runtime не реализовывать.
- Conventional Commits, каноническая документация (MUSIC_PROVIDERS, DOWNLOADS, SHARED_STORAGE и ADR/ROADMAP по фактическому impact), Graphify update по правилам, OpenAPI/generated types/IPC ACL/contract tests при изменениях, FSD, ru/en, лимит 500 строк. Тесты на локальных фикстурах без зависимости CI от внешнего сайта; реальную приёмку отметить отдельно. Не ослаблять CI, проверить Annotations.
- **Перед merge удалить `TASK-SOURCES-09.md` отдельным коммитом `chore: remove temporary sources task 09`. Не переносить ТЗ в main, не мержить PR с одним ТЗ. Самостоятельно PR не мержить.**
