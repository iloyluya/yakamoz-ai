# Ders Asistanı derleme betiği (GPU destekli).
# Kullanım:  .\derle.ps1          -> GPU'lu release derlemesi
#            .\derle.ps1 -Cpu     -> sadece CPU (CUDA gerekmez)
#            .\derle.ps1 -Test    -> birim testlerini çalıştır
param([switch]$Cpu, [switch]$Test)

# Türkçe karakterli kullanıcı klasörü (C:\Users\İloş) C++ derleyicisini bozuyor;
# Rust kütüphaneleri ASCII yoldaki C:\dev\cargo-home'da tutuluyor.
$env:CARGO_HOME = "C:\dev\cargo-home"
$env:Path = [Environment]::GetEnvironmentVariable("Path", "Machine") + ";" +
            [Environment]::GetEnvironmentVariable("Path", "User") + ";$env:USERPROFILE\.cargo\bin"

$ozellik = @()
if (-not $Cpu) {
    $env:CUDA_PATH = "C:\Program Files\NVIDIA GPU Computing Toolkit\CUDA\v13.5"
    $env:CUDA_PATH_V13_5 = $env:CUDA_PATH
    $env:CUDAARCHS = "86"   # RTX 3050 = Ampere (sm_86); sadece bu mimari için derle
    $ozellik = @("--features", "gpu")
}

Set-Location $PSScriptRoot
if ($Test) { cargo test --release @ozellik } else { cargo build --release @ozellik }
if ($LASTEXITCODE -eq 0 -and -not $Test) {
    Write-Host "Hazır: C:\dev\ders-target\release\ders_asistani.exe"
}
