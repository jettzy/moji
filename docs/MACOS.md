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

## Intel: ONNX Runtime из исходников

Для Intel `scripts/build-macos.sh` дополнительно вызывает
`scripts/build-onnx-macos.sh`. Версии Rust/npm не меняются, семантический поиск
остаётся включён. Закреплённый в `Cargo.lock` **ort-sys 2.0.0-rc.15** использует
**ONNX Runtime 1.31.0**: это проверяется по `build/download/dist.tsv` настоящего
crate, SHA-256 которого сверяется с `Cargo.lock`. В этой таблице нет Intel macOS
prebuilt. Поэтому используется официальный исходный тег
[`v1.31.0`](https://github.com/microsoft/onnxruntime/tree/402979ac1bef89dcd55add41eaa7277c407599eb),
зафиксированный коммитом `402979ac1bef89dcd55add41eaa7277c407599eb`; несовпадение
тега/версии приводит к ошибке, не к молчаливому downgrade.

Нужен **настоящий Intel Mac**, Python **3.11+**, CMake **3.28+**, Ninja и Apple
Clang. Rosetta/cross-build не поддерживаются этим скриптом. Он получает recursive
submodules и запускает официальный `tools/ci_build/build.py --update --build
--config Release --osx_arch x86_64` с Ninja. Собирается полноценный CPU backend,
без reduced/minimal ops, shared ORT, CoreML/WebGPU, telemetry и upstream unit tests.
Отдельный venv устанавливает `flatbuffers` (пакет из официальных Python
requirements); весь wheel/pybind requirements с NumPy/ONNX здесь не нужен,
поскольку Python API и wheel не собираются. Cargo-тесты самого приложения
по-прежнему запускаются без исключения поиска. Число C++ build jobs по умолчанию —
3, можно задать `ONNX_BUILD_JOBS`.

Сохраняется оригинальная структура static archives и `_deps` от Ninja.
`ORT_LIB_PATH` и `ORT_LIB_LOCATION` оба указывают на
`.macos-build/onnxruntime/build/Release`, `ORT_LIB_PROFILE` **пустой**:
передача `Release` повторно заставляет первую ветвь `ort-sys` искать зависимости
в неверных `_deps/*-build/Release`. `ORT_PREFER_DYNAMIC_LINK=0` и
`ORT_SKIP_DOWNLOAD=1` исключают fallback на другой runtime. Линковочные директивы
для архивов ONNX/protobuf/Abseil/re2/cpuinfo и системных frameworks выдаёт настоящий
`build.rs` закреплённого `ort-sys`, а не вручную составленный список.

Перед Tauri отдельный Rust consumer этого же crate должен реально слинковаться,
подтвердить версию `1.31.0`, CPU provider и создание сессии из upstream
`mul_1.onnx`; `lipo` проверяет x86_64, а `otool -L` — отсутствие ONNX dylib.
Только после этого создаётся `onnxruntime/ort-env.sh`. Статическая линковка
fastembed не добавляет второй `libonnxruntime*.dylib` рядом с собственным runtime
sherpa-onnx; **старый dylib sherpa не используется как замена ORT для fastembed**.
Пути/подпись и совместный запуск с sherpa всё равно проверяются общим native
preflight и smoke из DMG. ARM-ветка этим путём не затронута.

Конфигурация, submodule revisions, CMakeCache и результаты probe сохраняются в
`artifacts/macos/onnxruntime/`; при ошибке туда копируются уже доступные логи.
Checkout и полные build outputs остаются в `.macos-build/onnxruntime/`.
Диагностика, доступная и на Linux:

```bash
bash scripts/build-onnx-macos.sh --print-config
bash scripts/build-onnx-macos.sh --fetch-only
python3 -m unittest scripts/test_onnx_macos.py -v
# Дополнительный harness настоящего build.rs и typecheck probe:
ONNX_ORT_SYS_SOURCE="$PWD/.macos-build/onnxruntime/crate/ort-sys-2.0.0-rc.15" \
  python3 -m unittest scripts/test_onnx_macos.py -v
```

`--fetch-only` действительно получает и проверяет исходники, но **не доказывает
успешную нативную сборку**. Linux harness проверяет emit/link-контракт на явно
тестовых archive fixtures и типы C API без линковки, не Mach-O. Intel source-build,
совместимость inference fastembed/sherpa и Intel DMG требуют отдельного зелёного
нативного запуска; результаты ARM нельзя считать проверкой Intel.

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
