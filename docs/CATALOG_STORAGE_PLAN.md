# План реализации каталога, обложек и общего Storage

Дата: 2026-12-09. Статус: TODO, не отчёт о реализации. Основание: ADR-23…25, METADATA, ARTWORK, SHARED_STORAGE. Сохранять существующую архитектуру Rust/SQLite, Vue FSD, Windows/Android, ru/en. Каждый срез отдельным коммитом, законченный интерфейс, миграции только вперёд, OpenAPI и generated types при изменении API, тесты и прогресс/traceability. Не менять код других подсистем без необходимости. Перед исходниками Graphify; после изменений кода обновить graphify. Не считать успешным CI, который ещё идёт. Не вводить неподтверждённые фичи как обязательные. Все ID ниже — новые задачи этого backlog; STORAGE-01 уже реализован для клиента.

## Статус META-00

Аудит и новые upgrade fixtures добавлены: [META_00_AUDIT.md](META_00_AUDIT.md). Проверки CI и диагностика реального профиля ещё открыты. META-01 может использовать выводы аудита; не считать непроверенные тесты пройденными.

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
| STORAGE-04 | STORAGE-03, LIB-02, ART-01 | Долговечная очередь, автоматический source-success intent, batch «всё недостающее», claim/lease/fence/backoff; worker получает по стабильному descriptor, проверяет файл и публикует ready только после commit; обложки отдельно. | A ночью, ПК включается, ack lost, expired lease, disk full, дубли, disabled auto-fill. AC-24/25/26. |
| STORAGE-05 | STORAGE-04 | Админ-панель главного аккаунта: online/stale, auto-fill switch, manual batch, progress, inventory, errors, retry, disk, concurrency; audit. | Переключение при offline, сохранение после reboot, выключение не блокирует read, обычный пользователь 403. AC-25. |
| STORAGE-06 | STORAGE-03, STORAGE-04 | Авторизованная прямая раздача: scoped read tickets, HTTPS, GET/HEAD/Range/ETag, client verified download; fallback local→Storage→known source→other source→new search; обновлять доказательство успешного получения. | A/B, выключение ПК до/во время загрузки, 404/timeout, revoked ticket, wrong hash, ETag change, no audio relay. AC-06/24/26. |
| STORAGE-07 | STORAGE-06 | Дедупликация байтов, типизированные форматы и quality metadata, inventory reconciliation после restore, safe manual delete, retention boundary. | AAC/FLAC не путаются, один digest — одна копия на узел, клиентские 14 дней не удаляют общий файл, corrupt/missing ремонтируется. AC-26. |
| STORAGE-08 | STORAGE-05, STORAGE-06, STORAGE-07 | Windows autostart/service, пауза/возобновление, реальные конфиги сети и стабильный node ID при смене endpoint, runbook, резервирование. | Сквозной тест телефон+ПК+2 клиента, offline overnight, reboot, переключатель и ручной batch, прямое внешнее подключение; измерить RAM/диск/скорость. AC-24…26. |
| SCAN-01 | META-02, META-03, ART-01 | Navidrome-like локальный scanner: выбранные папки, incremental read tags, embedded art, missing files, import/association; исходники read-only. | MP3/FLAC/M4A fixtures, Unicode, Various Artists, multi-disc, повтор скана, удалённый файл, отсутствие destructive изменений. |
| META-04 | META-02, STORAGE-07 | Fingerprint/digest evidence, безопасное межпровайдерное сопоставление; verified identity, merge preview/transaction/redirect. | ISRC conflict, live/studio, exact hash, cross-provider duplicate, история/лайки/плейлисты сохраняются; no false automatic merge. AC-08. |
| META-05 | META-04 | Админский редактор метаданных и релизов, ручное исправление/lock, merge/split с журналом. | Конкурентная правка, preview, rollback, subsequent enrichment не заменяет lock. |
| SEARCH-NEXT | META-02, STORAGE-06, META-04 | Оставшиеся Hitmoz/Hitmos FM, Soulseek (опционально download-only) как адаптеры существующей модели. Проверить доступность и условия конкретных API. | Провайдеры не плодят каноны, совместимые форматы, отказ не мешает поиску; никаких cookies/DRM bypass, непроверенные адаптеры не включать. |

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

## Открытые технические решения

