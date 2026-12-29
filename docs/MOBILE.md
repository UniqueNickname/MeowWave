# Android

Отдельный Tauri/Gradle target и общий Vue UI. Android 10+; нативные Media3/MediaSessionService, WorkManager, Keystore, app-specific SQLite и файлы. Поддержка lockscreen, Bluetooth, audio focus и восстановления очереди. Аккаунт через обычный вход/QR; нет серверской админки или модели анализа. Аудио только из готового Storage/локальной копии. Явная загрузка может передать локальные предпочтения источников Worker. При offline не терять медиатеку или outbox.

## Сборка, установка и обновление

Пакет `app.meowwave.client`, minSdk 29, compile/targetSdk 36 ([требования Android](https://developer.android.com/google/play/requirements/target-sdk)), JDK 21, NDK 28.2.13676358, Android SDK Build Tools 36.0.0, Rust 1.100.1, Gradle wrapper 9.9.2 с SHA-256. Нужны Node 24, Android SDK и Rust targets aarch64-linux-android (телефон) / x86_64-linux-android (эмулятор). Используется штатный Gradle debug signing; персональные ключи и пароли не включаются в Git. На GitHub Actions APK доступны в artifact `meowwave-android-debug-<SHA>`; сборки разных CI-run могут иметь разные debug-сертификаты, поэтому для последующих обновлений с сохранением данных понадобится постоянный ключ подписи.

CI использует временный debug signer. Перед первым входом на своём телефоне нужно выбрать **один постоянный локальный тестовый ключ**, иначе Android не примет обновление с другим сертификатом. Для Windows (JDK 21, SDK Build Tools 36.0.0) скачайте arm64 APK из CI и выполните из репозитория:

    .\scripts\android-sign-test-apk.ps1 -Apk "C:\path\meowwave-arm64.apk"

Скрипт один раз создаёт отдельный локальный debug keystore в `$HOME\.android\meowwave-test.keystore`, подписывает копию `*.local-signed.apk` и проверяет её сертификат. Используйте именно эту копию для первого входа и всех последующих обновлений; оригинальный APK не изменяется. Не удаляйте локальный ключ, не загружайте его в Git или артефакты. Если установлен APK первого тестового каркаса с другим сертификатом, Android потребует его удалить перед первым входом; **не удаляйте приложение с уже нужным профилем**. Для публичного выпуска используйте отдельную постоянную release-подпись.

Если ранее устанавливался APK, подписанный через `scripts/android-sign-test-apk.ps1`, используйте **тот же** скрипт для release candidate. Он подпишет неотладочную сборку прежним постоянным тестовым сертификатом; это частная сборка для владельца, а не ключ публичного выпуска. Установите поверх существующей версии и не удаляйте приложение при несовпадении сертификатов. При ошибке сначала определите, каким ключом был подписан установленный APK.

Для первой отдельной release-установки (не для обновления уже подписанного другим ключом APK) создайте и сохраните ключ один раз:

    keytool -genkeypair -keystore "$HOME\.android\meowwave-release.p12" -storetype PKCS12 -alias meowwave-release -keyalg RSA -keysize 3072 -validity 10000 -dname "CN=MeowWave Release"

    .\scripts\android-sign-release-apk.ps1 -Apk "C:\path\phone-candidate.apk" -Keystore "$HOME\.android\meowwave-release.p12" -Alias meowwave-release

Сохраните SHA-256 сертификата из вывода. Каждый последующий APK того же пакета должен иметь тот же сертификат и не меньший versionCode; для публичных версий versionCode увеличивается. Не загружайте keystore/пароль в Git или CI. APK можно установить штатным установщиком Android или через `adb install -r путь-к-подписанному.apk` при включённой отладке USB. Не применяйте `adb uninstall`, очистку данных или экспорт закрытых файлов приложения для обновления.

Из корня: .\meowwave.cmd build-apk (debug ARM64), .\meowwave.cmd build-apk release (кандидат для подписи). Только клиент; не перезапускает Server/Storage. Android SDK/NDK указываются через окружение либо Android Studio. Debug включает публичный сертификат из локальной папки %LOCALAPPDATA%\MeowWave\deploy\m51-debug, если настроена; release не включает. Приватный TLS-ключ остаётся на Server. Подпись APK не равна TLS-доверию.

Для смены Wi-Fi у ранее спаренных устройств нужен отдельный одноразовый LAN-helper на M51 ([инструкция](server-migration.md#обнаружение-m51-при-смене-wi-fi)); обычная работа по прежнему адресу не требует его. Не использовать динамическую схему на недоверенной сети.

## Приёмка

CI запускает эмулятор API 29 (native restart/Keystore/SQLite/Media3/downloads/WorkManager, UI 320/390 px, non-debug upgrade). Chromium E2E не заменяет native smoke. На физическом устройстве отдельно проверить установку поверх прежнего APK, QR, офлайн при закрытом экране, Bluetooth/звонок, прерывание загрузки/повтор, изменение Wi-Fi и перезапуск телефона M51. Не считать CI доказательством работы на физическом телефоне.
