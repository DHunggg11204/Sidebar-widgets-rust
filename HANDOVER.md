# HANDOVER – Sidebar Widgets (bản Rust, chỉ còn live wallpaper)

> Đọc tệp này trước khi sửa bất cứ thứ gì. Cập nhật: 2026-12-20. Số phiên bản vẫn là **1.1.0** (xem mục 6).
> Người dùng nói tiếng Việt, không chuyên lập trình. Luôn trả lời bằng **tiếng Việt, ngắn gọn, từng bước đánh số**.

## 1. Dự án là gì
Ứng dụng Windows độc lập viết bằng **Rust** (một `.exe`, gọi Win32/Direct3D 11/Media Foundation/WIC qua crate `windows` 0.58, không .NET, không Electron, **không GDI+**), chạy ngầm ở khay hệ thống và chỉ làm **một việc: đặt video hoặc ảnh làm hình nền desktop**, gắn dưới biểu tượng desktop, luôn tắt tiếng.

Nguồn gốc: mod Windhawk của chính người dùng, đã thành app độc lập (C++), được cắt xuống còn hình nền (2026-12-20) rồi **viết lại bằng Rust theo yêu cầu người dùng** (cùng ngày). Bản C++ (`SidebarWidgetsApp.cpp`) đã bị loại khỏi repo; nếu cần tham chiếu hành vi thì nó tương đương `src/main.rs`.

### ĐÃ GỠ (đừng thêm lại nếu người dùng chưa hỏi)
Thẻ kính / đồng hồ / lịch, khung web và trình duyệt nhúng, ô tìm kiếm Telex, lối tắt web, ghi chú nhanh, kéo-thả bố cục, trình phát nhạc, taskbar kính, kính Explorer/Start, genie, Mioboard, đảo mặt cười, **bảng điều khiển web** (máy chủ `127.0.0.1`, `dashboard.html`, `dashboard_html.inc`), quét Defender, chế độ máy yếu, giới hạn FPS, phím tắt toàn cục, chọn trình duyệt. Menu khay thay cho bảng điều khiển.

## 2. Yêu cầu cứng của người dùng (KHÔNG được phá vỡ)
1. **Nhẹ**, mượt, không xung đột hệ thống. Đường chính (Media Foundation / ảnh) phải nhỏ; đường Chromium dự phòng nặng hơn là điều đã biết và được ghi trong README.
2. **Chạy ngầm**: app không có cửa sổ thường; chỉ thoát bằng **chuột phải khay → Thoát**. Khi thoát phải dọn sạch mọi tiến trình con (Job Object `KILL_ON_JOB_CLOSE` + `StopChromiumPlayer`).
3. **Song ngữ Việt/Anh**, mặc định theo Windows (`language=auto`). Mọi chuỗi giao diện đi qua `T(vi, en)`.
4. **Bộ cài**: ô "Khởi động cùng Windows" **mặc định KHÔNG tích**; gỡ cài đặt xoá giá trị `Run`.
5. **An toàn**: không dịch vụ, không tác vụ ẩn, không tiêm mã, **tuyệt đối không tự thêm ngoại lệ Windows Defender**, không khuyên tắt diệt virus.
6. Không dùng chữ "Windhawk" ở giao diện.
7. Có biểu tượng app (`app.ico`, id 100) và tray icon.
8. **Không sao chép mã/tài nguyên của phần mềm khác** (người dùng từng đưa bộ cài Nusa đã dịch ngược để "lấy code"; đã từ chối).
9. Hướng dẫn xử lý lỗi (SmartScreen, diệt virus, SHA-256) nay nằm trong **README.md** (trang "Chú ý & hướng dẫn" trong dashboard đã bỏ cùng dashboard).

## 3. Bản đồ mã nguồn
```
Cargo.toml / Cargo.lock   crate `windows` ghim =0.58.0 (+ windows-core =0.58.0 cho macro implement); release: opt-level s, lto, panic=abort
build.rs                  nhúng app.rc (biểu tượng id 100, manifest, VERSIONINFO) bằng crate embed-resource
.cargo/config.toml        liên kết tĩnh CRT cho target MSVC
src/main.rs               TOÀN BỘ app (một tệp)
app.rc / app.manifest / app.ico
installer.iss             Inno Setup 6 (AppVer 1.1.0, Compression=none, đóng app cũ bằng `SidebarWidgets.exe /quit`)
build.bat / TAO-BO-CAI.bat   Build trên máy Windows có Rust
.github/workflows/build.yml  CI: build, chạy thử mở/thoát, Inno Setup, zip Portable, SHA-256, artifacts, Release khi có tag
test-app.ps1              Kiểm thử trên Windows (UTF-8 có BOM)
README.md / HANDOVER.md / PROMPT-CHO-AI.md
```
Cấu trúc `src/main.rs` (tìm theo tiêu đề `// ====`): cài đặt + nhật ký (dùng `std::fs`), màn hình chính + `attach_to_desktop`, động cơ video/ảnh (D3D11 + Media Foundation + WIC, `EngineNotify` qua macro `#[implement]`), bảo mật (`check_file_signature` = WinVerifyTrust), Chromium dự phòng, `is_desktop_covered`, điều phối (`sync_timers`, `set_occluded`, `apply_wallpaper`, `relayout_wallpaper`, `watch_tick`), hộp thoại chọn tệp, khay + tự khởi động + bảo vệ khởi động, `host_wnd_proc`, `main`.

