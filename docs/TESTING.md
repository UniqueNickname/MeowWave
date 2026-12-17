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

Регрессия локальной автоочистки: [UI](../apps/client/tests/auto-download-settings.test.ts) проверяет независимый переключатель, сохранение и повторное открытие, [нативная политика](../apps/client/src-tauri/src/library/local_audio/auto_download/policy.rs) — default, изоляцию device_id, сохранение после повторного открытия SQLite и сброс наблюдений без удаления реестра. Windows-приёмка: выключить автоочистку, перезапустить клиент, проверить отсутствие новых удалений при наступлении срока, включить и убедиться, что срок отсчитывается заново; проверить ручное удаление отдельно. Результат проверки на устройстве фиксируется отдельно.

Регрессия тем: [theme-palettes.test.mjs](../apps/client/tests/theme-palettes.test.mjs) проверяет общий контракт бесшовного рабочего пространства для всех бесшовных палитр и обеих системных схем, исходную рамочную компоновку Поп-принта и отсутствие переопределений геометрии/декоративных заливок в остальных темах, контраст текста на фоне и сохранение тёмной палитры. Из `apps/client`: `npm test -- --run tests/theme-palettes.test.mjs tests/preferences.test.ts`. Тесты настроек проверяют исключение удалённых тем из выбора и переход на Dark при сохранённом устаревшем идентификаторе. Ручная приёмка Windows/Android: переключить каждую тему (System проверить при светлой и тёмной настройках ОС), открыть медиатеку в обоих режимах, альбом, очередь, текст и плеер; проверить отсутствие стыков в бесшовных темах и исходные рамки, тени и узоры в Поп-принте, сохранение обложек, полей, focus, выбранных состояний и прокрутки. Визуальная приёмка фиксируется отдельно.

Регрессия доставки событий Windows-плеера: [playback-events](../apps/client/tests/playback-events.test.ts) проверяет повторные снимки `ended`, режимы repeat, блокировку, смешанные серии, подтверждение без повторного применения, переполнение, конкурирующий seek, приоритет явной команды и изоляцию при смене трека/профиля. Нативные тесты модуля `media_queue` проверяют порядок, повторяемость снимков, отбрасывание новых команд при переполнении и неприменимость чужого курсора. [playback-controller](../apps/client/tests/playback-controller.test.ts) прогоняет смешанную серию через реальные переходы Vue-контроллера без двойного автоперехода. [playback-transition](../apps/client/tests/playback-transition.test.ts) проверяет реальный Vue-переход после закрытия блокирующего диалога без повторного поиска подготовленного источника. Из `apps/client`: `npm test -- --run tests/playback-events.test.ts tests/playback-transition.test.ts tests/playback-sequence.test.ts tests/playback-controller.test.ts`. На интерактивном Windows проверить окончание трека в каждом режиме repeat и при открытых диалогах, Next/Previous с клавиатуры, смену трека и профиля, перенос каталога (остановка без самопроизвольного запуска). Мок IPC не подтверждает работу физического SMTC или аудиоустройства.

## Архитектурные проверки и регрессии

Названия существующих jobs в [Checks](../.github/workflows/checks.yml) сохранены. Команды из `apps/client` после `npm ci`:

| CI job | Проверка |
| --- | --- |
| `file-length` | Лимит 500 строк, `npm run check:architecture`, `npm run check:i18n`, `npm run check:ipc`, `npm run test:guards`, `npm run report:duplication`. Cargo Audit 0.22.2 проверяет оба Cargo.lock по текущей RustSec DB и завершает проверку ошибкой при уязвимостях. |
| `client-types` | `npm run typecheck`, в том числе отрицательный fixture с неверной IPC-командой и типы JSON-ответа `native_runtime`. |
| `client-tests` | Существующий Vitest, затем `npx --no-install playwright install chromium --only-shell` и `npm run test:e2e`. |
| `client-lint`, `api-contract` | Сохраняют линтеры и регенерацию OpenAPI, добавляют `npm audit --audit-level=high` для обоих npm lock-файлов, включая dev-зависимости. Отчёт не фильтрует advisory; high/critical и сбой самого аудита приводят к ошибке. |
| `server`, `client-rust`, `client-tauri-build` | Существующие нативные Rust проверки и сборка без ослабления. |

