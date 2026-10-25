---
name: stage-2-dev-foundation
description: Этап 2 PLAN.md, разработка. git init и .gitignore, тесты pytest на короткий файл с моделью tiny, разбиение app.py на модули storage, search, transcribe, answer, web. Используй для задач 2.1–2.3.
---

# Этап 2. Основа для разработки

## 2.1 Git и .gitignore
- `git init` в корне, если `.git` нет.
- `.gitignore`: `.venv/`, `data/`, `models/`, `__pycache__/`, `*.pyc`, `.pytest_cache/`.
- Не делать первый коммит: пользователь решит сам.

## 2.2 Тесты pytest
- Папка `tests/`, `conftest.py` с фикстурой клиента Flask и временной папкой `data/`.
- Тестовый звук: короткий файл, сгенерированный в фикстуре (ffmpeg, несколько секунд тишины с тоном), а не из чужих источников.
- Покрыть:
  - нарезку на окна (`make_chunks`),
  - поиск (`bm25`, `stems`, `search`) на синтетическом индексе,
  - сборку ответа (`extractive_answer`),
  - API: загрузка, статус очереди, удаление (`/upload`, `/recordings`, `/recordings/<id>` DELETE).
- Для API-теста модель `tiny` (`fetch_model` один раз). Если модели нет и нет сети, пометить тест `skip` с причиной, не падать.

## 2.3 Разбить app.py
- Модули: `storage.py` (meta, rec_dir, read_meta, write_meta, update_meta), `search.py` (stems, bm25, make_chunks, refine, search, embedder), `transcribe.py` (whisper, process, load_pcm, run, worker), `answer.py` (llm_answer, extractive_answer, ollama_info), `web.py` (Flask routes и `app`).
- `app.py` остаётся точкой входа и импортирует `web.app`. Поведение не меняется.
- Перед разбиением тесты из 2.2 должны проходить. После разбиения они проходят без правок в тестах.
- Глобальное состояние очереди вынести в один модуль, не дублировать.

Проверка: `harness-verify`.
