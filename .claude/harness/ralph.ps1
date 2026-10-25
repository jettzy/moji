# Ralph loop: повторяет задачу из PLAN.md, пока все включённые задачи не готовы.
# Запуск из корня проекта: powershell -ExecutionPolicy Bypass -File .claude\harness\ralph.ps1 -MaxIterations 20
param(
    [int]$MaxIterations = 20
)

$ErrorActionPreference = 'Stop'
$root = Resolve-Path (Join-Path $PSScriptRoot '..\..')
$tasksPath = Join-Path $PSScriptRoot 'tasks.json'
$logDir = Join-Path $root 'data'
New-Item -ItemType Directory -Force -Path $logDir | Out-Null
$logPath = Join-Path $logDir 'ralph.log'

$prompt = 'Выполни одну итерацию ralph loop. Прочитай .claude/skills/ralph-loop/SKILL.md и следуй протоколу. Выведи <promise>DONE</promise> только если все включённые задачи готовы.'

function Get-OpenTasks {
    $data = Get-Content -Raw -Encoding utf8 $tasksPath | ConvertFrom-Json
    return @($data.tasks | Where-Object { $_.enabled -and $_.status -ne 'done' })
}

Set-Location $root

for ($i = 1; $i -le $MaxIterations; $i++) {
    $open = Get-OpenTasks
    if ($open.Count -eq 0) {
        Add-Content -Encoding utf8 $logPath "[$(Get-Date -Format s)] все включённые задачи готовы"
        Write-Host 'Все включённые задачи готовы.'
        exit 0
    }

    Write-Host "Итерация $i из $MaxIterations. Открыто: $($open.Count). Следующая: $($open[0].id) $($open[0].title)"
    Add-Content -Encoding utf8 $logPath "[$(Get-Date -Format s)] итерация $i, задача $($open[0].id)"

    $output = & claude -p $prompt --permission-mode acceptEdits 2>&1 | Out-String
    Add-Content -Encoding utf8 $logPath $output
    Write-Host $output

    if ($output -match '<promise>DONE</promise>') {
        Write-Host 'Получен сигнал DONE.'
        exit 0
    }

    # Если осталось только заблокированное, цикл дальше не поможет.
    $runnable = @(Get-OpenTasks | Where-Object { $_.status -ne 'blocked' })
    if ($runnable.Count -eq 0) {
        Write-Host 'Осталось только заблокированное. Смотри blocked.md.'
        exit 2
    }
}

Write-Host "Лимит итераций ($MaxIterations) исчерпан. Смотри .claude/harness/notes.md и blocked.md."
exit 1
