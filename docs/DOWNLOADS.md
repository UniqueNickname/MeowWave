# Загрузки MeowWave

**REQUIRED.** Аудио скачивает клиент напрямую. Постоянные загрузки подходят лайкам, сохранённым альбомам и выбранным плейлистам. Активный лайк инициирует постоянную загрузку на каждом устройстве того же аккаунта; ограничения сети/диска определяют время исполнения (ADR-28). Временное получение из рекомендаций и радио не изменяет состояние коллекции.

**PROPOSED.** Задание unique active по (profile,recording,quality). Состояния queued→resolving→downloading→verifying→ready, ветви paused/waiting_wifi/retry/canceled/failed. Интерфейс показывает bytes/total, источник, стратегию хранения, повтор и отмену. Два задания Windows/одно Android по умолчанию, + один bounded prefetch с меньшим приоритетом. Android: unmetered по умолчанию для автоочереди, отдельное подтверждение затрат для ручной скачки; выбор качества и размер до старта при наличии.

Разрешить descriptor, проверить право download и HTTPS, размер, формат. Писать `.part` только внутри профиля. Условное возобновление Range + If-Range по проверенному ETag. Если ответ 200, ETag изменился или диапазон не совпал — начать заново. Проверить декодируемость, checksum провайдера если имеется, независимо посчитать SHA-256 и сравнить версию/длительность. Commit через flush, атомарное переименование внутри FS, фиксацию ready в SQLite; reconcile после сбоя удаляет незаписанные временные объекты и привязывает проверенные объекты без двойного скачивания. Отмена прекращает поток, освобождает lease и удаляет частичный файл безопасно. Backoff и ошибки согласно [MUSIC_PROVIDERS.md](MUSIC_PROVIDERS.md). При законном stream-only праве декодирование выполняется в клиенте и постоянная загрузка недоступна.

## Реализованный Windows-срез AUDIO-02

Явное действие «Скачать для офлайн»; отдельное подтверждение ранее удалено. Один активный процесс на клиенте; профиль проверяется до обращения к источнику и перед commit. Состояние и полученные байты доступны из native status; общий размер заранее неизвестен. Отмена до commit прекращает получение yt-dlp, повтор — новым ручным запуском. Частичные файлы помещаются во временную папку внутри managed-audio профиля, обычное завершение очищает её. Готовый M4A ограничен 40 МиБ, открывается Windows MediaSource и проверяется по ожидаемой длительности (±5 с), затем копируется с SHA-256, flush/sync и atomic persist. Миграция 0020 хранит asset_id, размер, digest, длительность и время; доступность публикуется через существующий outbox. При открытии проверяется SHA-256. Список загрузок (до 500) и команда offline-only playback не требуют сети при действующем локальном профиле. Ручные привязки не заменяются.

Не реализованы: персистентная очередь и восстановление заданий, Range/ETag resume, полное декодирование и акустический fingerprint, удаление потерянных .part-файлов после аварии, автоскачивание, несколько активных задач, другие форматы и платформы. Сохранение записи не подтверждает права на скачивание; повторное интерактивное подтверждение удалено по решению владельца для утверждённых источников. Реальные сетевые проверки должны выполняться на разрешённом аудио.

Очистка подтверждённо незащищённых managed M4A реализована отдельно в [STORAGE.md](STORAGE.md); действует только при регулярном подтверждении оснований сервером, без удаления ручных файлов.

## Новый путь получения (план, ADR-23/24)

Клиент предпочитает локальную копию, затем доступный проверенный объект Storage, ранее успешно использованный исходный дескриптор, другие совместимые источники и новый поиск. Не хранить истекающие URL как устойчивые идентификаторы. Сохранение успешного источника и intent общего пополнения не зависит от online Storage. Разрешение на чтение выдаёт телефон, файл идёт напрямую с ПК. При сбое — автоматический fallback; Range/ETag resume только для того же объекта. Клиентские скачивания и пополнение ПК независимы. [SHARED_STORAGE.md](SHARED_STORAGE.md).

