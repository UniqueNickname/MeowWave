# Архитектура MeowWave

Windows/Android ↔ HTTPS REST ↔ Server ↔ SQLite. Клиенты напрямую ↔ Storage; Server координирует Storage и внешний Download Worker, Worker передаёт проверенные байты Storage. Server опрашивает каталоги метаданных, Storage/Worker — разрешённые источники аудио.

- Server — модульный монолит Axum/Tokio/SQLite. apps/server/src/app.rs собирает router; auth владеет сессиями; storage_coordination — реестр, leases и tickets; preferences — настройки; scheduler, operations, backups/restore — фон, квитанции, снимки. Один экземпляр каталога.
- apps/storage владеет постоянными аудио/обложками/текстами, временным онлайн-кешем и раздачей. Встроенный worker или внешний audio-only Worker выполняет поиск; внешний узел передаёт байты основному Storage, который повторно проверяет и публикует. Server никогда не проксирует аудиобайты.
- apps/client: Vue 3, TypeScript, Vite, Pinia, hash router, FSD. Windows — Tauri 2/WebView2 и нативный Rust; Android — Tauri/System WebView + Kotlin Media3, WorkManager, Keystore. WebView не хранит токены и не владеет файловыми операциями или воспроизведением.
- packages/native-music — общие адаптеры и идентичность; packages/api-client — типизированный API. Изменения REST отражаются в OpenAPI, IPC — в реестрах и capabilities. Миграции — фактический контракт БД.
- Windows анализирует только готовые постоянные файлы допущенного профиля; Server хранит общий вектор, Android и Storage не запускают inference.
- Server/Storage совместно или раздельно, стабильные IDs, переносимость без привязки к IP/телефону. Linux x64/ARM64 и Windows; на M51 — Debian через Termux. TLS и доставка являются слоем развёртывания.
- Неподтверждённый кандидат из каталога не равен канонической записи, готовому файлу или пользовательскому намерению. Метаданные не создают заказ загрузки.

[Инварианты](BUSINESS_RULES.md) · [доверие](SECURITY.md) · [Storage](SHARED_STORAGE.md) · [развёртывание](DEPLOYMENT.md).
