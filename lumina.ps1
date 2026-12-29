param(
    [ValidateSet("start", "takeover", "restore", "status", "config")]
    [string]$Mode = "start"
)

$ErrorActionPreference = "Stop"
# Bản mang đi có pilune.exe nằm cạnh script này, bản trong repo thì nằm ở target\release.
$Exe = Join-Path $PSScriptRoot "pilune.exe"
if (-not (Test-Path $Exe)) { $Exe = Join-Path $PSScriptRoot "target\release\pilune.exe" }
$ConfigPath = Join-Path $env:APPDATA "Pilune\config.toml"

if (-not (Test-Path $Exe)) {
    Write-Error "Chưa tìm thấy file thực thi: $Exe. Hãy chạy cargo build --release trước."
    exit 1
}

# Máy mới chưa có cấu hình thì dùng bộ mẫu đi kèm. Đã có thì không bao giờ ghi đè.
$Starter = Join-Path $PSScriptRoot "config-mau.toml"
if ((Test-Path $Starter) -and -not (Test-Path $ConfigPath)) {
    New-Item -ItemType Directory -Force -Path (Split-Path $ConfigPath) | Out-Null
    Copy-Item $Starter $ConfigPath
}

switch ($Mode) {
    "start" {
        Get-Process pilune -ErrorAction SilentlyContinue | Stop-Process -Force
        Start-Sleep -Milliseconds 300
        Start-Process -FilePath $Exe -ArgumentList "--bar", "--keep-taskbar"
        Write-Host "[Pilune Lumina] Đã bật chế độ Lumina nổi ở mép trên (giữ nguyên Taskbar Windows ở dưới)." -ForegroundColor Cyan
        Write-Host " - Ấn viên thuốc nổi ở giữa mép trên để bung thanh từ từ và ghim mở." -ForegroundColor Gray
        Write-Host " - Hoặc vuốt ép chuột lên sát mép trên để nạp thanh ánh sáng hiện dần." -ForegroundColor Gray
    }
    "takeover" {
        Get-Process pilune -ErrorAction SilentlyContinue | Stop-Process -Force
        Start-Sleep -Milliseconds 300
        Start-Process -FilePath $Exe
        Write-Host "[Pilune Lumina] Đã bật chế độ thay thế hoàn toàn Taskbar Windows (kèm trình canh chừng tự khôi phục)." -ForegroundColor Green
    }
    "restore" {
        & $Exe --restore
        Get-Process pilune -ErrorAction SilentlyContinue | Stop-Process -Force
        Write-Host "[Pilune Lumina] Đã dừng Pilune và khôi phục lại Taskbar Windows gốc." -ForegroundColor Yellow
    }
    "status" {
        $procs = Get-Process pilune -ErrorAction SilentlyContinue
        if ($procs) {
            $procs | Select-Object Id, ProcessName, @{N="RAM_MB";E={[math]::Round($_.WorkingSet64 / 1MB, 1)}} | Format-Table
        } else {
            Write-Host "[Pilune Lumina] Hiện không chạy." -ForegroundColor DarkGray
        }
    }
    "config" {
        if (Test-Path $ConfigPath) {
            notepad.exe $ConfigPath
        } else {
            Write-Host "Chưa có file cấu hình tại $ConfigPath"
        }
    }
}
