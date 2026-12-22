# MeowWave

## Обязательный порядок работы

Получив задачу, следуй этому порядку:

1. Прочитай [docs/AGENTS.md](docs/AGENTS.md): его правила обязательны и для изменений за пределами `docs/`. Уточни цель, ограничения и критерии приёмки задачи.
2. Применяй Graphify по правилам ниже для поиска кода. Используй [docs/README.md](docs/README.md) как навигатор, прочитай необходимые бизнес-правила и профильные разделы спецификаций.
3. Выбери применимые скилы из `.agents/skills/` и прочитай их `SKILL.md` до реализации. Если скил не обнаружен инструментами агента, открой файл напрямую. Дополнительные материалы скила читай только по необходимости.
4. Реализуй задачу в заданных границах, соблюдая существующую архитектуру, контракты и бизнес-правила.
5. Добавь или обнови тесты для изменённого поведения. Для исправления ошибки добавь регрессионный тест, если он применим.
6. Выполни относящиеся к изменениям тесты и проверки: форматирование, lint, типы, архитектура, контракты, размер файлов и сборка — по применимости. Используй команды из [docs/TESTING.md](docs/TESTING.md), скриптов проекта и [.github/workflows/checks.yml](.github/workflows/checks.yml). Для изменённого UI обязательна визуальная приёмка.
7. Актуализируй документацию, затронутую изменениями: поведение, настройки, запуск, архитектуру, API и критерии приёмки. При изменении контракта обнови OpenAPI, модель, тесты и матрицу требований. При изменении состояния реализации актуализируй [docs/IMPLEMENTATION_PROGRESS.md](docs/IMPLEMENTATION_PROGRESS.md). Не переписывай документы, которых задача не касается.
8. После последних изменений кода выполни `graphify update .` и проверь результат по правилам ниже.
9. Проверь итоговый diff на посторонние изменения. В отчёте перечисли выполненные изменения, обновлённые документы, фактически запущенные проверки и их результаты, состояние Graphify и оставшиеся проблемы.

Не заявляй об успешном завершении, если обязательные для задачи проверки не прошли или не выполнены. Если проверка недоступна, укажи причину и что осталось проверить. Не подменяй рабочую реализацию заглушками, не отключай тесты и не ослабляй проверки ради успешного результата. Если пользователь прямо ограничил запуск CI, соблюдай это ограничение и укажи незапущенные проверки.

## Работа с контекстом и границы задачи

- Не изучай весь репозиторий или всю документацию перед каждой задачей. Используй Graphify и оглавления, затем читай только относящиеся к задаче файлы и разделы. Не перечитывай уже изученное без необходимости.
- Начинай с конкретной цели и критериев приёмки. Не расширяй область работ, не меняй архитектуру и не переписывай посторонние модули без необходимости.
- Если несколько попыток не дают продвижения, проверь исходные предположения, ошибки и доступные инструменты, вместо повторения одних и тех же действий. При реальном блокере сообщи о нём и о том, что требуется для продолжения.

## Git

- Проверь текущую ветку и состояние рабочего дерева перед изменениями. Сохраняй чужие незакоммиченные изменения.
- Используй Conventional Commits. Не переключай и не изменяй посторонние ветки, не выполняй force-push, не коммить напрямую в `main` и не мержи PR без явного указания пользователя.
- Не меняй настройки системы, глобальные конфигурации или окружение за пределами проекта без необходимости и разрешения пользователя.

## UI/UX

Если задача меняет видимый интерфейс или просит его оценить, прочитай [meowwave-ui-review](.agents/skills/meowwave-ui-review/SKILL.md). Любой агент может открыть Markdown напрямую; установка в окружение агента не нужна.

| Дополнительный скил | Когда открывать |
| --- | --- |
| [meowwave-ui-motion](.agents/skills/meowwave-ui-motion/SKILL.md) | Изменяются motion, жесты, интерактивность под нагрузкой или производительность интерфейса. |
| [meowwave-ui-patterns](.agents/skills/meowwave-ui-patterns/SKILL.md) | Нужно выбрать паттерн для нового экрана или существуют разные разумные варианты компоновки. |

UI-скилы не требуются для задач без изменений видимого UI; остальные применимые скилы по-прежнему обязательны. Не устанавливай сторонние плагины или CLI ради их применения. [Визуальная приёмка](docs/TESTING.md#визуальная-приёмка-ui) обязательна для изменённого UI.

## graphify

This project has a knowledge graph at graphify-out/ with god nodes, community structure, and cross-file relationships.

When the user types `/graphify`, use the installed graphify skill or instructions before doing anything else.

Rules:
- When graphify-out/graph.json exists, use the graph before your first grep, search or source-file read for a codebase question, and put this rule in every subagent prompt that explores code. For a precise structural lookup, run a terse `file:line` command — `graphify def NAME`, `graphify callers NAME` / `graphify callees NAME` (add `--depth 3` for callers of callers), `graphify chain FROM TO`, `graphify importers FILE`, `graphify tests NAME`, or `graphify outline FILE`; `callers` already cross-checks with rg, so do not grep again to confirm. Use `graphify query "<question>"` for a broad question about how a feature spans files. Read raw files only for the lines these commands point to. Use `graphify path "<A>" "<B>"` for relationships and `graphify explain "<concept>"` for focused concepts. When the answer is under a Markdown heading, `graphify section "<heading>"` prints that section's text, so the .md need not be opened. These return a scoped subgraph, usually much smaller than GRAPH_REPORT.md or raw grep output.
- Dirty graphify-out/ files are expected after hooks or incremental updates; dirty graph files are not a reason to skip graphify. Only skip graphify if the task is about stale or incorrect graph output, or the user explicitly says not to use it.
- If graphify-out/wiki/index.md exists, use it for broad navigation instead of raw source browsing.
- Read graphify-out/GRAPH_REPORT.md only for broad architecture review or when query/path/explain do not surface enough context.
- After the final code modification, run `graphify update .` to keep the graph current (AST-only, no API cost). Check the command result and include the generated tracked changes in the task diff. Do not edit generated graph artifacts manually.
- If the Graphify CLI or graph is unavailable, use the project's Graphify instructions and pinned version in `.github/workflows/graphify-refresh-main.yml`. If it cannot be restored within the permitted environment, report the blocker, use targeted file reads as a fallback, and do not claim that the graph was updated.
- A committed graphify-out/graph.json is rewritten whole on every build, so a large diff to it in a pull request is expected. Do not flag it as churn or suggest skipping the graph rebuild or its hooks.
