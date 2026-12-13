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

Регрессия сетевой устойчивости: [discovery-resilience](../apps/client/tests/discovery-resilience.test.ts) проверяет сохранение открытой страницы, повтор после online, восстановление без смены состояния ОС, отмену при навигации и изоляцию поздних ответов; [Deezer](../apps/server/src/metadata/deezer/tests.rs) — ограниченный резерв положительного кэша при отказе провайдера без продления TTL и отказ от отрицательного резерва; [source_prefetch](../apps/server/src/scheduler/source_prefetch.rs) — предел и сброс общей задержки фонового поиска. Реальный DNS/TLS, восстановление соединения и отзыв токенов на Windows проверяются отдельно.

Регрессия [album-card-downloads](../apps/client/tests/album-card-downloads.test.ts): карточки, включая 30 соседних альбомов, не создают запросы треклистов; сохранённый состав переживает создание нового магазина, изолирован по профилям и статус пересчитывается после удаления. Проверить переход исполнитель → альбом → другой исполнитель без промежуточного плейлиста.

[local-collection-downloads](../apps/client/tests/local-collection-downloads.test.ts) проверяет точные ID и сохранённый состав, отсутствие ложных совпадений по именам и дублей. На Windows проверить воспроизведение из открытого скачанного альбома при недоступном каталоге.

[catalog-navigation-resilience](../apps/client/tests/catalog-navigation-resilience.test.ts): переход исполнитель → альбом → другой исполнитель без плейлиста, отсутствие скрытых запросов треклистов, сохранение полного состава, отображение скачанного файла до ответа сети и при ошибке.
