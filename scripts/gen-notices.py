"""Собирает THIRD-PARTY-NOTICES.md: сторонние компоненты и их лицензии.

Список крейтов Rust берётся из `cargo metadata` (только зависимости, попадающие в exe).
Остальное описано вручную ниже: это то, что кладёт установщик или скачивает приложение.
Запуск из корня проекта: python scripts/gen-notices.py
"""

import json
import subprocess
import sys
from pathlib import Path

root = Path(__file__).resolve().parent.parent
out = root / "THIRD-PARTY-NOTICES.md"

meta = subprocess.run(
    ["cargo", "metadata", "--format-version", "1", "--locked"],
    cwd=root / "rust-app" / "src-tauri",
    capture_output=True,
    check=True,
)
data = json.loads(meta.stdout)
packages = {p["id"]: p for p in data["packages"]}
nodes = {n["id"]: n for n in data["resolve"]["nodes"]}
seen, stack = set(), [data["resolve"]["root"]]
while stack:
    pid = stack.pop()
    if pid in seen:
        continue
    seen.add(pid)
    for dep in nodes[pid]["deps"]:
        # Только обычные зависимости: без dev и build.
        if any(k["kind"] is None for k in dep["dep_kinds"]):
            stack.append(dep["pkg"])
crates = sorted(
    (packages[i] for i in seen if i != data["resolve"]["root"]),
    key=lambda p: (p["name"], p["version"]),
)

HEAD = """# Сторонние компоненты и лицензии

Программа «Расшифровка» работает на вашем компьютере: записи, расшифровки и вопросы никуда
не отправляются. Из сети она скачивает только модели и библиотеки, перечисленные ниже
(Hugging Face и GitHub), и только по вашему согласию на экране «Подготовка к работе».

Текст составлен по данным проектов-источников. Перед распространением установщика его
нужно сверить с актуальными условиями (см. раздел «Что проверить владельцу»).

## Входит в установщик

| Компонент | Версия | Лицензия | Где взять исходники |
|---|---|---|---|
| ffmpeg (сборка BtbN, без GPL-библиотек) | n8.1.3-24-g92611900bb | LGPL-3.0-or-later | https://git.ffmpeg.org/ffmpeg.git (коммит 92611900bb), скрипты сборки: https://github.com/BtbN/FFmpeg-Builds |
| ONNX Runtime | 1.2x (из sherpa-onnx 2.0.0) | MIT | https://github.com/microsoft/onnxruntime |
| sherpa-onnx | 2.0.0 | Apache-2.0 | https://github.com/k2-fsa/sherpa-onnx |
| Microsoft Visual C++ Runtime | 14.x | Microsoft Software License Terms (распространяемые файлы) | https://learn.microsoft.com/cpp/windows/redistributing-visual-cpp-files |
| Microsoft Edge WebView2 Runtime | устанавливается при необходимости | Microsoft Software License Terms | https://developer.microsoft.com/microsoft-edge/webview2 |
| whisper.cpp, ggml (внутри программы) | через whisper-rs 0.16.0 | MIT | https://github.com/ggml-org/whisper.cpp |

ffmpeg лежит отдельным файлом `ffmpeg.exe` рядом с программой, и вы можете заменить его своей
сборкой того же назначения. Текст лицензии: `ffmpeg-LICENSE.txt` в папке установки.

## Скачивается при первом запуске

| Компонент | Лицензия | Источник |
|---|---|---|
| Модели Whisper (ggml) small, medium, large-v3 | MIT (OpenAI Whisper) | https://huggingface.co/ggerganov/whisper.cpp |
| pyannote segmentation 3.0 (формат sherpa-onnx) | MIT | https://huggingface.co/csukuangfj/sherpa-onnx-pyannote-segmentation-3-0 (оригинал: https://huggingface.co/pyannote/segmentation-3.0) |
| 3D-Speaker CAM++ (zh, en) | Apache-2.0 (по данным проекта 3D-Speaker; репозиторий-зеркало лицензию не указывает) | https://huggingface.co/csukuangfj/speaker-embedding-models |
| paraphrase-multilingual-MiniLM-L12-v2 (ONNX, квантованная) | Apache-2.0 | https://huggingface.co/Qdrant/paraphrase-multilingual-MiniLM-L12-v2-onnx-Q |
| llama.cpp (llama-server), сборка b11882 | MIT | https://github.com/ggml-org/llama.cpp |
| Gemma 4 12B и E4B (QAT, GGUF от Unsloth) | Apache-2.0 (по карточке модели) | https://huggingface.co/unsloth/gemma-4-12B-it-qat-GGUF |
| Библиотеки NVIDIA CUDA 13.4 (cudart, cuBLAS, cuBLASLt) из архива релиза llama.cpp | NVIDIA CUDA Toolkit EULA, распространяемые файлы (Attachment A) | https://docs.nvidia.com/cuda/eula/ |

Модель Ollama, если вы выбрали её в настройках, берётся из вашей установки Ollama и
подчиняется её лицензии.

## Интерфейс

- Шрифт PT Sans Caption (ParaType), лицензия SIL Open Font License 1.1, текст лицензии в
  `rust-app/src/fonts/OFL.txt`. Источник: https://github.com/google/fonts/tree/main/ofl/ptsanscaption
- Иконки интерфейса — Lucide (https://lucide.dev, пакет lucide-static 1.61.0): лицензия ISC,
  © Lucide Icons and Contributors; часть иконок (arrow-up, check, chevron-down, chevron-left,
  chevron-up, download, music, plus, search, trash-2, x) происходит из проекта Feather, лицензия MIT,
  © Cole Bemis. Оба текста лицензий лежат в `rust-app/src/lucide/LICENSE`. Файлы SVG скопированы
  в `rust-app/src/lucide/` без изменений.
- Tauri 2 (MIT OR Apache-2.0), WebView2 в роли оболочки.

## Что проверить владельцу

1. Условия распространения cuBLAS (скачивается с GitHub релиза llama.cpp, а не из установщика):
   ссылка на NVIDIA CUDA Toolkit EULA проверена 27.10.2026 (страница открывается), условия приняты владельцем.
2. Для ffmpeg по LGPL ссылку на исходный код (коммит 92611900bb, https://git.ffmpeg.org/ffmpeg.git) и скрипты сборки (https://github.com/BtbN/FFmpeg-Builds/releases) нужно повторить в описании каждого релиза на GitHub рядом с установщиком.

## Библиотеки Rust, входящие в программу

Ниже — зависимости, которые попадают в `transcribe.exe` (без инструментов разработки).
Список создаётся скриптом `scripts/gen-notices.py`.

| Крейт | Версия | Лицензия |
|---|---|---|
"""

rows = []
for p in crates:
    lic = (p.get("license") or "см. репозиторий").replace("|", "/")
    rows.append(f"| {p['name']} | {p['version']} | {lic} |")

out.write_text(HEAD + "\n".join(rows) + "\n", encoding="utf-8")
print(f"{out.name}: {len(crates)} крейтов")
