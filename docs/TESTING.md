# Стратегия тестирования MeowWave

| Слой | Обязательные сценарии |
|---|---|
| Unit | Канонизация, версионные признаки, qual/full/skip, объединения интервалов, score, diversity, TTL, защита файлов, переходы аудио/загрузки. |
| SQLite integration | Схема/FK/WAL, auth rate limit, инвайт race, смена роли, outbox dedup, tombstones, старый курсор, merge и rollback, restart между файловой записью и commit. |
| API contract | OpenAPI и совместимость версий, schema и fixtures JSON, матрица anonymous/user/owner/admin, изоляция персональных данных, 429/503, проверка отсутствия аудио в запросах, ответах и серверном хранилище. |
| Recommendation fixtures | Нулевая история, 100 повторов, две группы вкуса, несовместимые векторы, 0 внешних кандидатов, смещение дат, дубли релизов, радио и повтор выдачи. |
| Frontend | Vitest, Vue Test Utils, локальные fixtures, a11y, Storybook/Histoire, Playwright для формы входа, навигации и состояния UI. Проверки границ и токенов на заведомо плохих fixtures. |
| Windows runtime | Installer + WebView2, playback, native IPC, файловые ACL, медиаклавиши и output lost, restore after crash, обновление локальной БД. |
| Android instrumentation и устройства | Media3 service, lock/Doze/BT, звонок, process death, screen rotation, airplane mode, unmetered worker, SAF partial permission, app updates. Браузерные тесты не покрывают этот уровень. |
| Deployment и нагрузка | Fixture 50k записей, 1M событий, 10 аккаунтов; 5 активных клиентов, 48 ч soak, backup/restore, restart и сдвиг часового пояса, 429, TC/DNS/TLS и деградация при слабой сети. |

Хранить синтетические данные с заранее известной лицензией; интеграции по сети тестировать локальным stub и отдельно разрешённым contract smoke. При липком отказе фиксировать вход, сборку, target и request ID. Готовность проверяется по [ACCEPTANCE_CRITERIA.md](ACCEPTANCE_CRITERIA.md).

Контракт OpenAPI и актуальность типов проверяются командой `npm run check` в `packages/api-client` после `npm ci`. После правок `openapi.yaml` выполните там `npm run generate` и включите полученный `schema.d.ts` в тот же коммит.

[Workflow проверок](../.github/workflows/checks.yml) запускает тесты сервера и пробу SQLite на Windows x64, Linux x64 и Linux ARM64. На Windows он проверяет контракт, запускает тесты Vue и собирает нативный клиент Tauri.

[idle-catalog](../apps/client/tests/idle-catalog.test.ts) проверяет отсутствие поиска/проверки аудио при видимых строках артиста и альбома после ожидания; [queue-source-prefetch](../apps/client/tests/queue-source-prefetch.test.ts) проверяет отсутствие подготовки без поколения воспроизведения и сохранение порядка активной очереди. [Тесты планировщика](../apps/server/src/scheduler/tests/recommendations.rs) проверяют 05:00, границу 24 часов, отсутствие повторной публикации пустого снимка и пересборки новинок при импорте. На Windows проверить простой клиента/сервера, затем запуск альбома с несохранёнными песнями.

[Регрессия квоты метаданных](../apps/server/src/catalog/metadata_api/tests.rs): после исчерпания бюджета импорта 65 запросов к одному кешированному альбому успешны, запрос без токена отклоняется, внешний треклист запрошен один раз.

Регрессия ручных загрузок: `apps/client/tests/manual-downloads.test.ts` проверяет независимые кнопки отдельных треков discovery-альбома и каталога при незавершённой первой операции, постановку второго трека в очередь и воспроизведение другого трека без ожидания завершения загрузки. `collection-download-queue.test.ts` проверяет дедупликацию и сохранение независимого ручного намерения при отмене альбома. Команда из `apps/client` после `npm ci`: `npm test -- --run tests/manual-downloads.test.ts tests/collection-download-queue.test.ts`. Приёмка на Windows: запустить одиночное скачивание, нажать скачать у другой песни, воспроизвести уже сохранённую третью, открыть «Загрузки» и убедиться, что обе задачи приняты. Моки IPC не заменяют эту проверку на устройстве.

Ручной YouTube fallback: [проверки URL](../apps/client/tests/manual-youtube-link.test.ts), [очереди коллекций](../apps/client/tests/collection-download-queue.test.ts), [страницы загрузок](../apps/client/tests/downloads-page.test.ts) и тест `manual_video_probe_requires_exact_id_and_bounded_duration` в native-music. Из каталога клиента: `npm test -- --run tests/manual-youtube-link.test.ts tests/collection-download-queue.test.ts tests/downloads-page.test.ts`. Приёмка Windows на реальном разрешённом источнике: ошибка поиска → ввод неправильного URL → ввод ссылки → ожидание текущей задачи → сохранение исходной записи; повтор с неподходящей длительностью не должен сохранять файл. Наличие тестов не означает их успешное выполнение.

