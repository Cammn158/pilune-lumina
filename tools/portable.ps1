# Gói Pilune Lumina thành file zip mang sang máy khác, không cần cài Rust.
# Cách dùng: powershell -File tools\portable.ps1
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$exe = Join-Path $root 'target\release\pilune.exe'
if (-not (Test-Path $exe)) { throw "Chưa có $exe. Hãy chạy cargo build --release -p pilune trước." }
$dist = Join-Path $root 'dist'
$zip = Join-Path $dist 'Pilune-Lumina.zip'
New-Item -ItemType Directory -Force -Path $dist | Out-Null
$files = @($exe, (Join-Path $root 'lumina.ps1'), (Join-Path $root 'tools\portable\config-mau.toml'), (Join-Path $root 'tools\portable\CHAY.cmd'), (Join-Path $root 'LICENSE'))
Compress-Archive -Path $files -DestinationPath $zip -Force
$info = Get-Item $zip
Write-Host ("{0}  {1:N1} MB" -f $info.FullName, ($info.Length / 1MB))
