# Pilune Lumina — Bản Kế Thừa & Nâng Cấp Cá Nhân (Khang Edition)

Dự án này kế thừa mã nguồn, kiến trúc 4 tầng (`core` → `platform` → `ui` → `app`), hệ thống Direct2D + `Windows.UI.Composition` và toàn bộ tài nguyên giao diện (48 tiện ích, 29 plugin, Dynamic Pill, Dock, Start, Alt+Tab, Control Center, Task Manager, Dọn máy, Đồ nghề lập trình & AI) từ [JunnDung/pilune](https://github.com/JunnDung/pilune) theo giấy phép **GNU GPL-3.0-or-later**.

## Những nâng cấp mới trên bản Lumina (Khang Edition)

1. **Viên Thuốc Nổi Lumina (`lumina-trigger`) & Ấn Bung Từ Từ (Click-to-Bloom)**:
   - Khi thanh thu gọn, thay vì biến mất hoàn toàn thành vạch 2px vô hình, một **viên thuốc nổi bán trong suốt có viền sáng theo chủ đề** nằm tinh tế sát mép giữa màn hình.
   - **Ấn vào nút viên thuốc**: Toàn bộ các cụm trên thanh và Dynamic Pill **từ từ bung toả ra từ tâm viên thuốc** với vật lý lò xo `Windows.UI.Composition` (`LUMINA_BLOOM_SLIDE = 165%`, kết hợp dịch chuyển toả tâm + phóng tỷ lệ `0.86 → 1.0` + mờ dần `0 → 1`) và **ghim giữ thanh mở** để thoải mái thao tác mà không tự tụt mất khi rời chuột.

2. **Vuốt Quá Mép Hiện Dần (`Progressive Edge-Swipe Charge`)**:
   - Đưa chuột lướt sát hoặc ép vào mép màn hình: cảm biến `TIMER_LUMINA_SWIPE` (chỉ thức khi chạm mép, `0%` CPU khi nghỉ) đo độ tiến sát và tốc độ vuốt để nạp năng lượng từ **`0% → 100%`**.
   - Viên thuốc nổi **giãn rộng dần (`152px → 316px`), trồi dần ra khỏi mép và chạy thanh ánh sáng tiến độ theo thời gian thực**. Đạt `100%`, thanh tự bung mở mượt mà; khi đưa chuột rời đi làm việc khác, thanh tự thu gọn êm trở lại viên thuốc.

3. **Nút Thu Gọn Nhanh (`▴` / `▾`) & Nhấp Đúp Khoảng Trống**:
   - Ngay đầu ngoài cụm Trạng thái có nút tròn **`▴` / `▾` Thu gọn thanh (Lumina)** (hoặc nhấp đúp vào khoảng trống trên thanh) để hội tụ toàn bộ các cụm xếp gọn trở về viên thuốc nổi bất cứ lúc nào.

4. **Tương Thích Windows 10 & Độc Lập Kho Git Cá Nhân**:
   - Thích ứng hoàn chỉnh trên **Windows 10 Enterprise (Build 19042)** với bộ vẽ `D3D_DRIVER_TYPE_WARP` + `Windows.UI.Composition` và biên dịch trực tiếp qua `x86_64-pc-windows-gnu` (Rust + MSYS2 UCRT64).
   - Ngắt cơ chế tự tải bộ cài đè từ `JunnDung/pilune/releases` để bảo vệ bản tuỳ biến riêng.

## Lệnh điều khiển nhanh (PowerShell)

```powershell
# 1. Chạy chế độ Lumina an toàn (giữ nguyên Taskbar Windows ở dưới, thanh Lumina ở mép trên):
Start-Process "D:\Workspace_k\pilune-khang\target\release\pilune.exe" -ArgumentList "--bar","--keep-taskbar"

# 2. Chạy chế độ thay thế hoàn toàn Taskbar Windows (có watchdog tự canh chừng):
Start-Process "D:\Workspace_k\pilune-khang\target\release\pilune.exe"

# 3. Dừng Pilune và khôi phục lại Taskbar Windows bất cứ lúc nào:
& "D:\Workspace_k\pilune-khang\target\release\pilune.exe" --restore
```
