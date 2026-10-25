# Harness по PLAN.md

- `tasks.json` — задачи из PLAN.md. Поля: `id`, `stage`, `enabled`, `status` (`todo`, `in_progress`, `done`, `blocked`), `deps`, `skill`, `verify`.
- `notes.md` — журнал выполненных задач (создаётся ralph loop).
- `blocked.md` — вопросы, которые нужно решить пользователю.
- `ralph.ps1` — цикл: запускает `claude -p` с протоколом из `.claude/skills/ralph-loop/SKILL.md`, пока не получит `<promise>DONE</promise>` или не выйдет лимит итераций.

## Запуск

```bash
powershell -ExecutionPolicy Bypass -File .claude\harness\ralph.ps1 -MaxIterations 20
```

Включить этап: поставить `"enabled": true` задачам нужного этапа в `tasks.json`.
Этапы 3–5 выключены, потому что в PLAN.md они помечены «по потребности».

## Скиллы

| Скилл | Этап |
|---|---|
| `ralph-loop` | протокол итерации |
| `harness-verify` | проверка (компиляция, pytest) |
| `stage-1-reliability` | этап 1 |
| `stage-2-dev-foundation` | этап 2 |
| `stage-3-quality` | этап 3 |
| `stage-4-ux` | этап 4 |
| `stage-5-distribution` | этап 5 |
