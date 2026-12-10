# Собирает в rust-app/src-tauri/runtime/ всё, что установщик кладёт рядом с exe (PLAN J1, J2):
# ffmpeg.exe (LGPL-сборка), DLL sherpa-onnx, runtime CUDA и VC++.
# Запуск (перед `npm run tauri build`, после `cargo build --release`):
#   powershell -ExecutionPolicy Bypass -File scripts/stage-runtime.ps1
# Параметры:
#   -WithCuda        положить в установщик cuBLAS (+550 МБ). По умолчанию их скачивает
#                    приложение при первом запуске (раздел «Подготовка к работе»)
#   -FfmpegZip PATH  взять уже скачанный архив вместо загрузки (проверяется та же сумма)
#   -TargetDir PATH  каталог сборки cargo (по умолчанию $env:CARGO_TARGET_DIR)

param(
    [switch]$WithCuda,
    [string]$FfmpegZip = "",
    [string]$Profile = "release",
    [string]$TargetDir = $env:CARGO_TARGET_DIR,
    [string]$CudaBin = ""
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
$runtime = Join-Path $root "rust-app\src-tauri\runtime"
$cache = Join-Path $env:LOCALAPPDATA "transcribe-build-cache"

# ffmpeg: LGPL-сборка BtbN без GPL-библиотек. Версия закреплена адресом и суммой.
$ffmpegName = "ffmpeg-n8.1.4-18-g22b33bc196-win64-lgpl-8.1"
$ffmpegUrl = "https://github.com/FFmpeg-Builds/FFmpeg-Builds/releases/download/autobuild-2026-12-10-15-30/$ffmpegName.zip"
$ffmpegSha = "a00f68c60228cd7ba35e2d6b0be4123b81e073c4108b8e4672a1b329ef344a13"

if (-not $TargetDir) { throw "Укажите -TargetDir или задайте CARGO_TARGET_DIR (каталог сборки cargo)." }
$bin = Join-Path $TargetDir $Profile
if (-not ((Test-Path (Join-Path $bin "rust-app.exe")) -or (Test-Path (Join-Path $bin "moji.exe")))) { throw "Нет exe в ${bin}: сначала cargo build --$Profile или tauri build." }

New-Item -ItemType Directory -Force $runtime, $cache | Out-Null
Get-ChildItem $runtime -File | Where-Object { $_.Name -notin @(".gitignore", "README.md") } | Remove-Item -Force

# --- ffmpeg ---
if (-not $FfmpegZip) {
    $FfmpegZip = Join-Path $cache "$ffmpegName.zip"
    if (-not (Test-Path $FfmpegZip)) {
        Write-Host "Скачиваю ffmpeg (около 170 МБ)..."
        Invoke-WebRequest -Uri $ffmpegUrl -OutFile "$FfmpegZip.part"
        Move-Item "$FfmpegZip.part" $FfmpegZip
    }
}
$actual = (Get-FileHash $FfmpegZip -Algorithm SHA256).Hash.ToLower()
if ($actual -ne $ffmpegSha) { throw "Сумма ffmpeg не совпала: $actual (ожидалась $ffmpegSha). Файл не используется." }
$tmp = Join-Path $cache "ffmpeg-extract"
if (Test-Path $tmp) { Remove-Item $tmp -Recurse -Force }
Expand-Archive $FfmpegZip $tmp
$inner = Join-Path $tmp $ffmpegName
Copy-Item (Join-Path $inner "bin\ffmpeg.exe") $runtime
Copy-Item (Join-Path $inner "LICENSE.txt") (Join-Path $runtime "ffmpeg-LICENSE.txt")
Remove-Item $tmp -Recurse -Force

# --- перечень сторонних лицензий (создаётся scripts/gen-notices.py) ---
Copy-Item (Join-Path $root "THIRD-PARTY-NOTICES.md") (Join-Path $runtime "THIRD-PARTY-NOTICES.txt")

# --- sherpa-onnx и ONNX Runtime ---
foreach ($n in "sherpa-onnx-c-api.dll", "onnxruntime.dll", "onnxruntime_providers_shared.dll") {
    Copy-Item (Join-Path $bin $n) $runtime
}

# --- CUDA: exe подключает cublas отложенно, поэтому в установщик она не входит (см. gpu_runtime.rs) ---
if ($WithCuda) {
    if (-not $CudaBin) {
        $cuda = $env:CUDA_PATH
        if (-not $cuda) { throw "Не задан CUDA_PATH. Укажите -CudaBin." }
        $CudaBin = Join-Path $cuda "bin\x64"
    }
    foreach ($n in "cublas64_13.dll", "cublasLt64_13.dll") {
        Copy-Item (Join-Path $CudaBin $n) $runtime
    }
}

# --- VC++ runtime (локальная установка, чтобы не требовать redistributable) ---
foreach ($n in "vcruntime140.dll", "vcruntime140_1.dll", "msvcp140.dll", "msvcp140_1.dll") {
    Copy-Item (Join-Path $env:WINDIR "System32\$n") $runtime
}

# --- опись ---
$lines = Get-ChildItem $runtime -File | Where-Object { $_.Name -notin @(".gitignore", "README.md", "MANIFEST.txt") } | ForEach-Object {
    "{0,-34} {1,12:N0}  {2}" -f $_.Name, $_.Length, (Get-FileHash $_.FullName -Algorithm SHA256).Hash.ToLower()
}
$lines | Set-Content (Join-Path $runtime "MANIFEST.txt") -Encoding UTF8
$total = (Get-ChildItem $runtime -File | Measure-Object Length -Sum).Sum
Write-Host ("Готово: {0} файлов, {1:N0} МБ в {2}" -f ($lines.Count), ($total / 1MB), $runtime)
$lines
