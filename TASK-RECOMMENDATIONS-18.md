# Задача 18. Диагностика, история и настройка алгоритмов

Временное ТЗ для `feat/recommendations-18-admin-diagnostics-tuning`. База подготовки: проверенный Catalog 09 (#130, `5bddedf`), содержащий актуальный `main` на момент подготовки. Серия Recommendations: собственный движок, фиксированное радио до 50 песен, независимый scheduler и admin-only управление. Яндекс Музыку и новые внешние рекомендательные интеграции, Android runtime, скачивание аудио для генерации исключить; существующий импорт Яндекса не трогать.

## Требования
Развить instrumentation 01 и существующий admin-only экран: покрытие доверенными embeddings по версиям и доля фактического scoring source, candidate counts (retrieved/eligible/selected), причины исключения и отсутствия тем, per-track bounded explanation с вкладом сигналов и confidence, history/revisions и outcome. Для каждого job хранить scheduled/queued/start/finish, queue wait, wall time, измеримое CPU time/peak memory с явной областью измерения (process/job estimate), SQL queries, внешние запросы и cache hits; если метрика недоступна — unknown, не выдумывать числа. Bounded retention, pagination, sampling, privacy, не логировать сырую историю чужих профилей или секреты. Admin-only validated веса и пороги для отдельных policies, versioning, preview/check без публикации где уместно, reset defaults, guardrails и audit; не обходить hard filters, не делать произвольный порог универсальным для разных моделей. Изменения применяются к будущим generation jobs, не меняют snapshots задним числом.


## Уточнения после Catalog 09
Добавить coverage с честными знаменателями по каналу/модели/версии/поколению, причины missing/disabled/Unavailable/timeout, влияние сигнала отдельно от уверенности связи ID. Не отправлять наружу персональные seed, сырые строки Embeat, пути или ключи; не выдавать не измеренное за ноль.

Общий контракт и границы прав: [план каталога](docs/CATALOG_STORAGE_PLAN.md#сигналы-для-рекомендаций-catalog-08) и [EMBEDDINGS](docs/EMBEDDINGS.md). Embeat — необязательный статический локальный снимок с отдельным допуском; без скачивания, авторизации Hugging Face, обновлений, реальных данных и весов в GitHub или CI. Автоматические фикстуры синтетические.

## Критерии приёмки
Проверить диагностические значения на известных fixtures, counts/reasons и тайминги; security tests для прямого доступа, bounds/retention, model mismatch, invalid weights, versioning/reset, no expensive diagnostics during playback. Различать измеренные значения и estimates/unknown.


Дополнительная проверка: Тесты агрегации и редактирования диагностики, permission/offline/fallback; сравнение с baseline на одинаковых seed и политиках.

## Порядок работы (для Dot)
- Реализовывать только после подготовки всех 20 ТЗ и полного CI с проверкой Annotations на текущем HEAD Recommendations 17 (#117). Перед реализацией перенести в эту ветку его проверенные изменения и актуальный `main`, не требуя предварительного мержа в `main`. Не начинать следующие реализации параллельно. Не создавать ветки или PR взамен существующих, не делать force push и не мержить в `main` без отдельного разрешения. При блокере не перескакивать этап.
- Читать AGENTS.md, docs/AGENTS.md, профильные docs и .agents/skills (Graphify до исследования исходников, change-impact до/после, coding-standards, tdd-workflow, verification-loop). Сохранить FSD, лимит 500 строк, ru/en, темы, offline, privacy, platform contracts, миграции без потерь; API/IPC изменения синхронизировать с контрактами/ACL/тестами. Conventional Commits, каноническая документация и Graphify по правилам репозитория.
- Удалить `TASK-RECOMMENDATIONS-18.md` отдельным коммитом `chore: remove temporary recommendations task 18` перед финальной проверкой. Не мержить PR с одним ТЗ; дождаться зелёного CI именно финального head и проверить Annotations, исправлять подтверждённые падения без ослабления проверок; merge только при действующем разрешении владельца. Перед переходом сверить main/Graphify; следующий этап наследует точный проверенный head без мержа в main. Непроверенные сценарии и реальные блокеры отметить явно.
