# Dựng lại Pilune rồi thay bản đang chạy. Build hỏng thì trả đúng bản cũ về chỗ, để lúc đăng nhập Windows vẫn có exe mà mở.
# Cách dùng: powershell -ExecutionPolicy Bypass -File tools\cap-nhat.ps1 [-Mode start|takeover] [-KhongMo]
param([ValidateSet('takeover', 'start')] [string]$Mode = 'takeover', [switch]$KhongMo)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$exe = Join-Path $root 'target\release\pilune.exe'

# Windows không cho ghi đè exe đang chạy nhưng cho đổi tên. Cargo còn giữ một liên kết cứng tới cùng file đó.
$moved = @()
foreach ($f in @($exe) + @(Get-ChildItem (Join-Path $root 'target\release\build\pilune\*\out\pilune.exe') -ErrorAction SilentlyContinue | ForEach-Object FullName)) {
    if (-not (Test-Path $f)) { continue }
    $old = $f -replace '\.exe$', ('-cu-{0:HHmmss}.exe' -f (Get-Date))
    Move-Item $f $old
    $moved += , @($f, $old)
}

$ok = $false
try {
    Push-Location $root
    & cargo build --release --offline -p pilune
    $ok = $LASTEXITCODE -eq 0 -and (Test-Path $exe)
}
finally {
    Pop-Location
    if (-not $ok) {
        foreach ($m in $moved) { if (-not (Test-Path $m[0])) { Move-Item $m[1] $m[0] } }
        Write-Host 'Build không thành công, đã giữ nguyên bản cũ.' -ForegroundColor Red
    }
}
if (-not $ok) { exit 1 }
if (-not $KhongMo) { & (Join-Path $root 'lumina.ps1') $Mode }
# Bản cũ đã dừng thì xoá được, còn đang chạy thì để lần sau.
Get-ChildItem (Join-Path $root 'target\release\pilune-cu-*.exe'), (Join-Path $root 'target\release\build\pilune\*\out\pilune-cu-*.exe') -ErrorAction SilentlyContinue |
    Remove-Item -Force -ErrorAction SilentlyContinue
exit 0
