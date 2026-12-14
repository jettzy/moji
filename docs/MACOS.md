# Сборка macOS

## Что получается

Workflow `.github/workflows/build-macos.yml` собирает отдельные DMG для Apple Silicon
(`macos-15`, `aarch64-apple-darwin`, whisper Metal) и Intel
(`macos-15-intel`, `x86_64-apple-darwin`, whisper CPU). Метки раннеров проверены по
[actions/runner-images](https://github.com/actions/runner-images#available-images).
Минимальная поддерживаемая система этой сборки — macOS 15.

Сборки запускаются для PR, вручную и при изменениях приложения в `main`.
Вкладка Actions → «Сборка macOS DMG» → конкретный запуск → Artifacts содержит
`moji-macos-<архитектура>-unsigned-<коммит>`. В ZIP находятся настоящий `.dmg`,
его SHA-256, исходники FFmpeg, конфигурация компиляции и результаты проверок.
Workflow не создаёт и не удаляет GitHub Releases и не затрагивает Windows-выпуск `build`.

**Это ad hoc подпись, не подпись Apple Developer ID. Нотариализации нет.**
Gatekeeper может заблокировать загруженное приложение. Для доверенной сборки используйте
системное разрешение запуска в «Системные настройки → Конфиденциальность и безопасность».
Глобально отключать Gatekeeper не нужно. Настоящее распространение с Developer ID
и нотариализацией требует отдельных сертификатов и учётных данных Apple.

## Локальный запуск

Нужен настоящий Mac соответствующей архитектуры, Xcode Command Line Tools, Rust stable,
Node.js 24, Python 3, CMake, Ninja и pkg-config. На Intel запускать нативный x64 shell,
на Apple Silicon — arm64 shell, не Rosetta. Версия приложения читается из `VERSION`.

```bash
xcode-select --install
brew install cmake ninja pkg-config
rustup toolchain install stable --profile minimal
bash scripts/build-macos.sh
```

Скрипт сам выполняет `npm ci`; отдельно устанавливать Homebrew ffmpeg не требуется.
Сборка создаёт `.macos-build/`, `rust-app/src-tauri/runtime-macos/` и
`artifacts/macos/`. Эти генерируемые каталоги не следует добавлять в git.
Повторная сборка очищает файлы только в `runtime-macos/` и заменяет свой DMG-layout;
Windows-каталог `runtime/` не меняется.

## Нативные зависимости

В `.app` executable лежит в `Contents/MacOS/moji`, а `ffmpeg`, библиотеки sherpa-onnx,
ONNX Runtime и их несистемные транзитивные зависимости — в `Contents/Resources/`.
Там же находятся `THIRD-PARTY-NOTICES.txt`, `ffmpeg-LICENSE.txt` и `ffmpeg-SOURCE.txt`.
`tauri.macos.conf.json` подключается Tauri автоматически. Windows-шаблоны `.exe`,
`.dll`, `.txt` вынесены без изменения в автоматически подключаемый
`tauri.windows.conf.json`; старые Windows-заглушки продолжают работать.

FFmpeg собирается из **того же закреплённого исходного коммита**, что указан для
Windows в `stage-runtime.ps1`:
[22b33bc19642b4bb46470fb06dd78706c07d8eb9](https://github.com/FFmpeg/FFmpeg/commit/22b33bc19642b4bb46470fb06dd78706c07d8eb9).
Сборка использует `--disable-gpl --disable-nonfree --enable-version3
--disable-autodetect`, с локально собранным статическим MP3-кодером LAME 3.100 (LGPL-2.0-or-later), без GPL-декодера mpglib и без внешних кодеков Homebrew. SHA-256 исходного архива LAME проверяется; его исходники, лицензии и скрипт пересборки также входят в артефакты. Отдельный FFmpeg распространяется
на LGPL-3.0-or-later; его можно заменить в Resources. Исходный архив и скрипт
`scripts/build-ffmpeg-macos.sh` позволяют воспроизвести его сборку.

`scripts/stage-runtime-macos.py` берёт реальные библиотеки, созданные зависимостями
Cargo, проверяет Mach-O через `lipo`, читает зависимости и LC_RPATH через `otool`,
рекурсивно собирает замыкание. Он сохраняет все dylib из каталога профиля sherpa,
включая библиотеки провайдеров, даже если на них нет прямой ссылки executable.
Системные `/usr/lib/` и `/System/Library/` остаются системными. Остальные ссылки
переписываются `install_name_tool` на `@loader_path`, ведущий к файлу внутри `.app`;
абсолютные LC_RPATH машины сборки удаляются. Отсутствующая библиотека, неоднозначное
имя с разным содержимым, неверная архитектура или оставшийся внешний путь — ошибка
сборки, а не повод молча пропустить файл. После каждой правки Mach-O ставится
ad hoc подпись; затем заново подписывается и проверяется целиком `.app`.
Metal-шейдеры whisper встраиваются в бинарник (`GGML_METAL_EMBED_LIBRARY=ON`).

## Проверки и ограничения

До формирования `.app` выполняются Rust-тесты библиотеки в release с теми же
CPU/Metal-флагами и preflight-проверка реальных Mach-O. Начальная сборка Tauri не
зависит от ещё не созданных dylib: в `runtime-macos/` заранее кладутся настоящие
уведомления о лицензиях; runtime staging выполняется после компиляции и до bundle.

DMG создаётся `hdiutil` **после** исправления путей и подписи. После `hdiutil verify`
образ монтируется read-only. Проверка запускает именно файлы из этого образа:
FFmpeg декодирует созданный тестом WAV, а executable Tauri должен оставаться живым
15 секунд без DYLD-подсказок и с системным PATH, из временного каталога вне дерева
исходников. Затем процесс останавливается и DMG отключается.

У приложения нет отдельного диагностического CLI: запуск GUI проверяет загрузчик
и раннюю инициализацию, но не поведение окна. Реальная транскрипция, модели, Metal
инференс, разрешения микрофона и ручная установка на чистый Mac требуют отдельной
проверки. Linux может выполнить только контрактные тесты и синтаксическую проверку;
он **не может подтвердить** успешную сборку DMG или запуск macOS-приложения.

```bash
node --test scripts/macos.test.mjs scripts/workflows.test.mjs
bash -n scripts/build-macos.sh scripts/build-ffmpeg-macos.sh
python3 -m py_compile scripts/stage-runtime-macos.py scripts/smoke-macos.py
```

Info.plist содержит описание запроса микрофона. Sandbox и hardened runtime сейчас
не включены, поэтому небезопасные исключения entitlements (JIT, отключение проверки
библиотек и прочие) не требуются и не добавлены.
