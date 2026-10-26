# Harness по PLAN.md

- `tasks.json` — задачи из PLAN.md (Rust-приложение). Поля: `id` (как пункт этапа, например `B1`), `stage`, `enabled`, `status` (`todo`, `in_progress`, `done`, `blocked`), `deps`, `skill`, `verify` (`cargo_check`, `cargo_test`, `npm_build`, `manual`).
- `notes.md` — журнал выполненных задач (создаётся ralph loop).
- `blocked.md` — вопросы, которые нужно решить пользователю.
- `ralph.ps1` — цикл: запускает `claude -p` с протоколом из `.claude/skills/ralph-loop/SKILL.md`, пока не получит `<promise>DONE</promise>` или не выйдет лимит итераций.

## Запуск

```bash
powershell -ExecutionPolicy Bypass -File .claude\harness\ralph.ps1 -MaxIterations 20
```

Одна задача: добавить `-Only B1`.

Включить этап: поставить `"enabled": true` задачам нужного этапа в `tasks.json`.
Сейчас включены B, C, D. Этапы E–J выключены: они зависят от результата D, а E (диаризация) ещё и условный.
Задачи с `verify: manual` цикл не закрывает сам: он ставит `blocked` и ждёт подтверждения.

## Скиллы

| Скилл | Назначение |
|---|---|
| `ralph-loop` | протокол итерации |
| `harness-verify` | проверка (cargo check/test, npm build, окружение сборки) |
| `rust-stages` | пошаговые указания по этапам B–J |