Регрессия популярных треков discovery-исполнителя и треклиста discovery-альбома: `apps/client/tests/artist-popular-likes.test.ts` проверяет восстановление сохранённых лайков и заполненное сердце, отсутствие ложных лайков, раскрытие списка до десяти треков, переход в альбом после изменения лайка, повторное открытие и отсутствие поиска аудио или повторной постановки лайка. Из `apps/client`: `npm test -- --run tests/artist-popular-likes.test.ts`. Ручная приёмка Windows: открыть исполнителя с уже лайкнутыми и нелайкнутыми треками, раскрыть список, открыть альбом, вернуться на страницу после изменения лайка в медиатеке. Результат приёмки фиксируется отдельно.

Повторная проверка персональных состояний: `catalog_metadata` читает актуальные лайки ограниченными пачками при смене ревизии медиатеки; результаты старых чтений не должны отменять локальную операцию. Проверяются каталог, плейлисты, рекомендации, очередь и плеер.

`track-likes.test.ts` проверяет восстановление состояния для снимков без лайков, изменение после ревизии медиатеки и защиту локальной операции от устаревших чтений. `artist-popular-likes.test.ts` также проверяет снятие лайка по каноническому ID и discovery-поиск. Команда из `apps/client`: `npm test -- --run tests/track-likes.test.ts tests/artist-popular-likes.test.ts`. Для ручной приёмки последовательно открыть поиск, исполнителя, альбом, плейлист, Микс дня, радио, очередь и недавние; сменить лайк в плеере и сверить те же записи после sync.

### Резервная передача managed audio в Storage

- `cargo test --locked -p meowwave-server --test admin_jobs storage_fallback`: queued job получает приоритет перед обычным claim, пропуск отсутствующей копии, старый failed job, выдача только владельцу локальной availability, запрет повторного ticket, отмена и публикация с null source_id, локальная длительность вместо каталожной и несовпадающий digest.
- `cargo test --locked -p meowwave-storage fallback`: заголовки, точный digest и длина, прерванные/лишние/повреждённые байты. `cargo test --locked -p meowwave-storage legacy_formats` проверяет пары контейнер/кодек; Windows `legacy_audio_format_migration_preserves_existing_registry_and_metadata` проверяет сохранность профиля при миграции 0062.
- На Windows: `cargo test --locked --manifest-path apps/client/src-tauri/Cargo.toml storage_fallback`: paired origin, digest, строгое декодирование старой локальной привязки и допустимый путь. На реальных устройствах: обычная загрузка, импорт файла, сохранённая старая привязка и ручное принятие иной длительности; запустить клиент и Storage serve, проверить приоритет локальной копии, completed, одинаковый SHA-256 и отсутствие аудиобайтов на Server; повторить с выключенным клиентом, прерыванием, отменой, нехваткой диска и повторным включением. Успешность CI и устройство не считаются подтверждёнными до фактического прогона.

### Локальные обложки Storage

- `cargo test --locked -p meowwave-server --test admin_jobs storage_fallback`: создание intent обложки для локальной записи, скрытая failed-задача, scope, отказ другого устройства и несовпадающего digest, completed audio остаётся completed после публикации artwork.
- `cargo test --locked -p meowwave-storage fallback`: заголовок duration=0 ограничивает размер 8 МиБ; неверный digest не публикуется. Windows `cargo test --locked --manifest-path apps/client/src-tauri/Cargo.toml storage_fallback`: допустимые растровые форматы и размер.
- Приёмка: имеющаяся на клиенте обложка, старый кеш, embedded picture (FFmpeg на PATH), уже staged sidecar на Storage; отключить внешние каталоги, убедиться в completed artwork и доступном artwork-ticket. При недоступной картинке проверить продолжение аудио, отсутствие лишних объектов и сохранность отмены владельца.

### Передача локальных текстов в Storage

- `cargo test --locked -p meowwave-storage lyrics`: размер, digest, соответствие метаданным/формату, сохранение исходного .lrc/.txt и защита неизвестных файлов.
- `cargo test --locked -p meowwave-server storage_lyrics`: проверка eligibility и метаданных upload; не передавать текст в API Server.
- Приёмка на Windows: включить MEOWWAVE_SHARED_LYRICS_ENABLED=1 на Server, отключить сетевой поиск LRCLIB на Storage, запустить Client с ранее сохранённым текстом и Storage serve. Проверить .lyrics.json и .lrc/.txt рядом с ранее сохранённым аудио, registry ready и чтение другим разрешённым клиентом. Повторить с выключенным клиентом, пропущенным кешем, изменением метаданных, отозванным устройством и повреждённым JSON. После возврата LRCLIB проверить обычный fallback.

Проверка настройки общего хранения текстов: `cargo test --locked -p meowwave-server --bin meowwave-server local_env` проверяет чтение MEOWWAVE_SHARED_LYRICS_ENABLED из .env. Windows meowwave.cmd также должен передавать её Server. При запуске с параметром 1 ожидается `Storage shared lyrics: enabled` в терминале Server; без параметра — disabled.

