# Pilune Lumina — Bản Kế Thừa & Nâng Cấp Cá Nhân (Khang Edition)

Dự án này kế thừa mã nguồn, kiến trúc 4 tầng (`core` → `platform` → `ui` → `app`), hệ thống Direct2D + `Windows.UI.Composition` và toàn bộ tài nguyên giao diện (48 tiện ích, 29 plugin, Dynamic Pill, Dock, Start, Alt+Tab, Control Center, Task Manager, Dọn máy, Đồ nghề lập trình & AI) từ [JunnDung/pilune](https://github.com/JunnDung/pilune) theo giấy phép **GNU GPL-3.0-or-later**.

## Những nâng cấp mới trên bản Lumina (Khang Edition)

1. **Viên Thuốc Nổi Lumina (`lumina-trigger`) & Ấn Bung Từ Từ (Click-to-Bloom)**:
   - Khi thanh thu gọn, thay vì biến mất hoàn toàn thành vạch 2px vô hình, một **viên thuốc nổi bán trong suốt có viền sáng theo chủ đề** nằm tinh tế sát mép giữa màn hình.
   - **Ấn vào nút viên thuốc**: Toàn bộ các cụm trên thanh và Dynamic Pill **từ từ bung toả ra từ tâm viên thuốc** với vật lý lò xo `Windows.UI.Composition` (`LUMINA_BLOOM_SLIDE = 165%`, kết hợp dịch chuyển toả tâm + phóng tỷ lệ `0.86 → 1.0` + mờ dần `0 → 1`) và **ghim giữ thanh mở** để thoải mái thao tác mà không tự tụt mất khi rời chuột.
   - Khi có cửa sổ nằm dưới thanh (ví dụ đang phóng to), ghim tự nhả: rời chuột là thanh thu lại, không che nút thu nhỏ/phóng to/đóng.

2. **Vuốt Quá Mép Hiện Dần (`Progressive Edge-Swipe Charge`)**:
   - Đưa chuột lướt sát hoặc ép vào **đoạn giữa mép màn hình, quanh viên thuốc** (hai góc không kích hoạt, để bấm nút cửa sổ): cảm biến `TIMER_LUMINA_SWIPE` (chỉ thức khi chạm mép, `0%` CPU khi nghỉ) đo độ tiến sát và tốc độ vuốt để nạp năng lượng từ **`0% → 100%`**.
   - Viên thuốc nổi **giãn rộng dần (tới `316px`), trồi dần ra khỏi mép và chạy thanh ánh sáng tiến độ theo thời gian thực**. Đạt `100%`, thanh tự bung mở mượt mà; khi đưa chuột rời đi làm việc khác, thanh tự thu gọn êm trở lại viên thuốc.

3. **Nút Thu Gọn Nhanh (`▴` / `▾`) & Nhấp Đúp Khoảng Trống**:
   - Ngay đầu ngoài cụm Trạng thái có nút tròn **`▴` / `▾` Thu gọn thanh (Lumina)** (hoặc nhấp đúp vào khoảng trống trên thanh) để hội tụ toàn bộ các cụm xếp gọn trở về viên thuốc nổi bất cứ lúc nào.

4. **Tương Thích Windows 10 & Độc Lập Kho Git Cá Nhân**:
   - Thích ứng hoàn chỉnh trên **Windows 10 Enterprise (Build 19042)** với bộ vẽ `D3D_DRIVER_TYPE_WARP` + `Windows.UI.Composition` và biên dịch trực tiếp qua `x86_64-pc-windows-gnu` (Rust + MSYS2 UCRT64).
   - Ngắt cơ chế tự tải bộ cài đè từ `JunnDung/pilune/releases` để bảo vệ bản tuỳ biến riêng.

5. **AI đang chạy tới đâu**: viên thuốc hiện Claude Code, Codex, Antigravity đang làm bước nào và bao lâu. Bấm vào là mở cửa sổ của AI đó, với Claude Code trong VS Code thì mở đúng tab phiên. Pilune chỉ đọc file phiên trên máy, không cần cài hook.

6. **Bàn làm việc nhúng**: bo cắm qua USB (tên chip, cổng COM, chương trình đang dùng) ở trang Cổng dev, báo khi cắm và rút. PlatformIO, ESP-IDF, esptool, Arduino CLI, west, Cargo, CMake và Ninja hiện trên viên thuốc khi chạy quá 6 giây, xong hay lỗi lấy theo mã thoát. Pilune không mở cổng COM, vì mở cổng làm ESP32 khởi động lại.

7. **Không che tab**: có cửa sổ bên dưới thì viên thuốc thu thành một mẩu nhỏ ở mép trên, rê chuột vào mới mở đủ chữ. Cửa sổ nào có nút thu nhỏ, phóng to, đóng nằm gần giữa mép trên thì viên thuốc và tin báo đứng né sang bên, và rê chuột lên cụm nút đó không tính là vuốt mở thanh.

8. **AI xong thì báo**: tin "Opus đã xong" kèm tên phiên hiện ra cả khi thanh đang ẩn. Hết tin, viên thuốc giữ chữ "đã xong" tối đa 10 phút (2 phút nếu còn AI khác đang chạy). Bấm vào là mở cửa sổ của AI đó, bấm ✕ là tắt chữ mà không mở gì.

9. **Thay hẳn taskbar vẫn đủ thông tin**: khi taskbar Windows đã ẩn (`lumina.ps1 takeover`), viên thuốc có thêm đồng hồ. Thông báo đã lướt qua mà chưa xem thì hiện chuông kèm số, bấm chuông là mở danh sách.

10. **Serial Monitor một chạm**: trang Cổng dev có nút mở màn hình serial của PlatformIO cho bo đang cắm, tốc độ 115200. Cổng đang có chương trình khác giữ thì nút ẩn đi.

11. **Sửa lỗi văng khi chụp màn hình trên Windows 10**: bản dưới Windows 11 chụp bằng DXGI thay cho Windows Graphics Capture.

12. **Nhạc và lời trên viên thuốc**: đang phát nhạc trên YouTube, Spotify hay trình phát nào Windows nhận ra thì viên thuốc hiện bìa và câu đang hát, chưa có lời thì hiện tên bài và ca sĩ. AI đang chạy thu còn logo và thời gian, AI cần bạn thì được nói trước. Bấm vào câu hát là mở trang lời. Tên bài kiểu YouTube ("Ca sĩ - Bài (Official MV)", kênh "… Official", "…VEVO") vẫn tìm được lời. MV dài hơn bản thu thì chỉ có chữ để đọc, không chạy theo nhạc. Có máy Windows 10 không hề báo cho ứng dụng biết nhạc vừa bật, lúc đó Pilune tự hỏi lại mỗi 1 đến 2 giây.

13. **Hạn mức cả ba AI**: Claude Code, Codex và Antigravity cài kèm VS Code hay cài riêng đều được tìm ra dù không có trong PATH. Antigravity được hỏi lại khi có AI chạy xong hoặc mỗi 30 phút, cách nhau ít nhất 15 phút.

## Mang sang máy khác

`powershell -File tools\portable.ps1` tạo `dist\Pilune-Lumina.zip`. Sang máy kia, giải nén rồi chạy `CHAY.cmd`.

## Dựng lại sau khi sửa code

Dựng lại và thay bản đang chạy: `powershell -ExecutionPolicy Bypass -File tools\cap-nhat.ps1`. Build hỏng thì bản cũ được trả về chỗ.

## Lệnh điều khiển nhanh (PowerShell)

```powershell
# 1. Chạy chế độ Lumina an toàn (giữ nguyên Taskbar Windows ở dưới, thanh Lumina ở mép trên):
Start-Process "D:\Workspace_k\pilune-khang\target\release\pilune.exe" -ArgumentList "--bar","--keep-taskbar"

# 2. Chạy chế độ thay thế hoàn toàn Taskbar Windows (có watchdog tự canh chừng):
Start-Process "D:\Workspace_k\pilune-khang\target\release\pilune.exe"

# 3. Dừng Pilune và khôi phục lại Taskbar Windows bất cứ lúc nào:
& "D:\Workspace_k\pilune-khang\target\release\pilune.exe" --restore
```