**Mô hình trạng thái:** toàn bộ trạng thái nằm trong một struct `St` rò rỉ có chủ đích (`thread_local!`, lấy bằng `st()`), mọi trường là `Cell`/`RefCell`. CHỈ luồng giao diện được gọi `st()`. Hai thứ dùng chéo luồng và chỉ là biến nguyên tử: `G_HWND` (cửa sổ chủ, dùng cho `post_host`) và `G_FB_GEN`. Callback của Media Engine (`EngineNotify`) và luồng dò cửa sổ Chromium (`player_watcher`) chỉ được `post_host` / dùng atomic, tuyệt đối không gọi `st()` hay `log()`. Không giữ `borrow()` của `RefCell` qua lời gọi có thể quay lại vào app; clone đối tượng COM ra trước.

**Điểm dễ sai:** `OnVideoStreamTick` trả `S_FALSE` khi chưa có khung mới, mà `windows-rs` coi `S_FALSE` là thành công, nên `tick_video_frame` gọi thẳng vtable để so sánh với `S_OK`.

### Hành vi cần nhớ
- **Timer chỉ chạy khi cần**: `T_FRAME` 16 ms (chỉ video đang phát, không bị che), `T_WATCH` 400 ms (khi có hình nền), còn lại là timer một lần. Không hình nền = không timer.
- **Mặc định phát video bằng Media Foundation** (bản cũ mặc định Chromium vì khoá `videoEngine`). Media Foundation lỗi hoặc 3 giây không có khung hình → tự chuyển sang Chromium (`WM_APP_WP_FB_FALLBACK`). Nếu không có trình duyệt hợp lệ → thông báo bóng ở khay.
- Chạy với `/background` (khởi động cùng Windows): hình nền được gắn sau 6 giây (`T_LATE_START`) thay vì `Sleep` chặn tiến trình; Explorer chưa sẵn sàng thì thử lại mỗi 2 giây, tối đa 10 lần (`ScheduleRetry`). Cửa sổ hình nền **không bao giờ được hiện** khi gắn thất bại.
- Explorer khởi động lại: thông điệp `TaskbarCreated` (thêm lại khay + dựng lại sau 1,5 s) và so sánh handle Progman trong `WatchTick`.
- Đổi màn hình/độ phân giải: `WM_DISPLAYCHANGE` → dựng lại sau 600 ms. Chỉ phục vụ **màn hình chính**.
- Giữ tên lớp cửa sổ `LeftSidebarWidgetsHost`, `LeftSidebar4KWallpaperHost`, mutex `Local\SidebarWidgetsApp.Singleton`, giá trị Run `SidebarWidgets`, thư mục dữ liệu `LeftSidebarWidgets`, `wallpaper.dat` UTF-16 có BOM: để bản cũ → mới nâng cấp được và bộ cài/`test-app.ps1` còn tìm thấy bản đang chạy.
- Không tự xoá hồ sơ trình duyệt của bản cũ (`CocCocEmbedProfile`...): có thể chứa đăng nhập của người dùng. Chỉ dọn `WallpaperPlayerProfile0/1` của chính trình phát dự phòng.
- Lần đầu mở mà chưa có hình nền (và không `/background`): tự mở hộp chọn tệp. Mở lần hai: chỉ hiện thông báo bóng.

