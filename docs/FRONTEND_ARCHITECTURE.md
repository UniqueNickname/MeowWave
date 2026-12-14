# Frontend-архитектура MeowWave

**REQUIRED.** Vue 3 Composition API, строгий TypeScript, `<script setup lang="ts">` где уместно. FSD-слои app → pages → widgets → features → entities → shared. Разрешены пропуски вниз, зависимости вверх и произвольные импорты между слайсами слоя запрещены. Публичный API `index.ts` у каждого слайса (shared — по сегментам или компонентам). Исключительная зависимость двух entities — явный `@x` контракт с обоснованием в ADR. Нет слоя processes и пустых сегментов.

| Слой | Примеры |
|---|---|
| app | bootstrap, routing, i18n/theme providers, desktop/mobile layout, platform injection |
| pages | home, search, collection, artist, release, playlist, radio, downloads, admin, settings |
| widgets | global-player, library-panel, queue-panel, music-section, top-bar, mobile-nav |
| features | manage-favorites, edit-playlist, control-playback, manage-download, sync-session, import-collection |
| entities | track, artist, release, playlist, station, playback, download |
| shared | ui, theme, i18n, api transport, platform contracts, validation primitives |

Сегменты ui/model/api/lib/config используются по фактической необходимости. Бизнес-сценарий страницы остаётся в pages, если не переиспользуется. Не заводить Pinia для каждой кнопки. URL state относится к маршруту, transient panel state к компоненту, playlist/catalog к локальной проекции/API, playback к аудио engine с readonly UI observable. Feature соединяет пользовательское действие с моделью и адаптером. API transport и IPC изолированы от DOM, бизнес-решения в features/entities.

**PROPOSED.** Vue I18n Composition API: `shared/i18n/locales/{ru,en}/{common,navigation,player,library,recommendations,settings,errors,admin}.json`. Типизировать ключи из исходной схемы, CI сравнивает наборы ключей, параметры и plural forms. API возвращает code+safe params; перевод на клиенте, включая системные подборки по type/template_id. Изначально поддерживаемая системная локаль, иначе en; переключение без remount. Intl для дат/чисел/близких дат, pluralization для 1/2/5/21; названия и тексты остаются исходными. Локализация включает placeholder, aria-label, ошибки и фоновые статусы.

CI: ESLint + import restrictions, vue-tsc, форматтер, Steiger по `apps/client/src` с Vue/alias fixture, cycle scan, проверка missing/dead i18n и theme tokens, Vitest/Vue Test Utils, Playwright и platform tests. Проверка Steiger на маленьком fixture с намеренно неправильным импортом доказывает покрытие; Vue SFC и монорепо должны пройти конфигурационный smoke. [FSD Layers](https://feature-sliced.design/docs/reference/layers), [Steiger](https://github.com/feature-sliced/steiger).

## Маршрутизация — реализация

Vue Router 4.5.1 с hash history — единый источник навигации; маршруты выбирают содержимое постоянного Workspace shell без перемонтирования плеера, очереди и сессии аккаунта. [workspaceRouter.ts](../apps/client/src/pages/workspace/model/workspaceRouter.ts) владеет таблицей адресов. Основные маршруты: `#/`, `#/search?q=…&filter=…`, `#/library` и её подразделы, `#/playlist/:id`, `#/artist/:id`, `#/album/:id`, `#/discovery/artist/:id`, `#/discovery/album/:id`, `#/history`, `#/frequent`, `#/downloads`, `#/settings`. Снимки рекомендаций открываются по `#/recommendations/:kind/:id`, актуальные микс/новинки — по `#/recommendations/daily` и `#/recommendations/weekly`, список тем — `#/recommendations/thematic`, радио в верхней навигации — `#/radio` (активная сессия или домашние станции), полный список радио — `#/recommendations/radio`, станция — `#/radio/:kind/:id`. Legacy `/account` и `/import` перенаправляются в настройки.

[useCatalog.ts](../apps/client/src/pages/workspace/model/useCatalog.ts) хранит до 12 снимков загруженных каталожных страниц с курсором, исключая recent и discovery. [useWorkspaceScroll.ts](../apps/client/src/pages/workspace/model/useWorkspaceScroll.ts) хранит до 100 позиций центральной области по записи истории и fullPath, повторяет восстановление после появления асинхронных карточек до 4 секунд или пользовательского действия. Это не гарантирует восстановления пагинации всех некаталожных страниц. Кеши в памяти не являются долговечной офлайн-базой. Alt+стрелки не назначаются; физические кнопки мыши и WebView2 проверяются на целевой платформе.

Плейлисты, понравившиеся записи и локальные/внешние альбомы собирают все страницы автоматически; плейлист отображает единый согласованный набор одной ревизии, без пользовательской пагинации. Понравившиеся записи читаются из одной транзакции локальной проекции. Для каталожного поиска и истории коллекций курсорная пагинация сохранена. Главная и история сначала читают разрешённый локальный кеш рекомендаций через `recommendation_cached`, затем заменяют его актуальным ответом; смена профиля/маршрута не публикует устаревшие ответы. Результат приёма зависит от наполненности локального кеша и скорости сервера.

Дерево главной сохраняется через `KeepAlive`, привязанный к серверу и аккаунту; фоновый периодический опрос рекомендаций и истории приостанавливается вне активной главной. Обложки строк используют общий ограниченный пул (6 запросов), `IntersectionObserver`, отмену устаревших задач и ограниченный кеш текущего workspace. Локальные sidecar-обложки и файловый кеш проверяются прежде внешнего поиска; списки треков остаются полными. При отсутствии изображения предусмотрены ограниченные повторные попытки, без блокировки каталога.

Подготовка очереди живёт в постоянном `LocalPlayer` через [useQueueSourcePrefetch](../apps/client/src/widgets/local-player/model/useQueueSourcePrefetch.ts), а не в страницах альбома/плейлиста. Используется фактический порядок sequence, текущий профиль и поколение native playback. Смена маршрута не останавливает подготовку активной очереди. Нативный кэш источников каталога отделён от UI; найденные discovery-дескрипторы передаются непосредственно в открытие аудио. См. [AUDIO_ENGINE.md](AUDIO_ENGINE.md).

Канонические альбомы при открытии сначала читают полную доступную локальную проекцию (IPC `catalog_page` с `localOnly: true`, без HTTP). Если копия отсутствует или её пагинация прервана, выполняется обычное чтение. Уже отображённые записи не очищаются во время фонового обновления; при возврате к альбому используется снимок в памяти с повторной проверкой. Локальный доступ использует существующий офлайн-допуск; не меняются HTTP API, миграции и правила outbox.