Не блокируют META-00/01: конкретная версия lofty/Chromaprint, размеры и квота миниатюр, точное размещение Termux и ограничения фоновой работы телефона, транспорт доступа к ПК (не закреплять Cloudflare Quick Tunnel как единственный), начальный формат и лимиты общего файла, наличие progressive playback в WinRT/Android. Проверить действующие условия передачи аудио/обложек; допуск личного получения не означает право общей раздачи. PROPOSED: auto-fill по умолчанию выключен; ручной batch действует отдельно; максимум параллельных jobs и лимит диска настраиваемые. Автоматическая замена AAC на lossless — отдельное решение после fingerprint и проверки качества; не реализовывать без согласования. Мультиузловая репликация, P2P, публичный доступ и Telegram вне текущего плана.

## Общая definition of done

В каждом срезе: зафиксировать изменение статуса в IMPLEMENTATION_PROGRESS, профильной спецификации и TRACEABILITY; тестировать backwards-compatible миграцию/контракт, Rust fmt/clippy/tests, TS/ESLint/stylelint/tests, file-length. Не считать fixture доказательством живого API или Windows playback. Перед завершением STORAGE-08 нужны реальные проверки на выбранном телефоне и ПК, без обязательной покупки домена. Отдельные проверки Android при реализации платформы. Не сбрасывать локальные БД ради миграции.

### Первый серверный срез в проверке

META-01: адаптер/кэш и HTTP search; META-02: conservative match library, без небезопасного auto merge; META-03: import издания по MBID с ordered credits, track metadata и recording sync; ART-01: server thumbnail cache. Полные задачи остаются открыты до интеграции resolver/релизов/изображений с клиентом, проверки миграций и CI. UI-01/LIB-01/LIB-02 продолжают автоматизацию; не объявлять первый блок полностью завершённым по факту появления модулей.

### Повторная проверка первого блока

META-00: серверные upgrade fixtures и клиентские Rust tests прошли на CI 48291176966; отдельный rustfmt failure устранён. META-02: автоматическая очередь кандидатов после публикации источника; результаты review не изменяют канон без identity. META-03: album credits, полный импорт и recording sync; offline release projection ещё LIB-01. ART-01: native client cache, ETag, placeholder; оригиналы только после Storage. Проверка CI нового кода ещё не завершена; не закрывать весь блок без проверки. UI-01/LIB-02 остаются отдельными задачами.

META-03: добавлена opt-in секция `include_releases` для snapshot/pull с ReleaseProjection и позициями треков, версионированным курсором, совместимостью старых клиентов; клиентское применение секции в LIB-01. ART-01: клиентский cache/placeholder реализованы, полноразмерное хранение после Storage. Не считать проверки успешными до CI.


### Блок 2: клиентский каталог и синхронизация

- UI-01: инкрементальные canonical/source candidates, отдельные MusicBrainz metadata candidates с фильтрами recording/artist/release, импорт релиза по MBID, точный source lookup без слияния по названию; клиентские миниатюры и placeholder. MusicBrainz artist/release search возвращает записи и связанные кредиты/релизы, а не полную внешнюю дискографию.
- LIB-01: online/offline release projections, треклист с disc/position/number, локальная дискография, save_album на уровне release group через outbox и личную медиатеку.
- LIB-02: source observation, durable like/download/playlist intents, provisional listening journal до canonical ID, повтор операций по стабильному ID, защита retention при ожидающих личных изменениях.
- DL-SYNC-01: Windows durable per-device reconcile, сохранение готовых файлов без повторной загрузки, настройки enabled/budget/reserve; временная нехватка места не трактуется как отмена. Android runtime и сквозной AC-28 остаются за этапом 5 и T-10; OQ-01 закрыт ADR-29, разработка Android разблокирована; claim/analysis — отдельный блок.
- CI 48315390779 прошёл для ef37d34. Для последующих изменений требуется новый полный CI и реальная проверка MusicBrainz/Windows playback/двух устройств. Не считать эти проверки выполненными по fixture.

### Блок 3: worker, публикация, сверка и эксплуатация (текущий статус)

