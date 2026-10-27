# Расшифровка записи и вопросы по ней

Десктопное приложение для Windows: загружаете аудио или видео, оно расшифровывает речь на вашем компьютере.
Потом можно задавать вопросы по записи. В ответ приходят отрезки, где об этом говорят, и краткий текстовый ответ.
Записи никуда не отправляются.

Приложение в разработке. План и состояние этапов: [PLAN.md](PLAN.md). Python-версия удалена, она сохранена в истории git (коммит `d2d1f30`).

## Стек

Tauri 2, Rust, whisper-rs (расшифровка, GPU и CPU), sherpa-onnx (говорящие), fastembed-rs и BM25 (поиск), llama-server из llama.cpp (ответы), ffmpeg (звук), интерфейс на Vite и vanilla JS.

## Что нужно для сборки (Windows)

- Rust (MSVC), CMake, LLVM, Visual Studio Build Tools с C++, Node.js.
- CUDA Toolkit для сборки с GPU.
- ffmpeg в PATH или рядом с приложением.

Сборка падает на длинных путях (MSBuild, лимит 260 символов). Задайте короткий каталог сборки: `$env:CARGO_TARGET_DIR = "C:\wt"`.

## Запуск

```powershell
cd rust-app
npm install
npm run tauri dev
```

## Установщик (Windows)

```powershell
$env:CARGO_TARGET_DIR = "C:\wt"
cd rust-app\src-tauri
cargo build --release
cd ..\..
.\scripts\stage-runtime.ps1            # ffmpeg (LGPL), DLL sherpa-onnx, CUDA, VC++ в src-tauri/runtime
cd rust-app
npm run tauri build -- --bundles nsis
```

Все шаги одной командой: `.\scripts\build-installer.ps1` (после неё установщик в `C:\wt\release\bundle\nsis\`).

### Подпись

```powershell
.\scripts\setup-signing.ps1 -Thumbprint <отпечаток купленного сертификата>   # или -SelfSigned для проверки цепочки
.\scripts\build-installer.ps1 -Sign
```

Самоподписанный сертификат создаёт корректную подпись, но Windows ему не доверяет и предупреждение SmartScreen остаётся. Чтобы оно исчезло, нужен сертификат удостоверяющего центра (OV или EV) или служба подписи вроде Azure Trusted Signing; тогда в `setup-signing.ps1` указывается его отпечаток. Закрытый ключ остаётся в хранилище Windows, в репозиторий ничего секретного не попадает.

Установщик появится в `C:\wt\release\bundle\nsis\`. Он ставится без прав администратора и кладёт рядом с exe всё из `src-tauri/runtime/`. Модели, `llama-server`, языковая модель и библиотеки CUDA (cuBLAS, 550 МБ) в установщик не входят: приложение скачивает их при первом запуске (экран «Подготовка к работе»). Без CUDA exe запускается и считает на процессоре. Положить cuBLAS в установщик можно ключом `-WithCuda` у скрипта. CPU-сборка без CUDA совсем: `cargo build --release --no-default-features`.

## Что где лежит

- `rust-app/` — приложение (`src-tauri/` — Rust, `src/` — интерфейс).
- `primitives/`, `serega/` — дизайн-ресурсы.
- `data/`, `models/` — локальные данные, не коммитятся.
- `.claude/` — инструкции и harness для агентов.

## Лицензия

MIT, см. [LICENSE](LICENSE): программу можно свободно использовать и изменять, но в копиях нужно сохранять указание автора. Лицензии сторонних компонентов: [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md).
