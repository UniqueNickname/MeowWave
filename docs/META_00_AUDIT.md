# META-00 — аудит каталога, загрузок и совместимости

Дата: 2026-12-09. Базовый commit c5f19974a3c373d4195593f3d324f236084fad43. Статус: аудит выполнен, добавлены тесты, выполнение CI и диагностика реального профиля не подтверждены. Graphify report использован для навигации, проверены исходники и SQL; локальной копии пользовательской БД нет.

## Фактическая реализация и пробелы

| Подсистема | Уже есть | Не хватает / следующая задача |
|---|---|---|
| Канон | 0005, 0006: works/artists/recordings/credits/names, metadata_evidence, receipts; proposals.rs: транзакционная публикация, каждый новый artist создаётся отдельно, evidence MBID/ISRC с confidence=0 | META-01/02: typed external IDs, provider cache, verified identity, provisional state, lock и обновление, без merge по имени |
| Релизы | 0026/0027/0028: release_groups, releases, release_tracks, saved_albums, followed_artists и поиск; releases.rs read endpoints, cover_ref, disc/position | META-03: идемпотентный импорт полного релиза и sync; отдельные album credits вместо вывода всех исполнителей из треков; не ломать старые IDs и ссылки |
| Источники | 0043/0045: уникальный provider/external_key; YouTube и SoundCloud, YTM использует YouTube ID; sources.rs lookup/list; proposals повторно использует запись по точному source | LIB-02/META-02: автоматическая регистрация после успешного получения, связь нескольких источников, evidence успешного resolve, descriptor без истекающих URL. Повтор по известному source не переписывает metadata |
| Поиск | FTS, нормализация; внешний последовательный поиск и lookup по точным ID, прогрессивная выдача | UI-01: metadata candidates, межпровайдерный безопасный match, artwork, альбомы/исполнители. Не удалять работающий поиск |
| Файлы | Windows downloads/windows.rs: один job, managed_audio 0020, SHA-256, duration, локальные leases; 0021 retention. resolve_source берёт первый совместимый descriptor | DL-SYNC-01: durable per-device очередь, reconcile лайков. STORAGE-06: ordered fallback; не подменять temporary playback постоянной загрузкой |
| Обложки | releases.cover_ref, клиентская спецификация media cache | ART-01: реальные fetch/cache/validation/provenance и миниатюры, очередь полноразмерных |
| Storage | нет общего data plane; существующая managed retention относится только к клиенту | STORAGE-02…08: отдельный реестр, политики, pairing, jobs и scoped reads; не размещать аудио в API Server |
| Анализ | scheduler/embedding.rs: очередь/claim/cache, harness только тестовый, реального model adapter нет; catalog embeddings API, registry и trust | ANALYSIS-02: reuse global identity, устройство + lease/fence, trust promotion. Не запускать серверный inference и не анализировать online/Android |
| Перенос | sync_snapshot.rs profile_path = UUIDv5(origin + account); текущая привязка к URL | DEPLOY-02: stable server_id, безопасная миграция существующего профиля, не просто смена URL; перенос keys и deletion journal |

## Миграции и прежний сбой воспроизведения

Сервер 0001…0045, клиент 0001…0021. Старые миграции не менять. Существующие тесты проверяют upgrades 4→latest, 6→latest на сервере, 6→latest и 10→latest на клиенте. Новые fixtures: server 44→45 сохраняет source, release membership, like и допускает новый SoundCloud; client 20→21 сохраняет managed audio registry, local link, cached like, outbox и контрольный файл. Fixtures проверяют SQL/сохранность состояния, не декодирование реального аудио.

В 343289b временное внешнее воспроизведение перестало без необходимости открывать профильную БД; добавлены stderr diagnostics для directory/connect/migration. Владелец подтвердил звук. Это не доказывает исправность локальной SQLite. .gitattributes фиксирует LF только серверных миграций; SQLx 0.9.1 документирует зависимость checksum от line endings. CRLF/LF mismatch — правдоподобная гипотеза, не установленная причина. Другие причины: повреждение SQLite, lock, доступ к каталогу. Не менять старые checksums, не выключать validation и не удалять DB. До изменения client eol policy проверить текущие реально применённые checksums и соответствие точной исторической SQL; при подтверждении drift — отдельная строго ограниченная миграция совместимости с backup, тестами LF/CRLF и отказом на неизвестный digest. При повторе получить stderr из debug executable/tauri dev и копию sync.sqlite с закрытым клиентом (с WAL/SHM если они есть), не публиковать пользовательские данные. Оригинал сохранить.

## Внешние правила (проверено 2026-12-09 по официальной документации)

- MusicBrainz [API](https://musicbrainz.org/doc/MusicBrainz_API), [rate limiting](https://musicbrainz.org/doc/MusicBrainz_API/Rate_Limiting): read lookup/search JSON, осмысленный User-Agent приложения (name/version/contact), лимит 1 req/s, throttling/backoff включая 503/429. Общая очередь на установку, bounded responses, TTL, single-flight; CI только fixtures. Не массово скачивать каталог.
- [Data License](https://musicbrainz.org/doc/About/Data_License): core CC0, supplementary CC BY-NC-SA; хранить provenance и разделять supplemental от core, учитывать атрибуцию/условия. Не переносить лицензию metadata на изображения.
- [CAA API](https://musicbrainz.org/doc/Cover_Art_Archive/API), [Cover Art](https://musicbrainz.org/doc/Cover_Art): lookup по release MBID или release-group, возможен 404, group art не обязательно точная обложка издания; ссылки/redirect на внешние хосты, лимиты и проверка изображения обязательны. Доступность изображения не является разрешением на его повторную раздачу.
- [SQLx migrate macro](https://docs.rs/sqlx/latest/sqlx/macro.migrate.html): платформенные line endings могут менять checksum. Не исправлять историческую миграцию произвольной перезаписью.

## Handoff META-01

Новый серверный модуль metadata (без вызовов из SQLite write transaction); отдельные normalized DTO и cache, provider abstraction, read-only MusicBrainz. Стабильная уникальность typed MBID на уровне entity, ISRC не unique identity. Не изменять существующую publication semantics до META-02, не создавать записи на каждый поисковый hit. Сохранить source provider enum и текущий API, добавлять поля additive с OpenAPI + generated types по необходимости. Тесты 429/503, UTF-8/aliases, timeout, stale/negative TTL, request coalescing, bounded pagination. До принятия реальной сети — проверка контакта UA и условий данных.

## Непроверенное

Реальный профиль владельца и его stderr недоступны; первопричина ошибки не установлена. CI новых fixtures должен завершиться перед отметкой VERIFIED. Реальная доступность MusicBrainz/CAA и M51, ARM64 Termux, playback, обновление релизов и модели не тестировались. Код production и миграции не изменены.