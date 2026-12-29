# Проверки

Источник фактических команд и полного набора CI: [.github/workflows/checks.yml](../.github/workflows/checks.yml). Не запускать каждый дорогой сценарий локально для мелкого фикса; выбрать затронутый слой и регрессию. CI остаётся строгим и обязательным перед merge, если владелец не указал иное.

| Область | Команды |
| --- | --- |
| Общие ограничения | python scripts/check-file-length.py |
| Rust workspace | cargo fmt --all -- --check; cargo test --locked --workspace; cargo clippy --locked --workspace --all-targets -- -D warnings |
| Server изолированно | cargo test --locked -p meowwave-server --features offline-fixtures |
| Windows Rust | cargo fmt --manifest-path apps/client/src-tauri/Cargo.toml --all -- --check; cargo test --locked --manifest-path apps/client/src-tauri/Cargo.toml --features custom-protocol (Windows) |
| Vue (из apps/client) | npm ci; npm run check:architecture; npm run check:i18n; npm run check:ipc; npm run lint:code; npm run lint:styles; npm run typecheck; npm test; npm run test:e2e; npm run build |
| API/IPC | генерация по package.json и checks.yml, сверить generated diff и права native commands |
| Deploy | python3 -m unittest discover -s scripts/deploy -p 'test_*.py' |
| Android APK | .\meowwave.cmd build-apk; CI: scripts/android-verify-apks.sh и scripts/android-smoke-test.sh на API29 |

Rust toolchain закреплён в CI. Для фильтрации — cargo test ... <test_filter>, npm test -- --run tests/<file>.test.ts. Избегать полного вывода, читать точную причину failure/stack trace и нужный тест. Не отключать проверки, не ослаблять assertions; transient CI повторять только на подтверждённой инфраструктурной причине.

## Ручная приёмка по риску

- Файл/профиль: прерывание и повтор, checksum/формат, нехватка диска, отмена, rename/rollback, смена account. Старый verified файл доступен до публикации; исходник не меняется. Storage/Worker: несовпадающий digest, истёкший ticket/lease, duplicate, cross-owner, отсутствие источников и восстановление.
- Import/identity: неоднозначная версия/кредиты, гостевые и основные релизы, разные placements, повтор, частичный импорт; не терять лайки, порядок и локальные файлы.
- Рекомендации: два профиля, без векторов, недоступный provider, независимые слоты, сбой не затирает прежний снимок.
- Auth/sync: повтор, чужой scope, offline/online, отзыв, истёкшая аренда, миграция и restore. Использовать synthetic fixtures, не скачивать защищённое аудио для CI.

## Визуальная приёмка UI

Проверять затронутый сценарий в живом приложении или Playwright с контролируемыми fixtures. Desktop широкий 1866×900 и узкий, Android 390/320 px, RU/EN, long names/empty/error/loading, scroll, keyboard/Back/touch, focus, reduced motion. Снять реальные скриншоты; не считать browser E2E подтверждением WebView или нативного транспорта. [Дизайн](UI_GUIDELINES.md).

## Смена Wi-Fi на M51 и Android-клиенте

После одноразового helper и debug APK с прежней подписью/TLS: подключиться по старой сети, перейти на вторую доверенную частную Wi-Fi, запустить playback/download, вернуться, перезапустить M51 и клиент. Проверить прежнюю pairing identity/сертификат, прямой Storage, отсутствие потери профиля. На старой сети без helper обычное прямое подключение остаётся работоспособным. [M51](server-migration.md).

Локальный CI/эмулятор не заменяет физические Windows/Android/Termux smoke-тесты; в отчёте явно указать, что не выполнено.
