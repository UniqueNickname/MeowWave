# План реализации каталога, обложек и общего Storage

Исходный план от 9 декабря 2026 года по ADR-23…28. Состояние сверено с `2c2ead6` ветки main после PR #33 на 13 декабря 2026 года; исходные зависимости и критерии сохранены. [Общий статус](IMPLEMENTATION_PROGRESS.md) содержит ссылки на код и тесты, [дорожная карта](ROADMAP.md#ближайшие-шаги) задаёт приоритеты.

## Статус задач и оставшаяся работа

| Задачи | Что уже есть | Что осталось |
|---|---|---|
| META-00 | [Аудит](META_00_AUDIT.md) и регрессии обновления базы. | Историческую проблему локальной БД разбирать на реальном профиле при повторении. Обновление проверять на сохранённых данных. |
| META-01…03, ART-01 | MusicBrainz, Deezer discovery, консервативное сопоставление, импорт релизов, sync проекций, кеш/миниатюры, нативные изображения. | Прогон AC-22/23, живые MusicBrainz/CAA/Deezer, полный треклист с дисками и credits, миниатюры при выключенном Storage. |
| UI-01, LIB-01/02 | Единый поиск, страницы релиза и артиста, личные коллекции, outbox для внешних действий и событий, повтор поиска по проверенным локализованным вариантам. | AC-02/04/22/23 с двумя аккаунтами, потерей подтверждения и отсутствием сети. Полную внешнюю дискографию и автоматическое объединение версий считать отдельными задачами. |
| STORAGE-02…07 | Pairing, очередь, автоматическое пополнение, публикация и прямая раздача, fallback, owner UI, сверка и удаление. В 0064 автопополнение включено по умолчанию; 0071 убирает playback-only intent, 0072 добавляет forget отозванного узла. Ручные пакеты и удаление общих копий убраны из UI, API совместимости и отдельные retry/отмена сохранены. | Приёмка требований AC-24…26, включая сеть, рестарт, ошибочные файлы, нехватку диска и роль владельца. Подтвердить сценарии прямой раздачи и fallback на реальном узле. |
| STORAGE-08, DEPLOY-01/02 | Инструкции и скрипты автозапуска Windows/Termux. | Reboot, 48 ч soak на M51, доступность из внешней сети, измерения, перенос и rollback с сохранением ID/ключей/данных, AC-29. |
| DL-SYNC-01 | Долговечные intents, дедупликация готовых файлов, повтор, ограничения и настройки на Windows. | Android execution и AC-28 в связке с T-10. |
| ANALYSIS-01…04 | Серверное хранение и скоринг, допуск Windows-устройств, claim/renew/complete с fence, Windows worker после ready, сборка и установка проверяемого пакета ONNX Runtime, настройка пула 1–20, измеряемый ETA и отображение серверного ограничения. [EMBEDDINGS.md](EMBEDDINGS.md). | Приёмка пакета и реального inference, качество и ресурсный бюджет при разном параллелизме, ручная проверка UI и сквозные AC-27/28. |
| SCAN-01, META-04/05, SEARCH-NEXT | Ручные привязки файлов, проверки длительности/digest и базовые серверные операции редактирования/merge. | Инкрементальный сканер папок, акустическое доказательство и полный workflow редактора/разделения. Опциональные провайдеры по отдельному решению. |

## Последовательность