## 4. Biên dịch & phát hành
- **Không có máy Windows tại chỗ:** GitHub Actions → tab **Actions** → workflow **Sidebar Widgets** → **Run workflow** → mục **Artifacts** (F5 nếu chưa thấy đủ): `SidebarWidgets-Setup`, `SidebarWidgets-Portable`, `build-log`. Đẩy tag `v1.1.0` để tự tạo Release. Workflow chạy `cargo build --release --locked` trên `windows-latest` (MSVC), một bước "Smoke test" mở app với `/background`, đợi 5 giây, kiểm tra còn sống, rồi `/quit` (bước này `continue-on-error`, chỉ để báo).
- Tăng phiên bản: đồng bộ `Cargo.toml` (version), `installer.iss` (AppVer), `app.rc` (FILEVERSION/PRODUCTVERSION + chuỗi), `build.bat` (VER), `TAO-BO-CAI.bat`, README. Workflow tự đọc AppVer từ `installer.iss` để đặt tên zip.
- **Ký số:** biến `SIGN_CMD` (build.bat). Chưa ký thì SmartScreen cảnh báo (bình thường).
- **Kiểm tra kiểu ngay trong môi trường Linux của AI (không có máy Windows):** công cụ tải thư viện chuẩn Rust cho Windows bị chặn, và crate `windows` chỉ biên dịch trên Windows. Cách đã dùng để vẫn kiểm tra kiểu thật: sao chép `windows-strings 0.1.0` vào một thư mục, sửa 3 chỗ dùng `std::os::windows` (xem `OsStrExt`) thành bản không phụ thuộc Windows, rồi chạy `RUSTFLAGS="--cfg windows -A explicit_builtin_cfgs_in_flags" cargo check` trên một Cargo.toml bản sao (bỏ `[build-dependencies]`, thêm `[patch.crates-io] windows-strings = { path = "..." }`). Cách này bắt được lỗi kiểu/chữ ký hàm, KHÔNG chạy được và KHÔNG liên kết được. `cargo clippy` cũng dùng được theo cách đó.

## 5. TRẠNG THÁI KIỂM THỬ (nói thật)
- Bản Rust này **chưa từng chạy và chưa từng được biên dịch trên Windows**. Đã qua: `cargo check` + `cargo clippy` theo cách ở mục 4 (0 lỗi, 0 cảnh báo). CHƯA có bằng chứng là `cargo build` thật (liên kết, `build.rs`/`rc.exe`, Inno Setup) chạy được trên CI: lần chạy Actions đầu tiên là phép thử thật.
- **Chưa có bằng chứng** cho: hình nền nằm dưới biểu tượng desktop trên Windows 10 và 11 (24H2/25H2), video Media Foundation phát mượt và tắt tiếng, chuyển sang Chromium khi MF lỗi, tạm dừng khi game/toàn màn hình, gắn lại sau khi Explorer khởi động lại, đổi độ phân giải, `/background` sau đăng nhập, thoát sạch không sót tiến trình, bộ cài Inno Setup mới.
- Hai lỗi người dùng từng báo ở bản cũ (công tắc không đổi; app còn chạy nền sau khi tắt) nay không còn công tắc web; "còn chạy nền" vẫn cần xác nhận bằng `test-app.ps1`.
- Khi người dùng báo lỗi: xin **`app.log`** (menu khay → Mở thư mục dữ liệu và nhật ký), phiên bản Windows, loại video (codec), ảnh chụp.

## 6. Việc nên làm tiếp
1. **Chạy Actions lần đầu và sửa theo `build-log`** (xem mục 5): đây là lần biên dịch thật đầu tiên của bản Rust. Workflow cũ chưa từng được xem đã bị thay hoàn toàn bằng workflow mới; nếu người dùng nhớ có việc gì khác trong workflow cũ (ví dụ đẩy lên nơi khác) thì xin họ nói.
2. Cân nhắc nâng phiên bản lên 2.0.0 (đồng bộ theo mục 4) vì đổi ngôn ngữ và bỏ hết chức năng khác; giữ 1.1.0 lúc này để bộ cài nâng cấp đè lên bản cũ gọn gàng.
3. Sau khi CI qua: người dùng chạy `test-app.ps1` và xem bằng mắt các mục ở mục 5.
4. Tuỳ chọn người dùng có thể muốn: nhiều màn hình (mỗi màn một hình nền), đổi tên sản phẩm cho đúng chức năng (đổi `AppName`, `AppId` giữ nguyên để nâng cấp được; lưu ý lối tắt Start Menu cũ có thể còn sót), ký số thật.

## 7. Cách làm việc với người dùng này
- Trả lời tiếng Việt, ngắn, từng bước đánh số, nói rõ nút ở đâu. Người dùng dán ảnh chụp để hướng dẫn tiếp.
- Người dùng chỉ dùng **giao diện web GitHub**: bấm bút chì → Ctrl+A → Delete → dán → Commit → Actions → Run workflow → tải Artifacts. Luôn đưa **tệp hoàn chỉnh, tên trùng tệp cũ**, không patch/diff. Nhắc rõ file nào dán vào đâu, và nhắc **xoá khỏi repo** các tệp đã bị loại bỏ (`dashboard.html`, `dashboard_html.inc`, `SidebarWidgetsApp.cpp`, `gen_dashboard.py`).
- **Nói thật** về điều chưa kiểm thử; không khẳng định "chạy tốt" khi chưa có bằng chứng.
- Không thêm tính năng ngoài yêu cầu; không khuyên tắt Defender/Kaspersky hay thêm ngoại lệ.
- Sau khi sửa `main.rs`: chạy kiểm tra kiểu như mục 4, và rà các quy tắc luồng ở mục 3.
- Ưu tiên ổn định hơn hiệu ứng; người dùng đã gỡ nhiều hiệu ứng khi không chạy ổn định.