- STORAGE-02: pairing, node credentials/generation, owner-only политика, миграции 0051–0056, claim/renew/fail/describe/complete/inventory, scoped audio/artwork tickets; OpenAPI и generated types.
- STORAGE-03/04: отдельный Storage, защищённый root и стабильный node ID, автоматический worker (одна задача за цикл) по устойчивым дескрипторам центрального каталога через общие нативные адаптеры. Проверка SHA-256, формата, длительности (ffprobe), декодирование изображений, disk budget/reserve, атомарная запись; completion receipt с fence, повтор ACK, manual batch, retry. Неизвестные права не означают разрешение на общее хранение.
- STORAGE-05: owner UI RU/EN с состоянием узлов, диском, политикой, очередью, pairing и инвентарём (ready/pending/missing/corrupt). Для retry после ошибки источника используется существующая кнопка.
- STORAGE-06: прямые GET/HEAD/Range, проверка ticket и текущего отзыва, SHA-256/ETag/size; Windows fallback local → Storage → до 8 известных совместимых дескрипторов, повторное наблюдение успешного источника; полноразмерная обложка загружается при открытии альбома с fallback на кэш/миниатюру. Android audio runtime остаётся в этапе 5.
- STORAGE-07: сверка известных digest по страницам, CAS по observed_at, восстановление lost/missing/corrupt, карантин вместо перезаписи повреждённого объекта; отдельная политика retention, SHA-256 не служит доказательством идентичности разных записей.
- STORAGE-08: scripts/storage/install-windows.ps1 (Task Scheduler, при входе пользователя) и install-termux.sh (Termux:Boot), конфиг путей и узлов, инструкции [DEPLOYMENT.md](DEPLOYMENT.md).

**Не закрыто:** автоматический поиск и подтверждение идентичности ранее неизвестного источника; более широкий поиск по версии после исчерпания известных источников; сквозные проверки реального телефона, ПК, двух клиентов, переезда, внешней сети, reboot, производительности. Один последовательный worker не обещает параллельность выше 1. Реальные AC-24…26 не считаются пройденными по fixture. Полный CI текущей версии ещё не подтверждён; Graphify AST rebuild требуется в рабочем checkout.

STORAGE-07: owner-only удаление физической копии добавлено (0057_storage_deletions). UI показывает до 50 крупнейших готовых/повреждённых объектов, количество связей и подтверждение полным SHA-256. Сервер сверяет размер и число ссылок, запрещает действие при активной задаче на узле или связанной записи/релизе, пишет audit и idempotency receipt, сразу блокирует чтение и publication на узле до завершения удаления. Узел получает намерение по credential, ждёт освобождения всех read slots, удаляет только зарегистрированный регулярный файл внутри управляемого корня, ACK повторяемый; stale inventory не восстанавливает ready. После ACK физические связи удаляются, audio/artwork assets, запись, коллекции и история остаются; ручной batch может снова получить допустимую копию. При недоступном узле операция остаётся pending, при утрате локального реестра неизвестный файл не удаляется. Тесты: ссылка/lease conflict, revoke read, ACK replay, metadata preservation, отказ от незарегистрированного пути. CI базового коммита 7b01162 (48368602345) прошёл; новый CI не подтверждён.

STORAGE-04/06: automatic acquisition from stable provider IDs through the shared native adapters; no per-track manifest or separate resolver. Owner policy controls scheduling, an operator-declared permission basis covers only authorized media, and exact source/duration observations prioritize verified client downloads. Unknown sources are not silently attached. Live provider and device acceptance remain open.

STORAGE-04 (автоматическое пополнение): прежние sources.json и source-catalog.json удалены из runtime без режима совместимости. `packages/native-music` содержит общие адаптеры клиента и Storage. Новый успешный native download атомарно записывает availability в outbox вместе с точным provider/external_key и проверенной длительностью; Server (0060) сохраняет наблюдение отдельно от канонических метаданных, ставит/приоритизирует resolve, не дублирует активную задачу или готовый объект. Storage получает дескрипторы по node lease, скачивает независимо от клиента, проверяет ffprobe, SHA-256, диск, продлевает heartbeat/lease и публикует completion. Обложки разрешаются по MusicBrainz release/release-group MBID. Однократная декларация оператора о разрешённом объёме библиотеки обязательна; она не превращает доступность источника в право распространения. Реальные тесты провайдеров, Termux и Windows CI ещё требуют подтверждения. Graphify rebuild в рабочем checkout.