## Синхронизация загрузок по лайкам
Local like, pull/snapshot и startup сверяют активные лайки с ready файлами; durable intent unique(profile,canonical recording,quality). Offline устройство догоняет при следующей связи. Повтор sync и redirects не создают дублей. Уже проверенный файл не скачивать снова. Android может ожидать Wi-Fi/фонового запуска; Windows — запуска приложения. При снятии лайка перепроверить прочие основания, retention BR-05; не удалять сразу. PROPOSED: явная отмена suppress до нового основания/ручного retry. Per-device availability; чужие аккаунты не получают intents. Windows после ready проверяет глобальный claim; Android/временное воспроизведение не анализируют. [EMBEDDINGS.md](EMBEDDINGS.md).

DL-SYNC-01 (частично): Windows reconcile каждые 15 секунд; активные лайки из локальной проекции (включая pending и redirects) создают intents, отменённые подавляются до исчезновения лайка, ready проверяется по хешу повторно через сутки. Автоочередь по умолчанию ограничена 5 GiB managed storage и резервом 256 MiB свободного диска; ручная загрузка сохраняет старое поведение. Pull каждые 30 секунд в открытом клиенте. UI настроек, Android и реальные тесты ещё не готовы.

**2026-12-10 — Native formats:** YouTube/YouTube Music remain anonymous-only; login-required tracks are skipped, no cookies integration. SoundCloud selects direct M4A first, then full non-preview HTTPS MP3 when available. Windows managed downloads keep their actual extension (m4a/mp3/flac/wav), migration 0030 defaults existing rows to m4a; Storage downloads use the same verified formats. No transcode or extension spoofing. Retention and quarantine restore the original extension. Hitmos/Hitmoz live HTML/search/download contract is not verified: official site publishes personal-use terms, no documented third-party API found, direct requests unavailable in the implementation environment. Do not silently enable an unverified scraper or a third-party relay. Source integration remains open; full CI/live playback pending.

Панель автозагрузок Windows читает точный учтённый объём `managed_audio` текущего профиля и текущий каталог managed-audio из локального IPC `auto_download_policy` (поля `used_bytes`, `storage_directory`). Используются десятичные GB/MB, неизменённые байтовые значения сохраняются точно. Лимит относится к автоматической очереди, учитывает все managed-файлы. Путь показывается только для чтения; смена каталога требует отдельной миграции с проверкой файлов и профиля. Ручные загрузки не ограничиваются этой политикой.

При чтении настроек создаётся пустой managed-audio каталог текущего профиля, даже если ещё нет загрузок. Если создание невозможно, `storage_directory_available=false` сообщает об ошибке, не скрывая настройки. Путь остаётся выделяемым для копирования.

Ручные запросы внешних треков получают приоритет публикации, background использует обновление авторизации и проверяет очередь каждые 3 секунды. IPC download_queue показывает сохранённые ожидания регистрации/загрузки и ошибки повторов. Миграция 0033 хранит локальный выбранный корень в SQLite профиля; фактический каталог — <root>/MeowWave/<profile-id>/managed-audio. При непустой текущей или целевой папке изменение запрещено, файлы не перемещаются и не удаляются. Проверка свободного пространства использует диск управляемого аудио. Серверное хранилище не затрагивается.

Миграция 0034 сохраняет длительность точного provider/external_key отдельно от неизменяемого payload публикации. При отсутствии длительности в каталоге проверка использует это наблюдение, но не заменяет известную каталожную длительность; расхождения по-прежнему отклоняются. Новый локальный путь — <root>/<profile-id>; пустой старый каталог автоматически переключается на новый формат, непустой остаётся без изменений. Кнопки сохранения показываются только при изменениях, пустой базовый путь возвращает стандартный, результат сохранения выводится toast.


## Читаемая структура локальной медиатеки (Windows)

