# Sidebar Widgets – hình nền động (live wallpaper)

Ứng dụng Windows nhỏ viết bằng **Rust** (một tệp `.exe`, gọi thẳng Win32/Direct3D/Media Foundation, không .NET, không Electron). Từ bản này app **chỉ còn một chức năng: đặt video hoặc ảnh làm hình nền màn hình** (nằm dưới biểu tượng desktop, luôn tắt tiếng). Các khung widget, trình duyệt nhúng, ghi chú, nhạc, taskbar và bảng điều khiển web đã được gỡ hết.

## Cách dùng
1. Mở app: nó chạy ngầm ở **khay hệ thống** (có thể nằm sau mũi tên `^` cạnh đồng hồ). Lần đầu mở, hộp chọn tệp hiện ra để chọn video hoặc ảnh.
2. **Bấm đúp** biểu tượng khay để chọn hình nền khác. **Chuột phải** để mở menu:
   - Chọn video / ảnh nền… · Gỡ hình nền
   - Tạm dừng khi cửa sổ khác phủ kín màn hình (game, video toàn màn hình, ứng dụng phóng to) – mặc định bật
   - Khởi động cùng Windows – mặc định **không** tích
   - Ngôn ngữ: theo Windows / Tiếng Việt / English
   - Mở thư mục dữ liệu và nhật ký (`app.log`) · Thoát
3. Nút X không có (app không có cửa sổ). Muốn thoát hẳn: chuột phải biểu tượng khay → **Thoát**. Khi thoát, mọi tiến trình con đều bị đóng.

Định dạng: video `mp4 mkv webm mov avi wmv m4v`; ảnh `png jpg jpeg webp bmp tif tiff`. Mở lại app lần hai chỉ hiện thông báo “đang chạy”.

## Nhẹ ở chỗ nào
- Video phát bằng Media Foundation + Direct3D 11 (giải mã bằng GPU), thường giải mã thẳng vào back buffer (không giữ thêm bản sao khung hình 4K; chỉ tạo texture trung gian nếu GPU từ chối).
- **Ảnh**: vẽ một lần rồi đứng yên, không có timer chạy theo khung hình. Ảnh được co về đúng cỡ màn hình ngay lúc giải mã.
- Khi không có hình nền: không timer nào chạy, Direct3D và Media Foundation được giải phóng hoàn toàn.
- Khi bị che (chơi game…): video tạm dừng, timer khung hình tắt, bộ nhớ được thu gọn.
- Không GDI+, không máy chủ cục bộ, không trình duyệt cho giao diện. Bản Rust là một tệp `.exe` vài trăm KB, không cần cài thêm thư viện chạy (đã liên kết tĩnh). Mã nguồn một tệp `src/main.rs`.
- **Dự phòng Chromium**: chỉ khi Media Foundation không phát được (VP9/AV1/MKV/HEVC 10-bit…) app mới mở Cốc Cốc/Chrome/Edge ở chế độ toàn màn hình ẩn để phát. Đường này tốn RAM nhiều hơn hẳn (hàng trăm MB, do trình duyệt). Muốn nhẹ nhất: dùng ảnh, hoặc video H.264/HEVC trong `.mp4`.

## An toàn & chống virus
- Cài không cần quyền quản trị; không dịch vụ, không tác vụ ẩn, không tiêm mã vào tiến trình khác, không thêm ngoại lệ Windows Defender.
- Tự khởi động cùng Windows chỉ khi bạn tích (khoá `Run` của người dùng hiện tại, gỡ cài đặt sẽ xoá).
- Khi mở: chỉ nạp DLL từ System32/thư mục cài, chặn DLL từ mạng, dừng khi heap bị phá; nếu tệp **đã ký số mà bị sửa** thì từ chối chạy; trình duyệt dự phòng chỉ được mở khi có chữ ký số hợp lệ.
- Không còn cổng mạng nào (bản cũ có máy chủ `127.0.0.1` cho bảng điều khiển).
- Bảo vệ khởi động: 3 lần mở liên tiếp không sống nổi 30 giây → lần sau vào **chế độ an toàn** (chưa tự phát hình nền cũ; chọn lại từ menu khay). Có thể ép bằng tham số `/safe`.

