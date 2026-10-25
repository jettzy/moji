#!/usr/bin/env bash
# Запуск на macOS / Linux: ./run.sh
set -e
cd "$(dirname "$0")"

if ! command -v ffmpeg >/dev/null 2>&1; then
  echo "Не найден ffmpeg. Установите его:"
  echo "  macOS:  brew install ffmpeg"
  echo "  Ubuntu: sudo apt install ffmpeg"
  exit 1
fi

if [ ! -d .venv ]; then
  echo "Первый запуск: создаю окружение и ставлю зависимости (несколько минут)..."
  python3 -m venv .venv
  .venv/bin/pip install --upgrade pip
  .venv/bin/pip install -r requirements.txt
fi

.venv/bin/python app.py