Новые постоянные загрузки хранятся внутри уже выбранного каталога профиля как `Исполнитель/Год - Альбом/Диск-Номер - Название.ext`. Год и номер опускаются, если неизвестны. Используется точная связь с релизом из локальной проекции каталога; при отсутствии — музыкальные теги проверенного аудиофайла, затем известный исполнитель записи. При отсутствии сведений используются `Unknown artist` / `Unknown album`, без выдуманного года или альбома. Имена сохраняют Unicode; запрещённые в Windows символы, зарезервированные имена и слишком длинные компоненты обрабатываются отдельно. При конфликте пути добавляется идентификатор, существующие файлы не перезаписываются.

Изменение схемы 0035 сбрасывает только реестр прежних загрузок и требует непустой относительный путь в managed_audio. UUID, SHA-256, формат и идентичность записи сохраняются для новых загрузок. Старые UUID-файлы не поддерживаются и не перемещаются: на стадии разработки их удаляют вручную и скачивают заново. Остальная локальная база сохраняется. Общий Storage и серверные API не меняются. Очистка и восстановление quarantine используют зарегистрированный путь, а tombstones остаются в корне профиля. Обложка `cover.webp` сохраняется при наличии ответа существующего API релиза/записи; её отсутствие не отменяет загрузку. Уже существующая обложка не перезаписывается, папки и изображения при очистке аудио не удаляются, чтобы не трогать пользовательские файлы. Windows CI и реальная загрузка требуют проверки.


### Local artwork files (Windows)

The selected managed music root and existing audio paths are unchanged. Album
covers and artist portraits are optional raster sidecars: `cover.jpg`,
`cover.png` or `cover.webp` next to tracks, and `artist.jpg`, `artist.png`
or `artist.webp` in the artist directory. The extension reflects the actual
format. In old shared `Unknown artist` / `Unknown album` directories, a
stable identity suffix prevents mixing unrelated images. Sidecars are never
overwritten automatically and the audio download remains valid if an image
is unavailable.

Discovery and catalog thumbnails use a separate profile-local
`artwork-cache` directory next to `sync.sqlite`. It keeps at most 256
raster files of at most 512 KiB each, evicting older cache entries without
touching managed library sidecars. Reads prefer registered local sidecars,
then the disk cache, then the provider. The frontend download inventory
backfills missing images for existing registered downloads (including older
metadata recovered by exact source ID). No audio is downloaded again.
Legacy SQLite image payloads are migrated on use; new clients transmit
identifiers and trusted artwork URLs instead of base64 image payloads.
Canonical catalog artist images require a provider portrait URL; no image
is fabricated when one is unavailable.

Очередь клиента: ошибка повторной попытки не отображается активным спиннером; пользователь может сбросить ожидание кнопкой повторной загрузки, автоматические ошибки сохраняются в локальной БД. Для готовой копии Storage при отсутствии длительности в каталоге используется длительность проверенного asset из read-ticket; проверка SHA-256 и декодирования сохранена. При недоступности источника/Storage нативные логи показывают этап сбоя без токенов.

Диагностика поиска: foreground ожидает освобождения native worker в пределах таймаута; фоновые direct probes остаются неблокирующими. Терминал клиента показывает провайдер, этап поиска/проверки/открытия, число кандидатов и совпадений метаданных. yt-dlp stderr ограничен и классифицируется без вывода подписанных URL или токенов. Проверки идентичности и форматов сохранены.

Сопоставление discovery учитывает технические суффиксы клипов, Topic/VEVO, пунктуацию и отдельные теги artist/track от yt-dlp. Допуск длительности остаётся 5 секунд, версии live/remix/cover не удаляются. YouTube Music: до трёх неполных результатов уточняются отдельным извлечением метаданных. Hitmos: отклонённое перенаправление логирует только host, scheme, hops и результат allowlist, без полного URL. Неизвестные адреса по-прежнему запрещены.
