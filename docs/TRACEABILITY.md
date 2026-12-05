# Матрица требований MeowWave

Номера соответствуют двум исходным заданиям. AC — идентификатор критерия в [ACCEPTANCE_CRITERIA.md](ACCEPTANCE_CRITERIA.md). Будущие модули обозначены ответственностью, их физические границы закреплены в [PROJECT_STRUCTURE.md](PROJECT_STRUCTURE.md).

| § | Требование | Документация | Модуль | Приёмка |
|---|---|---|---|---|
| 1–3 | Исходные данные, REA, метод | [Исследование](research/OBSERVATIONS.md) | Исследование | AC-20 |
| 4 | Автономность, статусы, лицензии | [Требования](REQUIREMENTS.md), [Лицензии](research/LICENSES.md) | Документация и release | AC-20 |
| 5 | Единый частный музыкальный сервис | [Продукт](PRODUCT.md) | Система | AC-01,02 |
| 6 | Server/Windows/Android | [Архитектура](ARCHITECTURE.md), [Стек](TECH_STACK.md) | server, Tauri | AC-01,14 |
| 7 | Монорепозиторий | [Структура](PROJECT_STRUCTURE.md) | Workspaces | AC-19 |
| 8 | Распределение данных и запрет серверного аудио | [Сервер](SERVER.md), [Модель](DATABASE_SERVER.md), [Загрузки](DOWNLOADS.md) | catalog, client storage | AC-06 |
| 9 | Первый администратор, вход по паролю, приглашения и устройства | [Авторизация](AUTH.md), [API](API.md), [Офлайн-допуск](OFFLINE_MODE.md) | auth | AC-03,05,17 |
| 10 | Общий каталог и личные области | [Правила](BUSINESS_RULES.md), [Социальное](SOCIAL.md) | catalog, collection. Общий каталог, изоляцию плейлистов и лайков, версионирование, повтор PUT и откат записи лайка проверяют [серверные тесты](../apps/server/tests/login.rs). Они же проверяют запись доступности только от имени своего устройства, приватность списка и курсора, повтор push и откат при сбое подтверждения. | AC-02,04 |
| 11 | Синхронизация | [Синхронизация](SYNC.md) | sync, outbox. [Серверные тесты](../apps/server/tests/login.rs) покрывают пакетное создание плейлистов с зависимой вставкой, повтор между POST и push, версионированное редактирование карточек, удаление с приватной записью pull, откат при сбое подтверждения, повтор удаления и защиту от устаревших правок и повторного создания, а также правки позиций и конфликты якорей. Там же проверяются пакетные лайки, сходимость PUT и push, изоляция, откат при сбое подтверждения и восстановление версий лайков и отчётов устройств из снимка с продолжением pull. Сохранение существующих снимков и их режимов проверяют [тесты миграций](../apps/server/tests/migrations.rs). [Нативные тесты](../apps/client/src-tauri/src/auth/sync_snapshot/tests.rs) покрывают повтор после потери ответа, миграцию прежнего конфликта, выбор очереди по устройству, смену режима курсора, pull сразу после снимка, продолжение с сохранённого курсора после сбоя и откат при ошибке записи курсора. Для плейлиста из 10 000 позиций они проверяют порядок после снимка, сохранение этой копии при сбое между страницами новой ревизии и применение нового порядка при повторе. [Сквозной тест Windows](../apps/client/src-tauri/src/auth/sync_snapshot/tests/convergence.rs) проверяет, что после потери подтверждения и повтора оба устройства получают одну карточку офлайн-плейлиста от локального сервера MeowWave. Откат привязки при сбое сохранения отчёта проверяет [тест локальных файлов](../apps/client/src-tauri/src/auth/local_audio.rs). [Тесты outbox](../apps/client/src-tauri/src/auth/playlists/outbox.rs) проверяют сохранение серверного плейлиста при отмене и повторе создания, откат при сбое записи, проверку ответов и повторное наблюдение доступности после перезапуска. [Тесты интерфейса](../apps/client/tests/auth.test.ts) покрывают оба действия с черновиком, включая отмену без снимка. Повтор лайка с новым UUID проверяет [тест лайков](../apps/client/src-tauri/src/auth/likes.rs). | AC-04 |
| 12 | Offline | [Офлайн](OFFLINE_MODE.md) | client projection/player. Чтение сохранённых плейлистов, сохранение офлайн-вставки и перестановки после открытия базы заново, изоляцию профилей и порядок позиций проверяют [нативные тесты](../apps/client/src-tauri/src/auth/playlists/cache.rs). [Тесты синхронизации](../apps/client/src-tauri/src/auth/sync_snapshot/tests.rs) покрывают создание плейлиста без снимка, правку названия и описания после правок позиций, повтор после потери подтверждения и снятие метки после применения серверной карточки. [Нативный тест каталога](../apps/client/src-tauri/src/auth/catalog.rs) проверяет недавние и понравившиеся записи без сервера, отчёты устройств, срок допуска и устаревшие курсоры. [Тесты интерфейса](../apps/client/tests/auth.test.ts) проверяют локальную копию, обновление заголовка и списка при переименовании, метку ожидающего создания и её исчезновение после восстановления связи, показ отчётов, лайки и очередь. Проверку подписи и восстановление сессии без сети покрывают [тесты допуска](../apps/client/src-tauri/src/auth/offline/tests.rs) и [тесты Windows](../apps/client/src-tauri/src/auth.rs). | AC-05 |
| 13 | Клиентские загрузки и права | [Загрузки](DOWNLOADS.md), [Провайдеры](MUSIC_PROVIDERS.md) | native downloads, providers | AC-06,20 |
| 14 | Очистка 14 дней | [Хранилище](STORAGE.md) | client storage | AC-07 |
| 15 | Идентификация, нормализация и merge | [Записи](TRACK_IDENTIFICATION.md), [Метаданные](METADATA.md) | catalog matching. Раздельное сохранение версий, происхождение, идемпотентность и нормализованный поиск проверяют [серверные тесты](../apps/server/tests/login.rs). | AC-08 |
| 16 | Фактическое прослушивание | [Статистика](LISTENING_STATS.md) | [Тесты журнала Windows](../apps/client/src-tauri/src/audio/journal.rs) проверяют 55 секунд и 40% покрытия, исключение скачка при перемотке, новую попытку при повторе записи, идемпотентность, повтор после сбоя записи и изоляцию локального хранилища. [Тест приёма на сервере](../apps/server/tests/login.rs) проверяет дедупликацию после очистки подтверждений, откат при сбое их записи, позднее событие, валидацию и привязку к владельцу и устройству. [Сквозной тест журнала Windows](../apps/client/src-tauri/src/auth/sync_snapshot/tests/convergence.rs) проверяет перенос старых событий, ограничение очереди текущим устройством, повтор после потери подтверждения и атомарный откат при сбое локальной записи. | AC-09 |
| 17 | Ранжирование, повторы, fallback | [Рекомендации](RECOMMENDATIONS.md) | recommendation | AC-10–13 |
| 18 | Музыкальный профиль | [Профиль](TASTE_PROFILE.md) | taste | AC-10 |
| 19 | Эмбеддинги | [Эмбеддинги](EMBEDDINGS.md) | client analysis, catalog | AC-10,20 |
| 20 | Моя волна | [Волна](MY_WAVE.md) | streams | AC-11 |
| 21 | Микс дня | [Микс](DAILY_MIX.md) | jobs, recommendation | AC-12 |
| 22 | Новинки недели | [Новинки](WEEKLY_RELEASES.md) | providers, recommendation | AC-13 |
| 23 | Оба типа радио | [Радио](RADIO.md) | streams, jobs | AC-11 |
| 24 | Темы | [Подборки](THEMATIC_PLAYLISTS.md) | recommendation | AC-13 |
| 25 | Восстанавливаемый планировщик | [Планировщик](SCHEDULER.md) | jobs | AC-01,12,17 |
| 26–27 | Desktop и главная | [Desktop UI](UI_DESKTOP.md) | desk layout, home | AC-14,15 |
| 28 | Android UI и нативные возможности | [Mobile UI](UI_MOBILE.md), [Платформа](MOBILE.md) | Android, mobile layout | AC-14,15 |
| 29 | Контракт и возможности плеера | [Аудиодвижок](AUDIO_ENGINE.md) | playback/platform. Открытие файла по ID записи в очереди проверяет [тест интерфейса](../apps/client/tests/auth.test.ts). Миграцию, повторное чтение привязки после перезапуска и изоляцию профилей проверяет [тест базы клиента](../apps/client/src-tauri/src/auth/local_audio.rs), недоступный путь и отмену при остановке проверяют [тесты WinRT](../apps/client/src-tauri/src/audio/windows.rs). | AC-05,09,14 |
| 30 | Lyrics/LRC | [Тексты](LYRICS.md) | lyrics | AC-16,20 |
| 31 | Импорт | [Импорт](IMPORT.md) | import | AC-16 |
| 32 | Социальные функции | [Социальное](SOCIAL.md) | catalog, privacy | AC-02 |
| 33 | Администрирование | [Администрирование](ADMIN.md) | admin | AC-17 |
| 34 | TLS/CGNAT и безопасность | [Безопасность](SECURITY.md) | auth, network | AC-03,18 |
| 35 | Модель, ключи, ER | [Сервер](DATABASE_SERVER.md), [Клиент](DATABASE_CLIENT.md) | migrations | AC-04,07,08 |
| 36 | REST OpenAPI | [API](API.md), [OpenAPI](openapi.yaml) | routing, API client | AC-06,19 |
| 37 | Ресурсы и измерения | [Требования](REQUIREMENTS.md), [Тестирование](TESTING.md) | server perf | AC-18 |
| 38 | Развёртывание и обновления | [Эксплуатация](DEPLOYMENT.md) | release/packaging | AC-01,14,18 |
| 39 | Комплект документов | [Оглавление](README.md) | Документация | AC-19 |
| 40 | Порядок реализации | [План](ROADMAP.md) | Проект | AC-01–20 |
| 41 | Инструкции агентам | [Инструкции](AGENTS.md) | Разработка | AC-19,20 |
| 42–43 | Аудит и итог | [Итоговый отчёт](REPORT.md) | Документация | AC-19,20 |
| 44 | Отсутствие стороннего музыкального сервера/клиента как обязательной зависимости | [Архитектура](ARCHITECTURE.md), [Продукт](PRODUCT.md) | server, client | AC-01,14 |
| 45 | FSD и public API | [Frontend](FRONTEND_ARCHITECTURE.md) | Vue architecture | AC-15,19 |
| 46–47 | Собственная UI-библиотека и переиспользование | [UI-kit](UI_KIT.md) | shared/ui, entities/widgets | AC-15,19 |
| 48–49 | Токены и темы | [Design system](UI_GUIDELINES.md) | theme, shared/ui | AC-15,19 |
| 50 | ru/en, Intl и перевод кодов | [Frontend](FRONTEND_ARCHITECTURE.md), [API](API.md) | i18n | AC-15,19 |
| 51 | Общая база и нативные адаптеры | [Общий клиент](SHARED_CLIENT.md) | shared, platform | AC-14,15 |
| 52 | Адаптивность | [Mobile UI](UI_MOBILE.md), [Desktop UI](UI_DESKTOP.md), [Design system](UI_GUIDELINES.md) | layouts, UI-kit | AC-15 |
| 53 | Автоматическое качество и тесты | [Тестирование](TESTING.md), [Frontend](FRONTEND_ARCHITECTURE.md), [Инструкции](AGENTS.md) | CI, native tests | AC-14,19 |
| 54 | Дополнительные frontend-документы | [FSD](FRONTEND_ARCHITECTURE.md), [UI-kit](UI_KIT.md) | Документация | AC-19 |