| ID | Зависимости | Реализация | Критерий завершения / тесты |
|---|---|---|---|
| META-00 | — | Аудит фактических таблиц/контрактов, текущих миграций, jobs, search, local audio; воспроизвести обновление старой SQLite базы, диагностировать прежний сбой привязок. Проверить действующие правила MusicBrainz/CAA и лицензии. | Отчёт о пробелах, upgrade fixture, тесты миграций без сброса коллекции; не блокировать временный звук. |
| META-01 | META-00 | Серверный MetadataProvider MusicBrainz, bounded HTTP, UA, 1 req/s как старт, кэш и TTL, нормализованный результат и external IDs (typed artist/recording/release-group/release), ошибки/429/Retry-After. | Mock fixtures Unicode, aliases, 429, stale cache, single-flight; без живой сети в CI. |
| META-02 | META-01 | Resolver: нормализация, confidence и hard gates TRACK_IDENTIFICATION; provisional recording, provenance, manual lock, idempotent publish, ссылки на источники. | Одна запись при exact ID; одноимённые артисты, каверы, live/remix и несовпадающая длительность не сливаются; отсутствие API не мешает звуку. AC-08/22. |
| META-03 | META-02 | Импорт групп/изданий, album artist credits, полных треклистов, disc/position, даты с точностью, компиляции; stable IDs, read API и sync. | Сингл и альбом с одной записью, двухдисковый альбом, разные издания, повторный импорт без дублей. AC-23. |
| ART-01 | META-03 | ArtworkProvider CAA, provenance, cache/ref/variants, ограниченные миниатюры на телефоне, клиентский кэш и placeholder; queue оригиналов после подключения Storage. | Дедупликация, invalid image/SSRF/oversize, fallback и offline миниатюра; CAA fixture. AC-23. |
| UI-01 | META-02, META-03, ART-01 | Единый поисковый экран в духе музыкального сервиса, инкрементальные канонические результаты и provisional, альбом/artist, обложка, duration, actions. Сохранять отмену устаревшего поиска и фильтры, не требовать выбора провайдера. | Тесты progressive results, partial failure, exact dedup, versions, повтор submit; RU/EN и темы. AC-22. |
| LIB-01 | META-03, ART-01 | Страницы альбома/исполнителя, дискография, полные треклисты, переходы, сохранение альбома, offline cached metadata. | Нескачанные песни видны, лайки/плейлисты не размножаются при разных изданиях. AC-23. |
| LIB-02 | META-02, UI-01 | Автоматическая регистрация записи и исходного дескриптора при успешном получении/воспроизведении; связать историю, likes, плейлисты, download с canonical ID; outbox. Лайк/download не требует ручной формы. | Два пользователя, повторное подтверждение, offline replay; звук не ждёт метаданные. Политика автозагрузок на личные устройства отдельно от Storage. AC-02/04/22. |
| STORAGE-02 | META-00 | Серверная модель nodes/assets/objects/jobs/policy, pairing, owner authorization, миграции, versioned switch, API и контракт. | Upgrade, role/owner deny, duplicate intent, stale heartbeat не удаляет inventory. AC-25/26. |
| STORAGE-03 | STORAGE-02 | Отдельный apps/storage Rust; конфиг корня, node identity/heartbeat, локальный реестр, безопасная запись по хешу, disk budget; тестовые разрешённые аудио/изображения. | Restart, stale node, path traversal/symlink, corrupt hash, crash reconcile; центральный сервер не содержит байты аудио. AC-26. |
| STORAGE-04 | STORAGE-03, LIB-02, ART-01 | Долговечная очередь, намерения по явной загрузке, подтверждённому импорту аудио или автозагрузке лайка по действующей настройке устройства; членство в коллекции, воспроизведение и availability не создают intent, claim/lease/fence/backoff; worker получает по стабильному descriptor, проверяет файл и публикует ready только после commit; обложки отдельно. | A ночью, ПК включается, ack lost, expired lease, disk full, дубли, disabled auto-fill. AC-24/25/26. |
| STORAGE-05 | STORAGE-04 | Админ-панель главного аккаунта: online/stale, пауза автопополнения, progress, inventory, errors, retry, disk, concurrency; audit. | Переключение при offline, сохранение после reboot, выключение не блокирует read, обычный пользователь 403. AC-25. |
| STORAGE-06 | STORAGE-03, STORAGE-04 | Авторизованная прямая раздача: scoped read tickets, HTTPS, GET/HEAD/Range/ETag, client verified download; fallback local→Storage→known source→other source→new search; обновлять доказательство успешного получения. | A/B, выключение ПК до/во время загрузки, 404/timeout, revoked ticket, wrong hash, ETag change, no audio relay. AC-06/24/26. |
| STORAGE-07 | STORAGE-06 | Дедупликация байтов, типизированные форматы и quality metadata, inventory reconciliation после restore, safe manual delete, retention boundary. | AAC/FLAC не путаются, один digest — одна копия на узел, клиентские 14 дней не удаляют общий файл, corrupt/missing ремонтируется. AC-26. |
| STORAGE-08 | STORAGE-05, STORAGE-06, STORAGE-07 | Windows autostart/service, пауза/возобновление, реальные конфиги сети и стабильный node ID при смене endpoint, runbook, резервирование. | Сквозной тест телефон+ПК+2 клиента, offline overnight, reboot, пауза и автоматическое восполнение, прямое внешнее подключение; измерить RAM/диск/скорость. AC-24…26. |
| SCAN-01 | META-02, META-03, ART-01 | Navidrome-like локальный scanner: выбранные папки, incremental read tags, embedded art, missing files, import/association; исходники read-only. | MP3/FLAC/M4A fixtures, Unicode, Various Artists, multi-disc, повтор скана, удалённый файл, отсутствие destructive изменений. |
| META-04 | META-02, STORAGE-07 | Fingerprint/digest evidence, безопасное межпровайдерное сопоставление; verified identity, merge preview/transaction/redirect. | ISRC conflict, live/studio, exact hash, cross-provider duplicate, история/лайки/плейлисты сохраняются; no false automatic merge. AC-08. |
| META-05 | META-04 | Админский редактор метаданных и релизов, ручное исправление/lock, merge/split с журналом. | Конкурентная правка, preview, rollback, subsequent enrichment не заменяет lock. |
| SEARCH-NEXT | META-02, STORAGE-06, META-04 | Проверить живую работу подключённых адаптеров. Soulseek (опционально download-only) — отдельное расширение. Hitmoz выведен из эксплуатации. | Провайдеры не плодят каноны, совместимые форматы, отказ не мешает поиску; никаких cookies/DRM bypass, непроверенные адаптеры не включать. |

