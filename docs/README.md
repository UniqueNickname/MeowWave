# Документация MeowWave

MeowWave — частный музыкальный сервис. Сервер хранит общий каталог, аккаунты и персональные подборки. Windows-клиент получает, сохраняет и воспроизводит аудио. Отдельный Storage хранит и раздаёт общие копии. Server и Storage могут размещаться совместно или раздельно (ADR-23…28). Android описан целевыми требованиями и отдельным [планом разработки Android v1](ANDROID_PLAN.md).

Для текущего состояния начните с [хода реализации](IMPLEMENTATION_PROGRESS.md) и [ближайших шагов](ROADMAP.md#ближайшие-шаги). Для требований начните с [PRODUCT.md](PRODUCT.md), [BUSINESS_RULES.md](BUSINESS_RULES.md), [ARCHITECTURE.md](ARCHITECTURE.md) и [ROADMAP.md](ROADMAP.md). Для реализации отдельной функции используйте [матрицу требований](TRACEABILITY.md) и [критерии приёмки](ACCEPTANCE_CRITERIA.md).

| Тема | Документы |
|---|---|
| Функциональность и требования | [FEATURES](FEATURES.md), [REQUIREMENTS](REQUIREMENTS.md), [USER_FLOWS](USER_FLOWS.md), [SOCIAL](SOCIAL.md) |
| Архитектура | [TECH_STACK](TECH_STACK.md), [PROJECT_STRUCTURE](PROJECT_STRUCTURE.md), [SERVER](SERVER.md), [DESKTOP](DESKTOP.md), [MOBILE](MOBILE.md), [SHARED_CLIENT](SHARED_CLIENT.md), [интерактивные диаграммы](architecture/index.html) |
| Данные и API | [DATABASE_SERVER](DATABASE_SERVER.md), [DATABASE_CLIENT](DATABASE_CLIENT.md), [API](API.md), [openapi.yaml](openapi.yaml), [AUTH](AUTH.md), [SECURITY](SECURITY.md) |
| Клиентские данные и аудио | [SYNC](SYNC.md), [OFFLINE_MODE](OFFLINE_MODE.md), [AUDIO_ENGINE](AUDIO_ENGINE.md), [DOWNLOADS](DOWNLOADS.md), [STORAGE](STORAGE.md), [SHARED_STORAGE](SHARED_STORAGE.md) |
| Каталог и источники | [METADATA](METADATA.md), [ARTWORK](ARTWORK.md), [TRACK_IDENTIFICATION](TRACK_IDENTIFICATION.md), [MUSIC_PROVIDERS](MUSIC_PROVIDERS.md), [LYRICS](LYRICS.md), [IMPORT](IMPORT.md) |
| Персонализация | [LISTENING_STATS](LISTENING_STATS.md), [TASTE_PROFILE](TASTE_PROFILE.md), [EMBEDDINGS](EMBEDDINGS.md), [RECOMMENDATIONS](RECOMMENDATIONS.md), [MY_WAVE](MY_WAVE.md), [DAILY_MIX](DAILY_MIX.md), [WEEKLY_RELEASES](WEEKLY_RELEASES.md), [RADIO](RADIO.md), [THEMATIC_PLAYLISTS](THEMATIC_PLAYLISTS.md) |
| Интерфейс | [FRONTEND_ARCHITECTURE](FRONTEND_ARCHITECTURE.md), [UI_KIT](UI_KIT.md), [UI_GUIDELINES](UI_GUIDELINES.md), [UI_DESKTOP](UI_DESKTOP.md), [UI_MOBILE](UI_MOBILE.md) |
| Эксплуатация | [SCHEDULER](SCHEDULER.md), [ADMIN](ADMIN.md), [DEPLOYMENT](DEPLOYMENT.md), [локальный деплой и переезд](server-migration.md), [TESTING](TESTING.md) |
| Управление разработкой | [IMPLEMENTATION_PROGRESS](IMPLEMENTATION_PROGRESS.md), [ROADMAP](ROADMAP.md), [DECISIONS](DECISIONS.md), [CATALOG_STORAGE_PLAN](CATALOG_STORAGE_PLAN.md), [OPEN_QUESTIONS](OPEN_QUESTIONS.md), [AGENTS](AGENTS.md) |
| Служебные результаты | [Исторический итог и аудит спецификации](REPORT.md), [Наблюдения](research/OBSERVATIONS.md), [Проверка лицензий](research/LICENSES.md), [Источники исследования](research/PROVIDERS.md) |

Требования со статусом REQUIRED обязательны. Формулы, схемы и численные параметры со статусом PROPOSED — исходное решение для реализации и измерения. Нерешённые вопросы имеют владельца по этапу дорожной карты. Служебные наблюдения не переопределяют спецификацию.

Уточнение ADR-26…28: Server/Storage запускаются совместно на телефоне или ПК либо раздельно. Модель анализа только в Windows-клиенте и только для постоянных загрузок; активные лайки инициируют загрузку на устройствах того же аккаунта. [EMBEDDINGS](EMBEDDINGS.md), [DOWNLOADS](DOWNLOADS.md), [план](CATALOG_STORAGE_PLAN.md).
