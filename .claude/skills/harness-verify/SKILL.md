---
name: harness-verify
description: Проверка изменений Rust-приложения перед отметкой задачи готовой. cargo check, cargo test, сборка интерфейса. Используй после любой правки кода в рамках PLAN.md.
---

# Проверка

Запускать из корня проекта `E:\Загрузки\transcribe-app\transcribe-app`. Перед сборкой в PowerShell:

```powershell
$env:CARGO_TARGET_DIR = "C:\wt"
$env:LIBCLANG_PATH = "C:\Program Files\LLVM\bin"
$cu = "C:\Program Files\NVIDIA GPU Computing Toolkit\CUDA\v13.4"
$env:CUDA_PATH = $cu; $env:CUDA_PATH_V13_4 = $cu; $env:CudaToolkitDir = "$cu\"
$env:Path = "C:\Users\arx\.cargo\bin;C:\Program Files\CMake\bin;C:\Program Files\LLVM\bin;$cu\bin\x64;$env:Path"
```

Короткий `CARGO_TARGET_DIR` обязателен: длинные пути ломают MSBuild.

Виды проверки (поле `verify` задачи):

- `cargo_check`: `cargo check` в `rust-app/src-tauri`.
- `cargo_test`: `cargo check`, затем `cargo test` там же. Тесты `#[ignore]` не запускаются, это нормально, но сообщи об этом.
- `npm_build`: `npm run build` в `rust-app` (когда есть Vite, задача I1), плюс `cargo check`.
- `manual`: автоматической проверки нет. Сделать работу, описать, что проверено и что нет, пометить задачу `blocked` с вопросом в `blocked.md` для подтверждения.

Результат. Если проверка падает, вывести последние 30 строк вывода как есть и не отмечать задачу `done`.
Первая сборка с CUDA занимает около 6 минут, не обрывай её. Запускай в фоне и дожидайся.

Не угадывать результат: сообщать только то, что реально запущено.
