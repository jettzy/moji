# Включает проверку перед каждым коммитом: git берёт хуки из .githooks/ (меняет локальную настройку
# репозитория core.hooksPath). Отключить: git config --unset core.hooksPath
$root = (git rev-parse --show-toplevel).Trim()
git -C $root config core.hooksPath .githooks
Write-Host "Хуки включены: перед коммитом запускается scripts/check.ps1 -Staged."
