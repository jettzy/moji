---
name: ralph-loop
description: Ralph loop для PLAN.md. Берёт первую незавершённую включённую задачу из .claude/harness/tasks.json, делает её, проверяет и отмечает done. Вызывается по кругу из ralph.ps1 или вручную. Используй, когда нужно продвинуть план по этапам без ручного управления.
---

# Ralph loop

Один запуск скилла = одна итерация. Цикл держит скрипт `.claude/harness/ralph.ps1`,
а не память модели: каждая итерация начинается с чтения состояния из файла.

## Протокол итерации

1. Прочитать `.claude/harness/tasks.json`.
2. Выбрать первую задачу, у которой:
   - `enabled: true`,
   - `status` не `done`,
   - все `deps` имеют `status: done`.
   Если такой нет, а незавершённые задачи остались, это блокировка. Написать в `.claude/harness/blocked.md`, какие задачи и почему стоят, и выйти без `DONE`.
3. Поставить задаче `status: "in_progress"` и сделать её скиллом из поля `skill`
   (`.claude/skills/<skill>/SKILL.md`). Читать только нужный этап.
4. Проверка по полю `verify`:
   - `py_compile`: `.venv/Scripts/python.exe -m py_compile app.py` плюс все затронутые модули.
   - `pytest`: `.venv/Scripts/python.exe -m pytest -q`. Это же делает скилл `harness-verify`.
   Проверка должна пройти. Если не проходит, задача не `done`: исправить или вернуть `todo` с записью в `.claude/harness/notes.md`.
5. При успехе поставить `status: "done"` и дописать одну строку в `.claude/harness/notes.md`:
   дата, id, что сделано, какая проверка прошла. Изменение записать в `## [Unreleased]` в `CHANGELOG.md` по правилам [VERSIONING.md](../../../VERSIONING.md), `VERSION` не менять.
6. Если все включённые задачи `done`, вывести ровно строку `<promise>DONE</promise>`.
   Иначе завершить итерацию без неё. Скрипт запустит следующую.

## Правила

- За итерацию одна задача. Не переходить к следующей, пока текущая не проверена.
- Не трогать `enabled: false` задачи: этапы 3–5 включаются только пользователем.
- Не удалять исходные записи в `data/` и не править файлы в `models/`.
- Не коммитить и не пушить, если пользователь не попросил. Для задачи 2.1 `git init` допустим, коммит нет.
- Если задача требует решения пользователя (например, какой стеммер брать), записать вопрос в `blocked.md`, пометить задачу `blocked`, перейти к следующей независимой.
- Если уже пройдено 3 итерации подряд на одной задаче без прогресса, пометить её `blocked` и выйти.

Задачи и их связь с PLAN.md: `.claude/harness/tasks.json`.
Этапы: [stage-1-reliability](../stage-1-reliability/SKILL.md), [stage-2-dev-foundation](../stage-2-dev-foundation/SKILL.md), [stage-3-quality](../stage-3-quality/SKILL.md), [stage-4-ux](../stage-4-ux/SKILL.md), [stage-5-distribution](../stage-5-distribution/SKILL.md).
