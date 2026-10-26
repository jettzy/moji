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

## Что где лежит

- `rust-app/` — приложение (`src-tauri/` — Rust, `src/` — интерфейс).
- `primitives/`, `serega/` — дизайн-ресурсы.
- `data/`, `models/` — локальные данные, не коммитятся.
- `.claude/` — инструкции и harness для агентов.
