# Yakamoz'u başlatır ve web arayüzünü tarayıcıda açar.
# Kullanım:  .\baslat.ps1        (kapatmak için bu pencerede Ctrl+C)

$env:Path = [Environment]::GetEnvironmentVariable("Path", "Machine") + ";" +
            [Environment]::GetEnvironmentVariable("Path", "User")
Set-Location $PSScriptRoot
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8

$exe = "C:\dev\ders-target\release\ders_asistani.exe"
if (-not (Test-Path $exe)) { Write-Host "Önce derleyin: .\derle.ps1"; exit 1 }

# Servis hazır olunca tarayıcıyı aç (arka planda bekler)
Start-Job -ScriptBlock {
    for ($i = 0; $i -lt 60; $i++) {
        try { Invoke-WebRequest -UseBasicParsing http://127.0.0.1:7878/api/durum -TimeoutSec 1 | Out-Null; break }
        catch { Start-Sleep 1 }
    }
    Start-Process "http://127.0.0.1:7878"
} | Out-Null

# bekci: servisi alt süreçte çalıştırır, native bir çökmede yeniden başlatır
& $exe bekci