Отчёт jscpd ищет блоки от 20 строк и 120 токенов в клиенте, сервере, Storage и native-music. Сканируются каталоги исходников, отдельно исключены известные шаблоны generated/test fixtures. Дубли видны в логе и не роняют сборку, но ошибка сканера или отсутствие входных файлов приводят к ошибке. На исходном наборе найден один блок из 41 строки в реализациях рекомендаций релизов (`recommendation_releases.rs` и `recommendation_releases/deezer.rs`). Это повод проверить рефакторинг отдельно, а не автоматически объединять реализации.

RustSec warnings о yanked/неподдерживаемых зависимостях остаются видимыми в логе. В отличие от уязвимостей они не блокируют CI автоматически. Локально: `cargo audit --file Cargo.lock` и `cargo audit --file apps/client/src-tauri/Cargo.lock`.

Playwright проверяет реальный браузерный preview: клавиатурный выбор языка, сохранение языка и темы после reload, отсутствие входа в Web preview. Второй сценарий использует только синтетический IPC-адаптер: ограниченный runtime открывает настройки без запросов загрузок. Для локальной проверки поддерживается путь к совместимому установленному Chromium через `MEOWWAVE_E2E_CHROMIUM`; Actions устанавливает версию из lock-файла. Эти тесты не подменяют Tauri, ACL, аудиоустройство, Vault, сеть источников или устройство Android.

| Сценарий | Доказательство |
| --- | --- |
| Playback и смена аккаунта | [playback-events](../apps/client/tests/playback-events.test.ts) проверяет поздний ответ предыдущего профиля при повторном использовании того же поколения; [profile leases](../apps/client/src-tauri/src/library/local_profile/tests.rs) отклоняет работу после смены профиля или устройства. |
| Matching | [native-music regression](../packages/native-music/src/matching/regression.rs) проверяет точный кредит, версию и кандидатов, а также нулевой ранг при неизвестной длительности и обе границы допуска. Автоматические тесты не загружают аудио у провайдеров. |
| Storage offline | [Session tests](../apps/storage/src/session/tests.rs) проверяют отмену старой работы, повторное подключение и запрет опрашивать уже готовый к записи future старого lease. |
| Auto-delete | [Quarantine recovery](../apps/client/src-tauri/src/library/local_audio/retention/quarantine.rs) проверяет настоящие файлы плюс commit/rollback SQLite и повторное восстановление; [Wake](../apps/client/src-tauri/src/profile_work/wake.rs) проверяет запрет нового удаления до фиксации отключения настройки. |
| Sync/backup | [Restore apply](../apps/server/tests/restore_apply.rs) использует реальный pull-курсор до физического восстановления, затем подтверждает `410 CURSOR_EXPIRED` и новый рабочий курсор. |

Android smoke пока не включён: в репозитории нет Gradle-проекта/обёртки и проверенного пути сборки APK. После появления воспроизводимой Android-сборки добавить проверку запуска и отдельно испытания на устройстве. Физические Windows SMTC, WebView2 installer и восстановление после внезапного выключения не покрыты браузерными фикстурами.

При сверке GitHub публичный статус `main` показывал выключенную защиту и пустой список обязательных проверок. Рекомендуемый вариант: требование PR и прохождения Checks, без force push. Перед включением согласовать переход [Refresh Graphify on main](../.github/workflows/graphify-refresh-main.yml) с прямого push на служебный PR или узко ограниченный доверенный путь; иначе новая защита остановит текущий автоматический push. Имена jobs менять не нужно. Настройки GitHub и текущий Graphify workflow здесь не меняются.