### Windows hiện “Windows protected your PC” (SmartScreen)
Bấm **More info** → **Run anyway**. Cảnh báo này hiện vì app chưa có chữ ký số, không có nghĩa là có virus. Muốn khỏi bị hỏi lại: chuột phải tệp → Properties → tích **Unblock** → OK.

### Phần mềm diệt virus chặn hoặc xoá tệp
Mở Windows Security → Virus & threat protection → Protection history, chọn **Restore** / **Allow on device** cho đúng tệp đó nếu bạn tải từ nguồn chính thức. Đừng tắt Defender và đừng thêm cả thư mục vào ngoại lệ.

### Kiểm tra tệp có đúng bản gốc
```
Get-FileHash -Algorithm SHA256 "C:\duong\dan\SidebarWidgets.exe"
```
So với dòng tương ứng trong `SHA256SUMS.txt`. Khác dù một ký tự thì xoá và tải lại.

### Khi app có sự cố
- Gửi tệp `app.log` (menu khay → Mở thư mục dữ liệu và nhật ký).
- Đặt lại như mới: Thoát app, xoá `settings.ini` trong thư mục dữ liệu (và `wallpaper.dat` nếu muốn bỏ hình nền đã chọn), mở lại.
- Hình nền không hiện sau khi Explorer khởi động lại: app tự gắn lại sau ~1,5 giây; nếu không được, chọn lại hình nền từ menu khay.

## Dữ liệu
`%LocalAppData%\LeftSidebarWidgets\` (giữ tên cũ): `settings.ini` (2 khoá: tạm dừng khi toàn màn hình, ngôn ngữ), `wallpaper.dat` (đường dẫn hình nền), `app.log`, `startup.guard`, và tạm thời `wp_player.html` + `WallpaperPlayerProfile0/1` khi dùng trình phát Chromium dự phòng.

Các thư mục/tệp của bản cũ (`CocCocEmbedProfile`, `ChromeEmbedProfile`, `EdgeEmbedProfile`, `DashboardProfile`, `MusicPlayerProfile`, `layout.ini`, `browser.dat`…) không còn được dùng. App **không tự xoá** chúng (hồ sơ trình duyệt có thể chứa đăng nhập của bạn); có thể xoá tay sau khi thoát app để lấy lại dung lượng.

## Biên dịch
1. **Không có máy biên dịch (cách của bạn):** đẩy mã lên GitHub → tab **Actions** → **Sidebar Widgets** → **Run workflow** → tải mục **Artifacts** (`SidebarWidgets-Setup`, `SidebarWidgets-Portable`, `build-log`). Quy trình chạy trên máy ảo Windows của GitHub: build Rust, chạy thử mở/thoát app một lần, tạo bộ cài Inno Setup, zip Portable, SHA-256. Đẩy tag `v1.1.0` để tự tạo Release.
2. **Có máy Windows:** cài Rust (https://rustup.rs) và Visual Studio Build Tools (mục "Desktop development with C++"), cài thêm Inno Setup 6 nếu muốn bộ cài, rồi chạy `build.bat` (hoặc `TAO-BO-CAI.bat`). Kết quả ở `dist\`.
3. Tệp `Cargo.lock` cố định phiên bản thư viện (`windows` 0.58): đừng xoá. Muốn lên phiên bản thư viện khác thì sửa `Cargo.toml` rồi chạy `cargo update`.
4. Ký số (tuỳ chọn): đặt `SIGN_CMD`, ví dụ `set SIGN_CMD=signtool sign /fd SHA256 /a /tr http://timestamp.digicert.com /td SHA256`, rồi chạy `build.bat`.

## Kiểm thử trên Windows
`powershell -ExecutionPolicy Bypass -File .\test-app.ps1` cạnh `SidebarWidgets.exe`: mở app, đo RAM/CPU, gửi `/quit`, tìm tiến trình sót. Script không nhìn được hình ảnh: độ mượt của video và việc hình nền nằm dưới biểu tượng desktop phải xem bằng mắt.
