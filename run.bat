@echo off
rem Запуск на Windows: двойной щелчок по run.bat
chcp 65001 >nul
cd /d "%~dp0"

where ffmpeg >nul 2>nul
if errorlevel 1 (
  echo Не найден ffmpeg. Установите: winget install Gyan.FFmpeg
  echo После установки закройте это окно и запустите run.bat снова.
  pause
  exit /b 1
)

if not exist .venv (
  echo Первый запуск: создаю окружение и ставлю зависимости, это займёт несколько минут...
  python -m venv .venv
  .venv\Scripts\python -m pip install --upgrade pip
  .venv\Scripts\pip install -r requirements.txt
)

rem Есть видеокарта NVIDIA — ставим CUDA-библиотеки (~1 ГБ, один раз), чтобы расшифровка шла на ней
where nvidia-smi >nul 2>nul
if not errorlevel 1 if not exist .venv\Lib\site-packages\nvidia\cudnn (
  echo Найдена видеокарта NVIDIA: ставлю CUDA-библиотеки для быстрой расшифровки, это займёт несколько минут...
  .venv\Scripts\pip install -r requirements-gpu.txt
)

.venv\Scripts\python app.py
pause
