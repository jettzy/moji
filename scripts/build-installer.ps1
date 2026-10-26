# Собирает установщик целиком (PLAN J1, J5): сборка, runtime, подпись, NSIS.
#   .\scripts\build-installer.ps1                 без подписи
#   .\scripts\build-installer.ps1 -Sign           с подписью (сначала scripts/setup-signing.ps1)
# Переменные окружения для сборки с CUDA (см. README): CARGO_TARGET_DIR, CUDA_PATH, LIBCLANG_PATH, PATH с CMake.
# Тихий вывод: показывает только шаги и итог.

param(
    [switch]$Sign,
    [string]$FfmpegZip = "",
    [string]$TargetDir = $(if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { "C:\wt" })
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
$app = Join-Path $root "rust-app"
$env:CARGO_TARGET_DIR = $TargetDir
$signConf = Join-Path $app "src-tauri\tauri.sign.conf.json"
$extra = @()

function Step($text) { Write-Host "`n== $text" -ForegroundColor Cyan }
function Run($cmd) {
    # Вывод инструментов идёт в stderr: в Windows PowerShell 5.1 при "Stop" это считалось бы ошибкой.
    $prev = $ErrorActionPreference
    $ErrorActionPreference = "Continue"
    try {
        & cmd /c "$cmd 2>&1" | Where-Object { $_ -notmatch '^Done Adding' } | ForEach-Object { Write-Host $_ }
        if ($LASTEXITCODE -ne 0) { throw "Команда завершилась с кодом ${LASTEXITCODE}: $cmd" }
    } finally { $ErrorActionPreference = $prev }
}

if ($Sign) {
    if (-not (Test-Path $signConf)) { throw "Нет $signConf. Сначала запустите scripts/setup-signing.ps1." }
    $conf = Get-Content $signConf -Raw | ConvertFrom-Json
    $signtool = $conf.bundle.windows.signCommand.cmd
    $thumb = $conf.bundle.windows.signCommand.args[2]
    $extra = @("--config", "src-tauri/tauri.sign.conf.json")
}

Step "Сборка приложения (release, без установщика)"
Push-Location $app
try {
    Run "npm run tauri -- build --no-bundle $($extra -join ' ')"
} finally { Pop-Location }

Step "Файлы рядом с exe (ffmpeg, DLL, лицензии)"
$stage = @{}
if ($FfmpegZip) { $stage.FfmpegZip = $FfmpegZip }
& (Join-Path $PSScriptRoot "stage-runtime.ps1") @stage | Select-Object -First 1
# Копия cuBLAS в каталоге сборки осталась бы от прошлых запусков: установщик её не берёт, но чисто лучше
Remove-Item (Join-Path $TargetDir "release\cublas*.dll") -ErrorAction SilentlyContinue

if ($Sign) {
    Step "Подпись transcribe.exe"
    $exe = Join-Path $TargetDir "release\transcribe.exe"
    & $signtool sign /sha1 $thumb /fd SHA256 /tr http://timestamp.digicert.com /td SHA256 $exe
    if ($LASTEXITCODE -ne 0) { throw "signtool не смог подписать $exe" }
}

Step "Установщик NSIS"
Push-Location $app
try {
    Run "npm run tauri -- bundle --bundles nsis $($extra -join ' ')"
} finally { Pop-Location }

$setup = Get-ChildItem (Join-Path $TargetDir "release\bundle\nsis") -Filter "*setup.exe" | Sort-Object LastWriteTime | Select-Object -Last 1
Write-Host ("`nГотово: {0} ({1:N1} МиБ)" -f $setup.FullName, ($setup.Length / 1MB))
if ($Sign) {
    $s = Get-AuthenticodeSignature $setup.FullName
    Write-Host "Подпись: $($s.Status), издатель $($s.SignerCertificate.Subject)"
}
