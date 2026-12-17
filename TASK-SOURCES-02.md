# Задача 02. Сохранять происхождение конкретных аудиофайлов

Временное ТЗ для `feat/sources-02-audio-provenance`; отдельный чат. Серия Sources, основание: обсуждение управления источниками и происхождения аудио, main acac4225. Реализация Android исключена.

## Контекст
managed_audio (0020 и последующие миграции, library/local_audio/managed.rs) не хранит источник файла, commit_managed публикует DownloadObservation через outbox. verified_catalog_sources (0044) — последний пригодный источник, обновляется при playback. Server audio_assets.originating_source_id (0051), storage_source_observations (0060), storage_coordination/complete.rs и fenced client upload уже частично описывают provenance.

## Требования
- Хранить provenance на уровне конкретного asset/digest, не recording: origin provider, external key, безопасный канонический URL если подтверждён, метод получения, фактический канал доставки (direct/Storage/local import/manual), timestamp и достоверность. Формат, codec/bitrate/sample rate только измеренные, при наличии.
- При скачивании с Storage сохранять origin отдельно от downloaded_via=storage; при fallback загрузке локального файла на Storage сохранять достоверный origin, не подменять его последним playable source. Разные источники одного recording не перезаписывают provenance существующего файла. Учесть дедупликацию одного digest и повторные completion, nullable origin, смену файла, удаление/retention, redirects, offline/outbox и перенос каталога.
- Аддитивная миграция client/server при необходимости; старые записи backfill только по доказуемой привязке к asset/digest. Иначе unknown, не гадать по названию/verified_catalog_sources. Не записывать временные URL или секреты. Совместимость старых клиентов, rollback без удаления аудио.
- Переиспользовать существующие таблицы/контракты, расширить их минимально; не пересоздавать библиотеку и не скачивать её заново.

## Приёмка
Тесты direct, Storage, client fallback, ручного импорта, неизвестного origin, повторной загрузки с другого источника, dedup/replay, смены профиля, миграции старой БД и offline. Синхронизация не меняет происхождение конкретных байтов при смене последнего playable источника.

## Порядок работы
- После завершения audit PR #82–87, #89; выполнить по порядку Sources 01–09, актуализировать эту ветку из main после merge предыдущих задач. Не мержить соседние task-ветки и не создавать новый PR.
- Читать AGENTS.md, docs/AGENTS.md, профильные спецификации и .agents/skills; Graphify до исследования, change-impact до/после. Переиспользовать текущую архитектуру; сохранить offline, безопасность, данные, совместимость. Central Server не принимает/не проксирует аудио. Android runtime не реализовывать.
- Conventional Commits, каноническая документация (MUSIC_PROVIDERS, DOWNLOADS, SHARED_STORAGE и ADR/ROADMAP по фактическому impact), Graphify update по правилам, OpenAPI/generated types/IPC ACL/contract tests при изменениях, FSD, ru/en, лимит 500 строк. Тесты на локальных фикстурах без зависимости CI от внешнего сайта; реальную приёмку отметить отдельно. Не ослаблять CI, проверить Annotations.
- **Перед merge удалить `TASK-SOURCES-02.md` отдельным коммитом `chore: remove temporary sources task 02`. Не переносить ТЗ в main, не мержить PR с одним ТЗ. Самостоятельно PR не мержить.**
