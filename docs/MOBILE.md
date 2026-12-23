# MeowWave Mobile

Целевая спецификация Android. ANDROID-01 добавляет отдельный Tauri/Gradle target и нативный экран проверки; полная приёмка APK/T-10 и следующие этапы остаются в [дорожной карте](ROADMAP.md#ближайшие-шаги).

**REQUIRED.** Подписанный самостоятельный Android APK, общий Vue frontend. Работает на экране блокировки, реагирует на кнопки Bluetooth и системные команды, при звонке соблюдает audio focus, восстанавливает очередь и состояние. База и основной кеш размещаются в app-specific storage; импорт внешнего файла через SAF. Адрес сервера меняется в настройках без потери локальной библиотеки, профиля и пользовательских данных ([ADR-22](DECISIONS.md)). Утверждено ADR-29: minSdk 29 (Android 10), Samsung Galaxy A51 — тестовый клиент, Tauri 2 и системный Android System WebView. Фактические Android/API, ABI и версия WebView фиксируются в T-10; minSdk проверяется на API 29. Автоматическая синхронизация при доступном сервере; Android не содержит весов или runtime нейросети (ADR-27).

**REQUIRED (ADR-29).** Media3 ExoPlayer внутри `MediaSessionService` владеет очередью, текущим треком и checkpoint, Activity подключается через `MediaController`. Разрешения сервиса и type mediaPlayback задаются в manifest. Системное восстановление реагирует на явный запрос пользователя, произвольный автозапуск после boot не входит в контракт. При transient audio focus — pause/duck согласно типу потери; permanent loss прекращает текущий autoplay. `ACTION_AUDIO_BECOMING_NOISY` при разрыве вывода ставит паузу. Состояние queue/play events хранится вне WebView, защищается одним writer или транзакционным IPC. Экранный плеер переподписывается при resume и использует snapshot + seq.

WorkManager для отложенных задач и Wi-Fi constraints, пользовательская длительная передача — только поддерживаемый native путь на соответствующем API. Ограничения Android на время и запуск worker зависят от targetSdk/OS/OEM. Force stop, принудительное управление батареей и потерю SAF обрабатывать с видимым статусом. Использовать safe-area от системных insets и тестировать Android Back, клавиатуру, ротацию, edge-to-edge, TalkBack. Не помещать долгий JavaScript-таймер или fetch из WebView в критический runtime path. [Media3](https://developer.android.com/media/media3/session/background-playback), [Tauri Mobile Plugin](https://v2.tauri.app/develop/plugins/develop-mobile/).

## Android v1: сеть, роли и продуктовые границы (ADR-32)

**REQUIRED.** [План этапов](ANDROID_PLAN.md) и [Ambient Glass](UI_MOBILE.md) уточняют ADR-29. Для воспроизведения и загрузки используется только проверенный локальный файл либо готовый объект Storage через scoped read-ticket. Сетевое аудио Android никогда не идёт напрямую от внешнего провайдера и не проксируется центральным Server. Каталожные метаданные, поиск, личная синхронизация и рекомендации используют существующий API Server; запись не исключается из поиска лишь из-за отсутствия аудио. При недоступности Storage локальные треки играют; отсутствующий файл отображается как недоступный/ожидающий Storage. Android не запускает внешний поиск аудио, браузерные загрузчики или локальные нейромодели.

Явное скачивание и разрешённая автозагрузка создают идемпотентное намерение пополнения в рамках существующей политики; когда объект ready, нативный worker скачивает напрямую, проверяет размер/формат/digest и транзакционно публикует локальную копию. Если Storage выключен, пополнение запрещено или нет совместимого источника, показывать причину и retry, не переключаться на провайдера. Временное стриминговое кеширование ограничено квотой и не объявляется скачанным. Улучшение качества (если поддержано общим механизмом) — только готовая строго лучшая копия Storage; старый файл сохраняется до успешной проверки и замены.

На Android нет admin-only экранов или API-возможностей: даже владелец с ролью admin использует обычные личные функции. Все привилегированные действия требуют на Server роль и допустимую desktop-сессию; не полагаться на скрытие кнопок или параметр platform от запроса. Административная роль аккаунта не меняется при добавлении телефона. Android v1 не отображает и не вызывает «Мою волну». Радио, Микс дня и другие доступные персональные подборки остаются.

Подключение телефона к своему существующему аккаунту: QR из Windows → Настройки → Аккаунт → Устройства → Добавить устройство; на телефоне сканирование на экране входа. Обычный вход и изменение endpoint сохраняются. [Протокол pairing](AUTH.md#подключение-android-по-qr-новое-устройство).


## ANDROID-01: сборка и проверка основания

Пакет `app.meowwave.client`, minSdk 29, compile/targetSdk 36 ([требования Android](https://developer.android.com/google/play/requirements/target-sdk)), JDK 21, NDK 28.2.13676358, Android SDK Build Tools 36.0.0, Rust 1.100.1, Gradle wrapper 9.9.2 с SHA-256. Нужны Node 24, Android SDK и Rust targets aarch64-linux-android (телефон) / x86_64-linux-android (эмулятор). Используется штатный Gradle debug signing; персональные ключи и пароли не включаются в Git. На GitHub Actions APK доступны в artifact `meowwave-android-debug-<SHA>`; сборки разных CI-run могут иметь разные debug-сертификаты, поэтому для последующих обновлений с сохранением данных понадобится постоянный ключ подписи.

На Windows после установки Android Studio/SDK и NDK выберите пути реальной установки:

```powershell
$env:ANDROID_HOME = "$env:LOCALAPPDATA\Android\Sdk"
$env:NDK_HOME = "$env:ANDROID_HOME\ndk\28.2.13676358"
rustup toolchain install 1.100.1 --profile minimal
rustup target add --toolchain 1.100.1 aarch64-linux-android x86_64-linux-android
$env:RUSTUP_TOOLCHAIN = "1.100.1"
cd apps/client
npm ci
npm run tauri -- android build --ci --debug --apk --target aarch64 --split-per-abi
```

Проект Gradle уже в Git, повторный `android init` не требуется. APK находятся в `src-tauri/gen/android/app/build/outputs/apk/`. На Android 10+ установить arm64 APK; проверить экран с фактическим runtime и архитектурой, выход/повторный запуск и отсутствие пересечения системных панелей. Для API/ABI/WebView: `adb logcat -s MeowWaveRuntime`. Системные insets обрабатываются MainActivity, данные проверяются реальной записью/чтением временного файла в app-specific storage без записи секретов или вывода пути. Android ACL пока разрешает только `native_runtime`; десктопные обработчики и зависимости не компилируются в мобильный target. Запуск логина/QR, синхронизации, Media3, WorkManager и сетевого доступа к Storage ещё не реализован.

`client-android-apk` проверяет APK обеих ABI через apksigner/aapt и запускает x86_64 на API 29; экран должен сообщить, что native runtime и приватное хранилище готовы. Chromium-тесты мобильного режима отдельно проверяют RU/EN, ошибки и повтор. Android-сборка Vite отдельно транспилируется для Chromium 74 (штатный WebView образа API 29), desktop target не меняется. При диагностике запуска проверяются также сообщения Chromium и фактическое дерево доступности. Браузерная проверка не заменяет APK или Galaxy A51.
