# Проверка проекта: тесты и сборка интерфейса, тесты Rust. Запуск без параметров проверяет всё;
# с -Staged (так её зовёт git-хук) только то, что затронуто в коммите.
#   scripts/check.ps1            всё
#   scripts/check.ps1 -Staged    по изменённым файлам коммита
#   scripts/check.ps1 -CpuOnly   Rust без CUDA (быстрее собирается, нужен на машине без CUDA Toolkit)
param([switch]$Staged, [switch]$CpuOnly)

$ErrorActionPreference = "Stop"
$root = (git rev-parse --show-toplevel).Trim()
Set-Location $root

if ($Staged) {
    $files = @(git diff --cached --name-only)
    $ui = [bool]($files | Where-Object { $_ -match '^(rust-app/(src/|scripts/|package|vite\.config)|primitives/|serega/)' })
    $rust = [bool]($files | Where-Object { $_ -match '^rust-app/src-tauri/(src/|Cargo|build\.rs|tauri\.conf|capabilities/)' })
    if (-not ($ui -or $rust)) { Write-Host "check: изменения не затрагивают код, проверять нечего."; exit 0 }
} else {
    $ui = $true
    $rust = $true
}

function Step($title, [scriptblock]$body) {
    Write-Host "check: $title"
    # Программы пишут ход работы в stderr; это не ошибка, судим по коду выхода.
    $old = $ErrorActionPreference
    $ErrorActionPreference = "Continue"
    $global:LASTEXITCODE = 0
    & $body 2>&1 | ForEach-Object { "$_" } | Write-Host
    $code = $LASTEXITCODE
    $ErrorActionPreference = $old
    if ($code -ne 0) { Write-Host "check: ПРОВАЛ: $title (код $code)"; exit 1 }
}

if ($ui) {
    Push-Location (Join-Path $root "rust-app")
    if (-not (Test-Path "node_modules")) { Step "npm ci" { npm ci } }
    Step "интерфейс: тесты и сборка (npm run check)" { npm run check }
    Pop-Location
}

if ($rust) {
    # Окружение для сборки (CLAUDE.md): короткий каталог сборки, CUDA, clang, cmake.
    if (-not $env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR = "C:\wt" }
    $cudaRoot = "C:\Program Files\NVIDIA GPU Computing Toolkit\CUDA"
    $cuda = if (Test-Path $cudaRoot) { Get-ChildItem $cudaRoot -Directory | Sort-Object Name -Descending | Select-Object -First 1 } else { $null }
    $features = @()
    if ($cuda -and -not $CpuOnly) {
        $env:CUDA_PATH = $cuda.FullName
        $env:CudaToolkitDir = $cuda.FullName
        Set-Item -Path ("Env:CUDA_PATH_" + ($cuda.Name -replace '\.', '_').ToUpper()) -Value $cuda.FullName
        $env:PATH = "$($cuda.FullName)\bin\x64;$($cuda.FullName)\bin;$env:PATH"
    } else {
        $features = @("--no-default-features")
    }
    if (-not $env:LIBCLANG_PATH -and (Test-Path "C:\Program Files\LLVM\bin")) { $env:LIBCLANG_PATH = "C:\Program Files\LLVM\bin" }
    foreach ($dir in @("$env:USERPROFILE\.cargo\bin", "C:\Program Files\CMake\bin")) {
        if ((Test-Path $dir) -and ($env:PATH -notlike "*$dir*")) { $env:PATH = "$dir;$env:PATH" }
    }
    Push-Location (Join-Path $root "rust-app/src-tauri")
    Step "Rust: cargo test --lib $($features -join ' ')" { cargo test --lib @features }
    Pop-Location
}

Write-Host "check: всё в порядке."