## Дополнительные задачи ADR-26…28

| ID | Зависимости | Реализация | Приёмка |
|---|---|---|---|
| DEPLOY-01 | META-00 | Совместимая ARM64 Termux сборка, Windows, supervisor/boot, RAM/диск/thermal/сеть. | Реальный M51, reboot и 48 ч soak. |
| DEPLOY-02 | STORAGE-08, DEPLOY-01 | Перенос Server/Storage, IDs/keys/snapshot/inventory/objects, reconcile/rollback, стабильный client profile. | AC-29. |
| DL-SYNC-01 | LIB-02 | Durable reconcile активных лайков при local/pull/snapshot/startup, per-device ограничения и ready dedup. | AC-28. |
| ANALYSIS-01 | META-00 | Проверка модели/runtime/лицензии Windows CPU/GPU, единый manifest; Android без весов/runtime. | Измерения, APK inspection. |
| ANALYSIS-02 | META-02, ANALYSIS-01 | Claim/renew/complete, device lease/fence, global recording/model/version, trust policy, отключить серверный inference. | AC-27, race/expiry/revocation, bad vector. |
| ANALYSIS-03 | ANALYSIS-02, DL-SYNC-01 | Windows worker post-ready, startup scan готовых файлов, file lease, pause/cancel/resource budget, upload. | AC-27/28, no online inference. |
| ANALYSIS-04 | ANALYSIS-03 | UI прогресса/лимитов, retry, сквозной лайк Android → загрузка ПК → общий вектор → рекомендации. | Реальный ПК, второй пользователь переиспользует вектор. |

STORAGE-03/08 включают Termux/Windows, совместное размещение и переносимость; прежние ссылки на ПК — пример, не обязательный хост. DEPLOY-01 и ANALYSIS-01 могут идти параллельно с META-01.

## Условия закрытия

Сохранять совместимость миграций, OpenAPI и сгенерированных типов. Для каждой задачи проверять применимый контракт, миграции, сборку и автоматические сценарии из [TESTING.md](TESTING.md). Для критериев с живой сетью, reboot, двумя устройствами или переездом записывать фактический прогон и результат.

Открытые технические проверки вынесены в [OPEN_QUESTIONS.md](OPEN_QUESTIONS.md). Версия модели, допуск конкретного контента для общей раздачи, измерения телефона и выбранный HTTPS-транспорт проверяются для соответствующих сценариев. Автоматическое улучшение качества, репликация и P2P остаются вне этого плана.

## Catalog 06: writable дополнения

[Политика пополнения и диагностика](METADATA.md#catalog-06-адресное-пополнение-и-повторная-проверка). Свежие подтверждённые метаданные и происхождение сохраняются в канонической базе. Автономный статический каталог Embeat (бывшие Catalog 01–05, 07–09) выведен из эксплуатации; историю реализации можно найти в Git.