### Ручная загрузка VK через Crawlora
Ручной VK/Crawlora: `manual-vk-link.test.ts` проверяет одиночные ссылки; `admin-search-download.test.ts` — передачу ID и исходных метаданных через IPC без поиска; Rust-тесты проверяют приоритет прямых форматов, строгую проверку ID/CDN, ошибки доступа, валидацию ключа окружения и долговечность локальной очереди. Живой smoke test: задать `MEOWWAVE_CRAWLORA_API_KEY` в `.env` и перезапустить Windows-клиент, выбрать разрешённую к скачиванию запись, вставить ссылку, дождаться ready и проверить формат/длительность; убрать переменную, перезапустить клиент и проверить отказ при следующей задаче. Не считать тест песочницы подтверждением работы клиента.

Дополнительные UI-регрессии: `downloads-page.test.ts` (отсутствующий ключ, ручная повторная постановка задачи VK без поиска), `settings-directory.test.ts` (отсутствие отдельной настройки Crawlora и IPC ключа).

Регрессия VK: ссылки с необязательным access_key в прямом пути и параметре z проходят UI и нативную валидацию; локальная очередь сохраняет полный идентификатор, ответ Crawlora проверяется по owner/id, неверный ID, лишний сегмент или пакетный запрос отклоняются.

Диагностика Crawlora: тестируются ответы 429/503 с null или объектом data и некорректный успешный ответ. Проверка вручную: различить отказ каталога, HTTP-ошибку API и отказ CDN по стабильному коду и безопасному журналу; секреты не должны попадать в журнал.

Приёмка владельцем 15 декабря 2026 года: успешное скачивание песни через ручной VK/Crawlora на Windows подтверждено сообщением владельца перед слиянием PR #61. Формат итогового файла, повтор после удаления ключа и другие сценарии отдельно не подтверждены.

Регрессия поиска 9Lana — BALALAIKA: native-music `recording_search_can_include_a_video_beyond_the_first_ten_results` проверяет расширенную выдачу и формат официального MV; `title_first_bracketed_mv_requires_matching_credit` проверяет отрицательные случаи; `discovery-source-hints.test.ts` проверяет резервный MV-запрос после недоступного SoundCloud. Приёмка на Windows: воспроизвести запись 190000 мс, проверить наличие оригинального клипа в диагностическом логе и успешное открытие; синтетическая выдача не доказывает доступность реального источника.

Регрессия резервных публикаций: `cargo test --locked -p meowwave-native-music alternate` проверяет японские и обычные разделители, точные кредиты, низкий приоритет караоке и отказ от off vocal, каверов, иных песен и неправильной длительности; `ranking_keeps_unverified_karaoke_below_ordinary_uploads` проверяет нативный discovery-ранжировщик. На Windows проверить BALALAIKA (кандидат `VJDRVEbAy4Y`, 192000 мс против 190000 мс), затем другие треки альбома. Наличие вокала и доступность аудио требуют реального прослушивания; источник не должен автоматически сохраняться после пробы.

Регрессия предварительного онлайн-прослушивания: `cargo test --locked -p meowwave-native-music preview_ranks_review_candidates_without_relaxing_strict_matching`, на Windows `cargo test --locked --manifest-path apps/client/src-tauri/Cargo.toml trims_only_edge_silence_and_preserves_internal_pauses`, из `apps/client` — `npm test -- --run tests/discovery-source-hints.test.ts`. Ручная приёмка Windows на разрешённом источнике с неоднозначными метаданными (например, Daoko — TACTIC): воспроизведение из каталога и discovery → при недоступности первого кандидата пробуется следующий → скачивание отдельно требует подтверждения, если уверенного совпадения нет. Проверить отсутствие публикации источника/managed audio после прослушивания, отмену при переключении трека и воспроизведение без FFmpeg. Наличие тестов не подтверждает их выполнение или приёмку на устройстве.

Регрессия `performer_cover_requires_explicit_credit_channel_and_duration` и `resolves_performer_cover_from_youtube`: `cargo test --locked -p meowwave-native-music performer_cover`. На Windows повторить поиск и скачивание propose / 9Lana (234000 мс, видео `XPLkkdMFmco`), проверить `metadata_match` с `matched=true` и фактическую доступность источника. Чужой канал, конфликтующий кредит, караоке, ремикс, инструментал и другая длительность не проходят автоматический выбор. Реальное скачивание не подтверждается синтетическими тестами.

### Spotify: импорт по ссылке

Нативные тесты в `apps/client/src-tauri/src/auth/spotify.rs` проверяют нормализацию обычной и локализованной ссылки, отказ для стороннего хоста/неверного типа, разбор встроенных данных, порядок строк, пропуск подкастов и ограничение размера коллекции. [import-remote](../apps/client/tests/import-remote.test.ts) проверяет стабильные ID, перенос URI, альбома, длительности и вызов существующего preview с источником spotify. На Windows и Android вручную проверить доступный плейлист, недоступную ссылку, предупреждение о возможной неполноте и создание/возобновление обычной задачи; живой формат Spotify не является частью детерминированных тестов.
