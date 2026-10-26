# Настраивает подпись установщика (PLAN J5): находит signtool, берёт сертификат подписи кода
# и пишет rust-app/src-tauri/tauri.sign.conf.json (в git не хранится). Затем:
#   cd rust-app
#   npm run tauri build -- --bundles nsis --config src-tauri/tauri.sign.conf.json
#
# Варианты сертификата:
#   -Thumbprint ABC...   настоящий сертификат из хранилища CurrentUser\My или LocalMachine\My
#                        (OV/EV, купленный у удостоверяющего центра): Windows ему доверяет
#   -SelfSigned          создать самоподписанный сертификат (разработка и проверка цепочки):
#                        подпись корректна и несёт имя издателя, но Windows ей НЕ доверяет и
#                        предупреждение SmartScreen не снимается
#   без параметров       взять ранее созданный сертификат по имени -Subject
# Закрытый ключ остаётся в хранилище Windows (неэкспортируемый), в репозиторий не попадает.

param(
    [string]$Thumbprint = "",
    [switch]$SelfSigned,
    [string]$Subject = "CN=Расшифровка (сборка для разработки), O=arx",
    [string]$TimestampUrl = "http://timestamp.digicert.com"
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot

$signtool = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\x64\signtool.exe" -ErrorAction SilentlyContinue |
    Sort-Object FullName | Select-Object -Last 1
if (-not $signtool) { throw "Не найден signtool.exe (Windows SDK). Установите Windows SDK или компонент «Windows 10/11 SDK» в Visual Studio Build Tools." }

function Find-Cert {
    param([string]$Thumb, [string]$Subj)
    $all = Get-ChildItem Cert:\CurrentUser\My, Cert:\LocalMachine\My -ErrorAction SilentlyContinue |
        Where-Object { $_.HasPrivateKey -and $_.NotAfter -gt (Get-Date) -and ($_.EnhancedKeyUsageList.ObjectId -contains "1.3.6.1.5.5.7.3.3") }
    if ($Thumb) { return $all | Where-Object { $_.Thumbprint -eq $Thumb.ToUpper() } | Select-Object -First 1 }
    return $all | Where-Object { $_.Subject -eq $Subj } | Sort-Object NotAfter -Descending | Select-Object -First 1
}

$cert = Find-Cert -Thumb $Thumbprint -Subj $Subject
if (-not $cert) {
    if ($Thumbprint) { throw "Сертификат подписи кода с отпечатком $Thumbprint не найден в хранилищах Windows." }
    if (-not $SelfSigned) { throw "Сертификат не найден. Укажите -Thumbprint купленного сертификата или -SelfSigned для сертификата разработки." }
    $cert = New-SelfSignedCertificate -Type CodeSigningCert -Subject $Subject -KeyAlgorithm RSA -KeyLength 3072 `
        -HashAlgorithm SHA256 -KeyExportPolicy NonExportable -CertStoreLocation Cert:\CurrentUser\My `
        -NotAfter (Get-Date).AddYears(3)
    Write-Host "Создан самоподписанный сертификат: $($cert.Subject)"
}

$conf = @{
    bundle = @{
        windows = @{
            signCommand = @{
                cmd  = $signtool.FullName
                args = @("sign", "/sha1", $cert.Thumbprint, "/fd", "SHA256", "/tr", $TimestampUrl, "/td", "SHA256", "%1")
            }
        }
    }
} | ConvertTo-Json -Depth 6
$target = Join-Path $root "rust-app\src-tauri\tauri.sign.conf.json"
[System.IO.File]::WriteAllText($target, $conf, (New-Object System.Text.UTF8Encoding($false)))

Write-Host "signtool:   $($signtool.FullName)"
Write-Host "Сертификат: $($cert.Subject)"
Write-Host "Отпечаток:  $($cert.Thumbprint)"
Write-Host "Действует до: $($cert.NotAfter.ToString('yyyy-MM-dd'))"
Write-Host "Конфиг:     $target"
$trusted = (Get-ChildItem Cert:\CurrentUser\Root, Cert:\LocalMachine\Root | Where-Object { $_.Thumbprint -eq $cert.Thumbprint }).Count -gt 0
if (-not $trusted -and $cert.Subject -eq $cert.Issuer) {
    Write-Warning "Сертификат самоподписанный и не входит в доверенные: Windows покажет предупреждение. Для выдачи пользователям нужен сертификат удостоверяющего центра."
}
