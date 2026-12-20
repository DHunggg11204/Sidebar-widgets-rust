// ============================================================================
// SIDEBAR WIDGETS - bản Rust, chỉ còn LIVE WALLPAPER
// Video / ảnh làm hình nền desktop (đặt sau biểu tượng desktop), luôn tắt tiếng.
//   - Video: Media Foundation + D3D11 (nhẹ). Định dạng lạ (VP9/AV1/MKV/HEVC...) tự chuyển sang
//     trình phát Chromium (Cốc Cốc / Chrome / Edge) nếu máy có.
//   - Ảnh: giải mã bằng WIC, vẽ một lần rồi đứng yên (không tốn CPU).
//   - Chạy ngầm ở khay hệ thống. Mọi tùy chọn nằm trong menu chuột phải của biểu tượng khay.
// Không có bảng điều khiển web, không máy chủ cục bộ, không GDI+.
// Toàn bộ trạng thái nằm trên luồng giao diện (thread_local); chỉ các biến nguyên tử được dùng chéo luồng.
// ============================================================================
#![windows_subsystem = "windows"]
#![allow(non_snake_case, clippy::too_many_arguments)]

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::atomic::{AtomicIsize, AtomicU64, Ordering};

use windows::core::{implement, w, Interface, BSTR, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Globalization::GetUserDefaultUILanguage;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D10::ID3D10Multithread;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::Security::WinTrust::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::JobObjects::*;
use windows::Win32::System::LibraryLoader::*;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::SystemInformation::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::Common::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

// Giữ nguyên tên cũ: bộ cài / test-app.ps1 dùng để tìm bản đang chạy, và để nâng cấp từ bản C++.
const HOST_CLASS: PCWSTR = w!("LeftSidebarWidgetsHost");
const WALL_CLASS: PCWSTR = w!("LeftSidebar4KWallpaperHost");
const PLAYER_TITLE: &str = "SW_WallpaperPlayer"; // tiêu đề trang phát video dự phòng
const MUTEX_NAME: PCWSTR = w!("Local\\SidebarWidgetsApp.Singleton");
const RUN_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const RUN_VALUE: PCWSTR = w!("SidebarWidgets");

const WM_APP_WALLPAPER_EVENT: u32 = WM_APP + 1; // wp: sự kiện của Media Engine
const WM_APP_TRAY: u32 = WM_APP + 2;
const WM_APP_WP_FB_READY: u32 = WM_APP + 3; // wp: cửa sổ Chromium (hoặc 0), lp: thế hệ
const WM_APP_WP_FB_FALLBACK: u32 = WM_APP + 4; // Media Foundation không phát được -> dùng Chromium
const WM_APP_ACTION: u32 = WM_APP + 5; // wp: ACT_*
const WM_APP_PING: u32 = WM_APP + 6; // lần chạy thứ hai báo cho bản đang chạy
const WM_APP_REAPPLY: u32 = WM_APP + 7; // GPU bị reset -> dựng lại hình nền
const ACT_PICK: usize = 1;
const ACT_QUIT: usize = 2;

const T_FRAME: usize = 1; // 16 ms, chỉ chạy khi đang phát video và không bị che
const T_WATCH: usize = 2; // 400 ms, chỉ chạy khi có hình nền
const T_RETRY: usize = 3; // 2 s: Explorer chưa sẵn sàng -> thử gắn lại
const T_STABLE: usize = 4; // 30 s sau khi mở: xoá bộ đếm lỗi khởi động
const T_RELAYOUT: usize = 5; // chờ đổi màn hình / Explorer ổn định rồi dựng lại
const T_LATE_START: usize = 6; // chạy từ khởi động Windows: chờ Explorer trước khi gắn hình nền
const T_TRIM: usize = 7; // một lần, sau khi tải hình nền xong: thu gọn bộ nhớ

const M_INFO: usize = 100;
const M_PICK: usize = 101;
const M_CLEAR: usize = 102;
const M_PAUSE: usize = 103;
const M_AUTOSTART: usize = 104;
const M_LANG_AUTO: usize = 105;
const M_LANG_VI: usize = 106;
const M_LANG_EN: usize = 107;
const M_DATA: usize = 108;
const M_QUIT: usize = 109;

// Biến dùng chéo luồng (Media Engine callback, luồng dò cửa sổ Chromium)
static G_HWND: AtomicIsize = AtomicIsize::new(0);
static G_FB_GEN: AtomicU64 = AtomicU64::new(0);

fn host_hwnd() -> HWND {
    HWND(G_HWND.load(Ordering::Relaxed) as *mut c_void)
}

fn post_host(msg: u32, wp: usize, lp: isize) {
    let h = host_hwnd();
    if !h.0.is_null() {
        unsafe {
            let _ = PostMessageW(h, msg, WPARAM(wp), LPARAM(lp));
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WpType {
    None,
    Image,
    Video,
    Chromium,
}

struct St {
    // cài đặt
    auto_pause: Cell<bool>,
    lang_mode: Cell<i32>, // 0 theo Windows, 1 tiếng Việt, 2 English
    lang_en: Cell<bool>,
    safe_mode: Cell<bool>,
    // màn hình chính
    mon: Cell<RECT>,
    w: Cell<i32>,
    h: Cell<i32>,
    // hình nền
    wp_hwnd: Cell<HWND>,
    path: RefCell<String>,
    wp_type: Cell<WpType>,
    occluded: Cell<bool>,
    occ_streak: Cell<i32>,
    first_frame: Cell<bool>,
    load_tick: Cell<u64>,
    frame_timer: Cell<bool>,
    watch_timer: Cell<bool>,
    retry_tries: Cell<i32>,
    // D3D / Media Foundation
    dev: RefCell<Option<ID3D11Device>>,
    ctx: RefCell<Option<ID3D11DeviceContext>>,
    swap: RefCell<Option<IDXGISwapChain1>>,
    dxgi_mgr: RefCell<Option<IMFDXGIDeviceManager>>,
    engine: RefCell<Option<IMFMediaEngine>>,
    img_tex: RefCell<Option<ID3D11Texture2D>>,
    xfer_tex: RefCell<Option<ID3D11Texture2D>>,
    img_w: Cell<u32>,
    img_h: Cell<u32>,
    mf_started: Cell<bool>,
    last_reset_tick: Cell<u64>,
    transfer_fails: Cell<i32>,
    // Chromium dự phòng
    fb_hwnd: Cell<HWND>,
    fb_pid: Cell<u32>,
    chromium_used: Cell<bool>,
    launch_no: Cell<u32>,
    // khay, giám sát
    tray_icon: Cell<HICON>,
    msg_taskbar: Cell<u32>,
    last_progman: Cell<HWND>,
    pick_busy: Cell<bool>,
    last_log_trim: Cell<u64>,
}

impl St {
    fn new() -> St {
        St {
            auto_pause: Cell::new(true),
            lang_mode: Cell::new(0),
            lang_en: Cell::new(false),
            safe_mode: Cell::new(false),
            mon: Cell::new(RECT { left: 0, top: 0, right: 1920, bottom: 1080 }),
            w: Cell::new(1920),
            h: Cell::new(1080),
            wp_hwnd: Cell::new(HWND::default()),
            path: RefCell::new(String::new()),
            wp_type: Cell::new(WpType::None),
            occluded: Cell::new(false),
            occ_streak: Cell::new(0),
            first_frame: Cell::new(false),
            load_tick: Cell::new(0),
            frame_timer: Cell::new(false),
            watch_timer: Cell::new(false),
            retry_tries: Cell::new(0),
            dev: RefCell::new(None),
            ctx: RefCell::new(None),
            swap: RefCell::new(None),
            dxgi_mgr: RefCell::new(None),
            engine: RefCell::new(None),
            img_tex: RefCell::new(None),
            xfer_tex: RefCell::new(None),
            img_w: Cell::new(0),
            img_h: Cell::new(0),
            mf_started: Cell::new(false),
            last_reset_tick: Cell::new(0),
            transfer_fails: Cell::new(0),
            fb_hwnd: Cell::new(HWND::default()),
            fb_pid: Cell::new(0),
            chromium_used: Cell::new(false),
            launch_no: Cell::new(0),
            tray_icon: Cell::new(HICON::default()),
            msg_taskbar: Cell::new(0),
            last_progman: Cell::new(HWND::default()),
            pick_busy: Cell::new(false),
            last_log_trim: Cell::new(0),
        }
    }
}

thread_local! {
    static S: &'static St = Box::leak(Box::new(St::new()));
}

// Chỉ gọi trên luồng giao diện
fn st() -> &'static St {
    S.with(|s| *s)
}

fn tr(vi: &'static str, en: &'static str) -> &'static str {
    if st().lang_en.get() {
        en
    } else {
        vi
    }
}

fn path_str() -> String {
    st().path.borrow().clone()
}

fn tick() -> u64 {
    unsafe { GetTickCount64() }
}

// ============================================================================
// TIỆN ÍCH + CÀI ĐẶT (settings.ini: chỉ còn 2 khoá) + NHẬT KÝ
// ============================================================================
fn data_dir() -> PathBuf {
    // %LocalAppData%\LeftSidebarWidgets (giữ nguyên để không mất hình nền đã chọn)
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("C:\\"));
    let d = base.join("LeftSidebarWidgets");
    let _ = std::fs::create_dir_all(&d);
    d
}

fn data_file(name: &str) -> PathBuf {
    data_dir().join(name)
}

fn file_exists(p: &str) -> bool {
    !p.is_empty() && std::path::Path::new(p).exists()
}

fn write_atomic(path: &std::path::Path, data: &[u8]) -> bool {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    if std::fs::write(&tmp, data).is_err() {
        return false;
    }
    if std::fs::rename(&tmp, path).is_err() {
        let _ = std::fs::remove_file(&tmp);
        return false;
    }
    true
}

fn update_lang() {
    let s = st();
    let en = match s.lang_mode.get() {
        2 => true,
        1 => false,
        _ => (unsafe { GetUserDefaultUILanguage() } & 0x3FF) != 0x2A, // 0x2A = LANG_VIETNAMESE
    };
    s.lang_en.set(en);
}

fn settings_load() {
    let s = st();
    let Ok(text) = std::fs::read_to_string(data_file("settings.ini")) else { return };
    for line in text.lines() {
        let line = line.trim();
        if let Some(v) = line.strip_prefix("autoPauseFullscreen=") {
            s.auto_pause.set(v != "0");
        } else if let Some(v) = line.strip_prefix("language=") {
            s.lang_mode.set(match v {
                "vi" => 1,
                "en" => 2,
                _ => 0,
            });
        }
    }
}

fn settings_save() {
    let s = st();
    let o = format!(
        "autoPauseFullscreen={}\nlanguage={}\n",
        if s.auto_pause.get() { "1" } else { "0" },
        match s.lang_mode.get() {
            1 => "vi",
            2 => "en",
            _ => "auto",
        }
    );
    write_atomic(&data_file("settings.ini"), o.as_bytes());
}

fn log(msg: &str) {
    use std::io::Write;
    let s = st();
    let path = data_file("app.log");
    let now = tick();
    if now.wrapping_sub(s.last_log_trim.get()) > 600_000 {
        // giữ nhật ký gọn: quá 512 KB thì xoá
        s.last_log_trim.set(now);
        if let Ok(md) = std::fs::metadata(&path) {
            if md.len() > 512 * 1024 {
                let _ = std::fs::remove_file(&path);
            }
        }
    }
    let t = unsafe { GetLocalTime() };
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = write!(f, "[{:02}:{:02}:{:02}] {}\r\n", t.wHour, t.wMinute, t.wSecond, msg);
    }
}

fn trim_path(s: &str) -> String {
    s.trim_matches(|c: char| c == ' ' || c == '\t' || c == '\r' || c == '\n' || c == '"' || c == '\0').to_string()
}

fn file_name_of(p: &str) -> String {
    match p.rfind(['\\', '/']) {
        Some(i) => p[i + 1..].to_string(),
        None => p.to_string(),
    }
}

fn trim_memory() {
    // trả bộ nhớ đã dùng xong (giải mã ảnh, khởi tạo...) về cho hệ điều hành
    unsafe {
        let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn from_wide(buf: &[u16]) -> String {
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..n])
}

fn class_name(h: HWND) -> String {
    let mut b = [0u16; 64];
    let n = unsafe { GetClassNameW(h, &mut b) };
    if n <= 0 {
        String::new()
    } else {
        String::from_utf16_lossy(&b[..n as usize])
    }
}

// ============================================================================
// MÀN HÌNH CHÍNH + GẮN VÀO DESKTOP
// ============================================================================
fn update_monitor() {
    let s = st();
    unsafe {
        let hm = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if GetMonitorInfoW(hm, &mut mi).as_bool() {
            s.mon.set(mi.rcMonitor);
            s.w.set((mi.rcMonitor.right - mi.rcMonitor.left).max(1));
            s.h.set((mi.rcMonitor.bottom - mi.rcMonitor.top).max(1));
        }
    }
}

unsafe extern "system" fn enum_top_workerw(top: HWND, lp: LPARAM) -> BOOL {
    if let Ok(v) = FindWindowExW(top, HWND::default(), w!("SHELLDLL_DefView"), PCWSTR::null()) {
        if !v.0.is_null() {
            let out = lp.0 as *mut HWND;
            *out = FindWindowExW(HWND::default(), top, w!("WorkerW"), PCWSTR::null()).unwrap_or_default();
            return BOOL(0);
        }
    }
    BOOL(1)
}

// Đặt cửa sổ wnd làm con của lớp desktop, phủ kín màn hình chính, nằm dưới biểu tượng desktop.
// Trả về false nếu Explorer chưa sẵn sàng (khi đó TUYỆT ĐỐI không hiện cửa sổ, kẻo nó đè lên màn hình).
fn attach_to_desktop(wnd: HWND) -> bool {
    let s = st();
    unsafe {
        let Ok(progman) = FindWindowW(w!("Progman"), PCWSTR::null()) else { return false };
        if progman.0.is_null() {
            return false;
        }
        let mut r = 0usize;
        // yêu cầu Explorer tạo lớp WorkerW phía sau biểu tượng
        SendMessageTimeoutW(progman, 0x052C, WPARAM(0xD), LPARAM(1), SMTO_NORMAL, 1000, Some(&mut r));

        // Windows 11 24H2+: SHELLDLL_DefView nằm ngay trong Progman
        let def_view = FindWindowExW(progman, HWND::default(), w!("SHELLDLL_DefView"), PCWSTR::null()).unwrap_or_default();
        let mut host = progman;
        if def_view.0.is_null() {
            let mut worker = HWND::default();
            let _ = EnumWindows(Some(enum_top_workerw), LPARAM(&mut worker as *mut HWND as isize));
            if !worker.0.is_null() {
                host = worker;
            }
        }
        let _ = SetParent(wnd, host);
        let mon = s.mon.get();
        let mut o = POINT { x: mon.left, y: mon.top };
        let _ = ScreenToClient(host, &mut o);
        let _ = SetWindowPos(wnd, HWND_TOP, o.x, o.y, s.w.get(), s.h.get(), SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_FRAMECHANGED);
        // đưa lớp biểu tượng desktop lên trên cùng để biểu tượng luôn nằm trên hình nền
        if !def_view.0.is_null() {
            let _ = SetWindowPos(def_view, HWND_TOP, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
        true
    }
}

fn attach_wallpaper_window() -> bool {
    let wnd = st().wp_hwnd.get();
    if wnd.0.is_null() {
        return false;
    }
    unsafe {
        let mut style = GetWindowLongPtrW(wnd, GWL_STYLE);
        style &= !(WS_POPUP.0 as isize);
        style |= (WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS).0 as isize;
        SetWindowLongPtrW(wnd, GWL_STYLE, style);
    }
    attach_to_desktop(wnd)
}

fn show_wp_window(show: bool) {
    let wnd = st().wp_hwnd.get();
    if !wnd.0.is_null() {
        unsafe {
            let _ = ShowWindow(wnd, if show { SW_SHOWNOACTIVATE } else { SW_HIDE });
        }
    }
}

// ============================================================================
// ĐỘNG CƠ VIDEO / ẢNH (D3D11 + MEDIA FOUNDATION + WIC)
// ============================================================================
fn release_wallpaper_media() {
    let s = st();
    let old = s.engine.borrow_mut().take();
    if let Some(e) = old {
        unsafe {
            let _ = e.Shutdown();
        }
    }
    *s.img_tex.borrow_mut() = None;
    *s.xfer_tex.borrow_mut() = None;
    s.img_w.set(0);
    s.img_h.set(0);
    s.first_frame.set(false);
}

fn release_wallpaper_d3d() {
    let s = st();
    release_wallpaper_media();
    *s.dxgi_mgr.borrow_mut() = None;
    *s.swap.borrow_mut() = None;
    *s.ctx.borrow_mut() = None;
    *s.dev.borrow_mut() = None;
}

fn stop_media_foundation() {
    // gọi sau release_wallpaper_d3d
    let s = st();
    if s.mf_started.get() {
        unsafe {
            let _ = MFShutdown();
        }
        s.mf_started.set(false);
    }
}

#[implement(IMFMediaEngineNotify)]
struct EngineNotify;

impl IMFMediaEngineNotify_Impl for EngineNotify_Impl {
    // Gọi từ luồng của Media Foundation: chỉ được dùng biến nguyên tử và PostMessage.
    fn EventNotify(&self, event: u32, _param1: usize, _param2: u32) -> windows::core::Result<()> {
        let interesting = [
            MF_MEDIA_ENGINE_EVENT_LOADEDDATA.0,
            MF_MEDIA_ENGINE_EVENT_CANPLAY.0,
            MF_MEDIA_ENGINE_EVENT_FIRSTFRAMEREADY.0,
            MF_MEDIA_ENGINE_EVENT_ENDED.0,
            MF_MEDIA_ENGINE_EVENT_ERROR.0,
        ];
        if interesting.contains(&(event as i32)) {
            post_host(WM_APP_WALLPAPER_EVENT, event as usize, 0);
        }
        Ok(())
    }
}

fn init_wallpaper_d3d() -> bool {
    let s = st();
    if s.wp_hwnd.get().0.is_null() {
        return false;
    }
    release_wallpaper_d3d();
    unsafe {
        let mut flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT;
        let mut dev: Option<ID3D11Device> = None;
        let mut ctx: Option<ID3D11DeviceContext> = None;
        let mut hr = D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            flags,
            None,
            D3D11_SDK_VERSION,
            Some(&mut dev),
            None,
            Some(&mut ctx),
        );
        if hr.is_err() {
            flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT;
            dev = None;
            ctx = None;
            hr = D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                flags,
                None,
                D3D11_SDK_VERSION,
                Some(&mut dev),
                None,
                Some(&mut ctx),
            );
        }
        let (Some(dev), Some(ctx)) = (dev, ctx) else {
            log(&format!("Live wallpaper: D3D11CreateDevice failed {:?}", hr));
            return false;
        };

        if let Ok(mt) = dev.cast::<ID3D10Multithread>() {
            let _ = mt.SetMultithreadProtected(true);
        }

        let mut swap: Option<IDXGISwapChain1> = None;
        if let Ok(dxgi_dev) = dev.cast::<IDXGIDevice>() {
            if let Ok(adapter) = dxgi_dev.GetAdapter() {
                if let Ok(factory) = adapter.GetParent::<IDXGIFactory2>() {
                    let mut scd = DXGI_SWAP_CHAIN_DESC1 {
                        Width: s.w.get() as u32,
                        Height: s.h.get() as u32,
                        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                        BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                        BufferCount: 2,
                        SwapEffect: DXGI_SWAP_EFFECT_DISCARD,
                        ..Default::default()
                    };
                    swap = factory.CreateSwapChainForHwnd(&dev, s.wp_hwnd.get(), &scd, None, None).ok();
                    if swap.is_none() {
                        scd.SwapEffect = DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL;
                        swap = factory.CreateSwapChainForHwnd(&dev, s.wp_hwnd.get(), &scd, None, None).ok();
                    }
                }
            }
        }
        let Some(swap) = swap else {
            log("Live wallpaper: CreateSwapChainForHwnd failed");
            return false;
        };

        let mut token = 0u32;
        let mut mgr: Option<IMFDXGIDeviceManager> = None;
        if MFCreateDXGIDeviceManager(&mut token, &mut mgr).is_ok() {
            if let Some(m) = &mgr {
                let _ = m.ResetDevice(&dev, token);
            }
        }
        *s.dev.borrow_mut() = Some(dev);
        *s.ctx.borrow_mut() = Some(ctx);
        *s.swap.borrow_mut() = Some(swap);
        *s.dxgi_mgr.borrow_mut() = mgr;
    }
    true
}

// Present có kiểm tra: GPU bị reset / rút card -> yêu cầu dựng lại hình nền (có giới hạn tần suất)
fn present_checked(sync: u32) {
    let s = st();
    let Some(swap) = s.swap.borrow().clone() else { return };
    let hr = unsafe { swap.Present(sync, DXGI_PRESENT(0)) };
    if hr == DXGI_ERROR_DEVICE_REMOVED || hr == DXGI_ERROR_DEVICE_RESET {
        let now = tick();
        if now.wrapping_sub(s.last_reset_tick.get()) > 5000 {
            s.last_reset_tick.set(now);
            log(&format!("Live wallpaper: GPU reset ({:?}) -> dựng lại", hr));
            post_host(WM_APP_REAPPLY, 0, 0);
        }
    }
}

fn present_cached_image() {
    let s = st();
    let (Some(ctx), Some(swap), Some(img)) = (s.ctx.borrow().clone(), s.swap.borrow().clone(), s.img_tex.borrow().clone()) else {
        return;
    };
    let (iw, ih) = (s.img_w.get(), s.img_h.get());
    if iw == 0 || ih == 0 {
        return;
    }
    unsafe {
        let Ok(back) = swap.GetBuffer::<ID3D11Texture2D>(0) else { return };
        // Ảnh đã được co sẵn theo kiểu "phủ kín" (cover): chỉ cần cắt phần giữa cho vừa màn hình.
        let (w, h) = (s.w.get() as u32, s.h.get() as u32);
        let crop_w = iw.min(w);
        let crop_h = ih.min(h);
        let left = (iw - crop_w) / 2;
        let top = (ih - crop_h) / 2;
        let bx = D3D11_BOX { left, top, front: 0, right: left + crop_w, bottom: top + crop_h, back: 1 };
        ctx.CopySubresourceRegion(&back, 0, (w - crop_w) / 2, (h - crop_h) / 2, 0, &img, 0, Some(&bx));
    }
    present_checked(1);
}

fn load_image_wallpaper(path: &str) -> bool {
    let s = st();
    if s.dev.borrow().is_none() && !init_wallpaper_d3d() {
        return false;
    }
    release_wallpaper_media();
    let Some(dev) = s.dev.borrow().clone() else { return false };
    unsafe {
        let Ok(wic) = CoCreateInstance::<_, IWICImagingFactory>(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) else {
            return false;
        };
        let Ok(decoder) =
            wic.CreateDecoderFromFilename(&HSTRING::from(path), None, GENERIC_READ, WICDecodeMetadataCacheOnLoad)
        else {
            return false;
        };
        let Ok(frame) = decoder.GetFrame(0) else { return false };
        let (mut ow, mut oh) = (0u32, 0u32);
        if frame.GetSize(&mut ow, &mut oh).is_err() || ow == 0 || oh == 0 {
            return false;
        }
        // co ảnh về đúng cỡ "phủ kín màn hình" ngay lúc giải mã -> không giữ ảnh gốc khổng lồ trong RAM
        let (w, h) = (s.w.get() as f32, s.h.get() as f32);
        let scale = (w / ow as f32).max(h / oh as f32);
        let sw = (s.w.get() as u32).max((ow as f32 * scale).round() as u32);
        let sh = (s.h.get() as u32).max((oh as f32 * scale).round() as u32);

        let Ok(mut src) = frame.cast::<IWICBitmapSource>() else { return false };
        if let Ok(scaler) = wic.CreateBitmapScaler() {
            if scaler.Initialize(&frame, sw, sh, WICBitmapInterpolationModeCubic).is_ok() {
                if let Ok(sc) = scaler.cast::<IWICBitmapSource>() {
                    src = sc;
                }
            }
        }
        let Ok(conv) = wic.CreateFormatConverter() else { return false };
        if conv
            .Initialize(&src, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)
            .is_err()
        {
            return false;
        }
        let (mut fw, mut fh) = (0u32, 0u32);
        if conv.GetSize(&mut fw, &mut fh).is_err() || fw == 0 || fh == 0 {
            return false;
        }
        let stride = fw * 4;
        let mut pixels = vec![0u8; stride as usize * fh as usize];
        if conv.CopyPixels(std::ptr::null(), stride, &mut pixels).is_err() {
            return false;
        }
        let td = D3D11_TEXTURE2D_DESC {
            Width: fw,
            Height: fh,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            ..Default::default()
        };
        let init = D3D11_SUBRESOURCE_DATA { pSysMem: pixels.as_ptr() as *const c_void, SysMemPitch: stride, SysMemSlicePitch: 0 };
        let mut tex: Option<ID3D11Texture2D> = None;
        if dev.CreateTexture2D(&td, Some(&init), Some(&mut tex)).is_err() || tex.is_none() {
            return false;
        }
        *s.img_tex.borrow_mut() = tex;
        s.img_w.set(fw);
        s.img_h.set(fh);
        s.wp_type.set(WpType::Image);
    }
    present_cached_image();
    true
}

fn file_url_from_path(path: &str) -> String {
    let unc = path.starts_with("\\\\");
    let mut out = String::from(if unc { "file:" } else { "file:///" });
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    for &c in path.as_bytes() {
        if c == b'\\' {
            out.push('/');
        } else if c.is_ascii_alphanumeric() || (c != 0 && b"-_.~/:!$&'()*+,;=@".contains(&c)) {
            out.push(c as char);
        } else {
            out.push('%');
            out.push(HEX[(c >> 4) as usize & 0xF] as char);
            out.push(HEX[c as usize & 0xF] as char);
        }
    }
    out
}

fn load_video_wallpaper(path: &str) -> bool {
    let s = st();
    unsafe {
        if !s.mf_started.get() && MFStartup(MF_VERSION, MFSTARTUP_FULL).is_ok() {
            s.mf_started.set(true);
        }
        if !s.mf_started.get() {
            return false;
        }
        if s.dev.borrow().is_none() && !init_wallpaper_d3d() {
            return false;
        }
        release_wallpaper_media();

        let Ok(factory) =
            CoCreateInstance::<_, IMFMediaEngineClassFactory>(&CLSID_MFMediaEngineClassFactory, None, CLSCTX_INPROC_SERVER)
        else {
            return false;
        };
        let mut attrs: Option<IMFAttributes> = None;
        if MFCreateAttributes(&mut attrs, 4).is_err() {
            return false;
        }
        let Some(attrs) = attrs else { return false };
        let notify: IMFMediaEngineNotify = EngineNotify.into();
        let _ = attrs.SetUnknown(&MF_MEDIA_ENGINE_CALLBACK, &notify);
        if let Some(m) = s.dxgi_mgr.borrow().as_ref() {
            let _ = attrs.SetUnknown(&MF_MEDIA_ENGINE_DXGI_MANAGER, m);
        }
        let _ = attrs.SetUINT32(&MF_MEDIA_ENGINE_VIDEO_OUTPUT_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM.0 as u32);
        let engine = match factory.CreateInstance(0, &attrs) {
            Ok(e) => e,
            Err(e) => {
                log(&format!("Live wallpaper: IMFMediaEngine create failed {:?}", e.code()));
                return false;
            }
        };
        let _ = engine.SetLoop(false); // tự phát lại khi hết video (sự kiện ENDED)
        let _ = engine.SetAutoPlay(true);
        let _ = engine.SetMuted(true); // hình nền không bao giờ phát tiếng
        let _ = engine.SetVolume(0.0);
        let url = BSTR::from(file_url_from_path(path));
        if engine.SetSource(&url).is_err() {
            let _ = engine.Shutdown();
            return false;
        }
        s.wp_type.set(WpType::Video);
        s.load_tick.set(tick());
        let _ = engine.Load();
        let _ = engine.Play();
        *s.engine.borrow_mut() = Some(engine);
    }
    true
}

// Lấy khung hình mới (nếu có) và đưa lên màn hình. force = vẽ lại dù chưa có khung mới (WM_PAINT, khung đầu tiên).
fn tick_video_frame(force: bool) {
    let s = st();
    if s.wp_type.get() != WpType::Video {
        return;
    }
    let (Some(engine), Some(swap)) = (s.engine.borrow().clone(), s.swap.borrow().clone()) else { return };

    // 3 giây mà chưa có khung hình nào -> định dạng này Media Foundation không phát được: chuyển sang Chromium
    if !s.first_frame.get() && s.load_tick.get() != 0 && tick().wrapping_sub(s.load_tick.get()) > 3000 {
        s.load_tick.set(0);
        post_host(WM_APP_WP_FB_FALLBACK, 0, 0);
        return;
    }
    unsafe {
        // OnVideoStreamTick trả S_FALSE khi chưa có khung mới; windows-rs coi S_FALSE là thành công nên phải gọi trực tiếp
        let mut pts: i64 = 0;
        let hr = (Interface::vtable(&engine).OnVideoStreamTick)(Interface::as_raw(&engine), &mut pts);
        if hr != S_OK && !force {
            return;
        }
        let Ok(back) = swap.GetBuffer::<ID3D11Texture2D>(0) else { return };

        let (w, h) = (s.w.get(), s.h.get());
        let (mut vw, mut vh) = (0u32, 0u32);
        let _ = engine.GetNativeVideoSize(Some(&mut vw), Some(&mut vh));
        let mut dst = RECT { left: 0, top: 0, right: w, bottom: h };
        if vw > 0 && vh > 0 {
            // phủ kín màn hình, cắt phần thừa ở giữa
            let scale = (w as f32 / vw as f32).max(h as f32 / vh as f32);
            let dw = (vw as f32 * scale).round() as i32;
            let dh = (vh as f32 * scale).round() as i32;
            dst.left = (w - dw) / 2;
            dst.top = (h - dh) / 2;
            dst.right = dst.left + dw;
            dst.bottom = dst.top + dh;
        }
        let border = MFARGB { rgbBlue: 0, rgbGreen: 0, rgbRed: 0, rgbAlpha: 255 };

        // Thường giải mã thẳng vào back buffer (không tốn thêm bộ nhớ). Nếu GPU từ chối thì dùng một texture trung gian.
        let xfer = s.xfer_tex.borrow().clone();
        let mut res = match &xfer {
            Some(t) => engine.TransferVideoFrame(t, None, &dst, Some(&border)),
            None => engine.TransferVideoFrame(&back, None, &dst, Some(&border)),
        };
        if let (Err(e), None, Some(dev)) = (&res, &xfer, s.dev.borrow().clone()) {
            let td = D3D11_TEXTURE2D_DESC {
                Width: w as u32,
                Height: h as u32,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
                ..Default::default()
            };
            let mut tex: Option<ID3D11Texture2D> = None;
            if dev.CreateTexture2D(&td, None, Some(&mut tex)).is_ok() {
                if let Some(t) = tex {
                    log(&format!("Live wallpaper: dùng texture trung gian ({:?})", e.code()));
                    res = engine.TransferVideoFrame(&t, None, &dst, Some(&border));
                    *s.xfer_tex.borrow_mut() = Some(t);
                }
            }
        }
        match res {
            Ok(()) => {
                if let (Some(t), Some(ctx)) = (s.xfer_tex.borrow().clone(), s.ctx.borrow().clone()) {
                    ctx.CopyResource(&back, &t);
                }
                present_checked(0); // không chờ VSync: không chặn luồng giao diện
                s.first_frame.set(true);
            }
            Err(e) => {
                let n = s.transfer_fails.get();
                s.transfer_fails.set(n + 1);
                if n < 5 {
                    log(&format!("Live wallpaper: TransferVideoFrame failed {:?}", e.code()));
                }
            }
        }
    }
}

fn is_video_file(path: &str) -> bool {
    let Some(dot) = path.rfind('.') else { return false };
    let ext = path[dot..].to_ascii_lowercase();
    [".mp4", ".mkv", ".webm", ".mov", ".avi", ".wmv", ".m4v"].contains(&ext.as_str())
}

unsafe extern "system" fn wallpaper_wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_PAINT {
        let mut ps = PAINTSTRUCT::default();
        BeginPaint(hwnd, &mut ps);
        match st().wp_type.get() {
            WpType::Image => present_cached_image(),
            WpType::Video => tick_video_frame(true),
            _ => {}
        }
        let _ = EndPaint(hwnd, &ps);
        return LRESULT(0);
    }
    if msg == WM_ERASEBKGND {
        return LRESULT(1);
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

// ---- Lưu / đọc hình nền đã chọn (wallpaper.dat: UTF-16 có BOM, giữ định dạng cũ)
fn save_wallpaper_config() {
    let file = data_file("wallpaper.dat");
    let p = path_str();
    if p.is_empty() {
        let _ = std::fs::remove_file(&file);
        return;
    }
    let mut bytes: Vec<u8> = Vec::new();
    bytes.extend_from_slice(&0xFEFFu16.to_le_bytes());
    for u in p.encode_utf16() {
        bytes.extend_from_slice(&u.to_le_bytes());
    }
    write_atomic(&file, &bytes);
}

fn load_wallpaper_config() -> String {
    let Ok(raw) = std::fs::read(data_file("wallpaper.dat")) else { return String::new() };
    if raw.len() < 2 {
        return String::new();
    }
    let u: Vec<u16> = raw.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    let mut s = String::from_utf16_lossy(&u);
    if s.starts_with('\u{FEFF}') {
        s.remove(0);
    }
    let s = trim_path(&s);
    if file_exists(&s) {
        s
    } else {
        String::new()
    }
}

// ============================================================================
// BẢO MẬT: chữ ký số của chính app và của trình duyệt dự phòng
// ============================================================================
#[derive(PartialEq, Eq)]
enum SigResult {
    Valid,
    Unsigned,
    Tampered,
    Other,
}

fn check_file_signature(path: &str) -> SigResult {
    const TRUST_E_BAD_DIGEST: i32 = 0x80096010u32 as i32;
    const TRUST_E_NOSIGNATURE: i32 = 0x800B0100u32 as i32;
    const TRUST_E_EXPLICIT_DISTRUST: i32 = 0x800B0111u32 as i32;
    let wpath = wide(path);
    unsafe {
        let mut fi = WINTRUST_FILE_INFO {
            cbStruct: std::mem::size_of::<WINTRUST_FILE_INFO>() as u32,
            pcwszFilePath: PCWSTR(wpath.as_ptr()),
            ..Default::default()
        };
        let mut wd = WINTRUST_DATA {
            cbStruct: std::mem::size_of::<WINTRUST_DATA>() as u32,
            dwUIChoice: WTD_UI_NONE,
            fdwRevocationChecks: WTD_REVOKE_NONE, // không gọi mạng
            dwUnionChoice: WTD_CHOICE_FILE,
            dwStateAction: WTD_STATEACTION_VERIFY,
            dwProvFlags: WTD_CACHE_ONLY_URL_RETRIEVAL | WTD_REVOCATION_CHECK_NONE,
            ..Default::default()
        };
        wd.Anonymous.pFile = &mut fi;
        let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
        let invalid = HWND(-1isize as *mut c_void);
        let r = WinVerifyTrust(invalid, &mut action, &mut wd as *mut WINTRUST_DATA as *mut c_void);
        wd.dwStateAction = WTD_STATEACTION_CLOSE;
        WinVerifyTrust(invalid, &mut action, &mut wd as *mut WINTRUST_DATA as *mut c_void);
        match r {
            0 => SigResult::Valid,
            TRUST_E_NOSIGNATURE => SigResult::Unsigned,
            TRUST_E_BAD_DIGEST | TRUST_E_EXPLICIT_DISTRUST => SigResult::Tampered,
            _ => SigResult::Other,
        }
    }
}

fn self_exe_path() -> String {
    std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()
}

// ============================================================================
// TRÌNH PHÁT DỰ PHÒNG BẰNG CHROMIUM (VP9 / AV1 / MKV / HEVC 10-bit...)
// Chỉ dùng khi Media Foundation không phát được. Tốn RAM hơn nhiều so với đường chính.
// ============================================================================
fn in_env_folder(var: &str, tail: &str) -> Option<String> {
    let base = std::env::var(var).ok()?;
    let p = format!("{}{}", base, tail);
    if file_exists(&p) {
        Some(p)
    } else {
        None
    }
}

fn from_app_paths(root: HKEY, exe_name: &str) -> Option<String> {
    let key = HSTRING::from(format!("Software\\Microsoft\\Windows\\CurrentVersion\\App Paths\\{}", exe_name));
    for view in [0u32, 0x0001_0000 /* RRF_SUBKEY_WOW6464KEY */, 0x0002_0000 /* RRF_SUBKEY_WOW6432KEY */] {
        let mut buf = [0u16; 520];
        let mut bytes = (std::mem::size_of_val(&buf) - 2) as u32;
        let flags = REG_ROUTINE_FLAGS(RRF_RT_REG_SZ.0 | RRF_RT_REG_EXPAND_SZ.0 | view);
        let r = unsafe {
            RegGetValueW(root, &key, PCWSTR::null(), flags, None, Some(buf.as_mut_ptr() as *mut c_void), Some(&mut bytes))
        };
        if r == ERROR_SUCCESS && buf[0] != 0 {
            let mut p = trim_path(&from_wide(&buf));
            if let Some(e) = p.to_ascii_lowercase().find(".exe") {
                p.truncate(e + 4);
            }
            if file_exists(&p) {
                return Some(p);
            }
        }
    }
    None
}

fn find_coccoc() -> Option<String> {
    let tail = "\\CocCoc\\Browser\\Application\\browser.exe";
    in_env_folder("LOCALAPPDATA", tail)
        .or_else(|| in_env_folder("ProgramFiles", tail))
        .or_else(|| in_env_folder("ProgramFiles(x86)", tail))
        .or_else(|| from_app_paths(HKEY_CURRENT_USER, "browser.exe"))
        .or_else(|| from_app_paths(HKEY_LOCAL_MACHINE, "browser.exe"))
}

fn find_chrome() -> Option<String> {
    let tail = "\\Google\\Chrome\\Application\\chrome.exe";
    in_env_folder("ProgramFiles", tail)
        .or_else(|| in_env_folder("ProgramFiles(x86)", tail))
        .or_else(|| in_env_folder("LOCALAPPDATA", tail))
        .or_else(|| from_app_paths(HKEY_LOCAL_MACHINE, "chrome.exe"))
        .or_else(|| from_app_paths(HKEY_CURRENT_USER, "chrome.exe"))
}

fn find_edge() -> Option<String> {
    let tail = "\\Microsoft\\Edge\\Application\\msedge.exe";
    in_env_folder("ProgramFiles(x86)", tail)
        .or_else(|| in_env_folder("ProgramFiles", tail))
        .or_else(|| from_app_paths(HKEY_LOCAL_MACHINE, "msedge.exe"))
        .or_else(|| from_app_paths(HKEY_CURRENT_USER, "msedge.exe"))
}

// Chỉ dùng trình duyệt có chữ ký số hợp lệ (chống bị tráo bằng tệp lạ). Thứ tự: Cốc Cốc, Chrome, Edge.
fn resolve_browser() -> Option<String> {
    let finders: [fn() -> Option<String>; 3] = [find_coccoc, find_chrome, find_edge];
    for f in finders {
        if let Some(exe) = f() {
            if check_file_signature(&exe) == SigResult::Valid {
                return Some(exe);
            }
            log(&format!("Bảo mật: bỏ qua trình duyệt vì chữ ký không hợp lệ: {}", exe));
        }
    }
    None
}

fn html_escape_attr(s: &str) -> String {
    s.replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;").replace('>', "&gt;")
}

unsafe extern "system" fn enum_player_proc(hwnd: HWND, lp: LPARAM) -> BOOL {
    if !class_name(hwnd).starts_with("Chrome_WidgetWin_") {
        return BOOL(1);
    }
    let mut title = [0u16; 128];
    let n = GetWindowTextW(hwnd, &mut title);
    if n > 0 && String::from_utf16_lossy(&title[..n as usize]).contains(PLAYER_TITLE) {
        (*(lp.0 as *mut Vec<HWND>)).push(hwnd);
    }
    BOOL(1)
}

unsafe extern "system" fn enum_top_for_children_proc(hwnd: HWND, lp: LPARAM) -> BOOL {
    let cls = class_name(hwnd);
    if cls == "WorkerW" || cls == "Progman" {
        let _ = EnumChildWindows(hwnd, Some(enum_player_proc), lp);
    }
    BOOL(1)
}

// Cửa sổ player có thể là cửa sổ cấp cao nhất (mới mở) hoặc con của Progman/WorkerW (đã gắn)
fn find_player_windows() -> Vec<HWND> {
    let mut v: Vec<HWND> = Vec::new();
    unsafe {
        let lp = LPARAM(&mut v as *mut Vec<HWND> as isize);
        let _ = EnumWindows(Some(enum_player_proc), lp);
        let _ = EnumWindows(Some(enum_top_for_children_proc), lp);
    }
    v
}

fn player_watcher(gen: u64) {
    for _ in 0..150 {
        // tối đa ~15 giây
        if G_FB_GEN.load(Ordering::SeqCst) != gen {
            return;
        }
        let v = find_player_windows();
        if let Some(h) = v.first() {
            post_host(WM_APP_WP_FB_READY, h.0 as usize, gen as isize);
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    if G_FB_GEN.load(Ordering::SeqCst) == gen {
        post_host(WM_APP_WP_FB_READY, 0, gen as isize);
    }
}

fn attach_chromium_window(fb: HWND) -> bool {
    unsafe {
        let mut style = GetWindowLongPtrW(fb, GWL_STYLE);
        style &= !((WS_CAPTION | WS_THICKFRAME | WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX | WS_POPUP).0 as isize);
        style |= (WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS).0 as isize;
        SetWindowLongPtrW(fb, GWL_STYLE, style);
        let mut ex = GetWindowLongPtrW(fb, GWL_EXSTYLE);
        ex &= !((WS_EX_APPWINDOW | WS_EX_WINDOWEDGE | WS_EX_CLIENTEDGE | WS_EX_DLGMODALFRAME).0 as isize);
        ex |= (WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW).0 as isize;
        SetWindowLongPtrW(fb, GWL_EXSTYLE, ex);
        let ok = attach_to_desktop(fb);
        if ok {
            log("Live wallpaper: Chromium player attached");
        } else {
            let _ = ShowWindow(fb, SW_HIDE); // Explorer chưa sẵn sàng: đừng để cửa sổ toàn màn hình đè lên desktop
        }
        ok
    }
}

fn enforce_chromium_bounds() {
    let s = st();
    let fb = s.fb_hwnd.get();
    unsafe {
        if fb.0.is_null() || !IsWindow(fb).as_bool() || !IsWindowVisible(fb).as_bool() {
            return;
        }
        let mut rc = RECT::default();
        let _ = GetWindowRect(fb, &mut rc);
        let mon = s.mon.get();
        let (w, h) = (s.w.get(), s.h.get());
        if rc.left != mon.left || rc.top != mon.top || rc.right - rc.left != w || rc.bottom - rc.top != h {
            let mut o = POINT { x: mon.left, y: mon.top };
            if let Ok(host) = GetParent(fb) {
                if !host.0.is_null() {
                    let _ = ScreenToClient(host, &mut o);
                }
            }
            let _ = SetWindowPos(fb, HWND::default(), o.x, o.y, w, h, SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW);
        }
    }
}

fn stop_chromium_player() {
    let s = st();
    if !s.chromium_used.get() {
        return; // chưa từng mở: khỏi quét cửa sổ
    }
    G_FB_GEN.fetch_add(1, Ordering::SeqCst);
    let mut targets = find_player_windows();
    let fb = s.fb_hwnd.get();
    unsafe {
        if !fb.0.is_null() && IsWindow(fb).as_bool() {
            targets.push(fb);
        }
        let mut pids: Vec<u32> = Vec::new();
        if s.fb_pid.get() != 0 {
            pids.push(s.fb_pid.get());
        }
        for h in targets {
            let mut pid = 0u32;
            GetWindowThreadProcessId(h, Some(&mut pid));
            if pid != 0 {
                pids.push(pid);
            }
            let _ = PostMessageW(h, WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        pids.sort_unstable();
        pids.dedup();
        for pid in pids {
            let Ok(hp) = OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_TERMINATE, false, pid) else { continue };
            if WaitForSingleObject(hp, 250) == WAIT_TIMEOUT {
                let _ = TerminateProcess(hp, 0);
                WaitForSingleObject(hp, 1500);
            }
            let _ = CloseHandle(hp);
        }
    }
    s.fb_hwnd.set(HWND::default());
    s.fb_pid.set(0);
    s.chromium_used.set(false);
}

// Trả về false (và đặt wp_type = None) nếu không mở được player.
fn start_chromium_player(path: &str) -> bool {
    let s = st();
    stop_chromium_player();
    let Some(exe) = resolve_browser() else {
        log("Live wallpaper: không có Cốc Cốc/Chrome/Edge để phát dự phòng");
        s.wp_type.set(WpType::None);
        return false;
    };
    let dir = data_dir();
    let html_path = dir.join("wp_player.html");
    let html = format!(
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>{title}</title>\
<style>html,body{{margin:0;height:100%;overflow:hidden;background:#000;cursor:none}}\
video{{position:fixed;inset:0;width:100vw;height:100vh;object-fit:cover;background:#000}}</style></head><body>\
<video id=\"v\" src=\"{src}\" autoplay loop muted playsinline></video>\
<script>var v=document.getElementById('v');v.muted=true;v.loop=true;v.play().catch(function(){{}});\
document.addEventListener('visibilitychange',function(){{if(document.hidden)v.pause();else v.play().catch(function(){{}});}});\
</script></body></html>",
        title = PLAYER_TITLE,
        src = html_escape_attr(&file_url_from_path(path))
    );
    if !write_atomic(&html_path, html.as_bytes()) {
        s.wp_type.set(WpType::None);
        return false;
    }
    let n = s.launch_no.get();
    s.launch_no.set(n.wrapping_add(1));
    // luân phiên 2 hồ sơ để không đụng hồ sơ của lần phát trước đang tắt dở
    let profile = dir.join(format!("WallpaperPlayerProfile{}", n & 1));
    let mon = s.mon.get();
    let cmd = format!(
        "\"{exe}\" --user-data-dir=\"{profile}\" --app=\"{url}\" --kiosk --start-fullscreen --new-window \
--autoplay-policy=no-user-gesture-required --mute-audio \
--disable-features=CalculateNativeWinOcclusion,Translate,HardwareMediaKeyHandling \
--no-first-run --no-default-browser-check --disable-infobars --force-device-scale-factor=1 --disable-extensions \
--disable-sync --disable-background-networking --disable-component-update --disable-default-apps --disable-breakpad \
--renderer-process-limit=1 --disable-background-timer-throttling --disable-renderer-backgrounding \
--disable-backgrounding-occluded-windows --ignore-gpu-blocklist --enable-gpu-rasterization --enable-zero-copy \
--use-angle=d3d11 --enable-features=PlatformHEVCDecoderSupport --disable-pinch \
--window-position={x},{y} --window-size={w},{h}",
        exe = exe,
        profile = profile.display(),
        url = file_url_from_path(&html_path.to_string_lossy()),
        x = mon.left,
        y = mon.top,
        w = s.w.get(),
        h = s.h.get()
    );
    let mut buf = wide(&cmd);
    unsafe {
        let si = STARTUPINFOW { cb: std::mem::size_of::<STARTUPINFOW>() as u32, ..Default::default() };
        let mut pi = PROCESS_INFORMATION::default();
        if let Err(e) = CreateProcessW(
            PCWSTR::null(),
            PWSTR(buf.as_mut_ptr()),
            None,
            None,
            false,
            CREATE_NO_WINDOW,
            None,
            PCWSTR::null(),
            &si,
            &mut pi,
        ) {
            log(&format!("Live wallpaper: không chạy được trình duyệt phát dự phòng ({:?})", e.code()));
            s.wp_type.set(WpType::None);
            return false;
        }
        let _ = CloseHandle(pi.hThread);
        let _ = CloseHandle(pi.hProcess);
    }
    s.chromium_used.set(true);
    s.wp_type.set(WpType::Chromium);
    let gen = G_FB_GEN.load(Ordering::SeqCst);
    let _ = std::thread::Builder::new().spawn(move || player_watcher(gen));
    true
}

// ============================================================================
// PHÁT HIỆN "DESKTOP BỊ CHE": cửa sổ khác phủ kín màn hình (game, video toàn màn hình, ứng dụng phóng to)
// ============================================================================
struct CoverCtx {
    remaining: HRGN,
}

unsafe extern "system" fn enum_cover_proc(hwnd: HWND, lp: LPARAM) -> BOOL {
    let ctx = &mut *(lp.0 as *mut CoverCtx);
    let cls = class_name(hwnd);
    if cls == "Progman" {
        return BOOL(0); // từ lớp desktop trở xuống không còn che được gì
    }
    const SKIP: [&str; 10] = [
        "WorkerW",
        "Shell_TrayWnd",
        "Shell_SecondaryTrayWnd",
        "Windows.UI.Core.CoreWindow",
        "XamlExplorerHostIslandWindow",
        "MultitaskingViewFrame",
        "TaskSwitcherWnd",
        "ForegroundStaging",
        "ScreenClippingHost",
        "NotifyIconOverflowWindow",
    ];
    if SKIP.contains(&cls.as_str()) || cls == "TopLevelWindowForOverflowXamlIsland" {
        return BOOL(1); // thanh tác vụ và lớp phủ hệ thống không tính là "che desktop"
    }
    let s = st();
    if hwnd == host_hwnd() || hwnd == s.wp_hwnd.get() || hwnd == s.fb_hwnd.get() {
        return BOOL(1);
    }
    if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
        return BOOL(1);
    }
    let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
    if ex & (WS_EX_TRANSPARENT.0 | WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) != 0 {
        return BOOL(1);
    }
    let mut cloaked = 0u32;
    if DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &mut cloaked as *mut u32 as *mut c_void, 4).is_ok() && cloaked != 0 {
        return BOOL(1);
    }
    let mut rc = RECT::default();
    if DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS, &mut rc as *mut RECT as *mut c_void, std::mem::size_of::<RECT>() as u32)
        .is_err()
        && GetWindowRect(hwnd, &mut rc).is_err()
    {
        return BOOL(1);
    }
    if rc.right - rc.left < 8 || rc.bottom - rc.top < 8 {
        return BOOL(1);
    }
    let win = CreateRectRgn(rc.left, rc.top, rc.right, rc.bottom);
    if !win.is_invalid() {
        CombineRgn(ctx.remaining, ctx.remaining, win, RGN_DIFF);
        let _ = DeleteObject(win);
    }
    let mut bx = RECT::default();
    if GetRgnBox(ctx.remaining, &mut bx) == NULLREGION {
        return BOOL(0);
    }
    BOOL(1)
}

// Desktop chỉ bị coi là "che hoàn toàn" khi các cửa sổ phủ kín cả màn hình. Còn một khoảng hở nhìn thấy desktop thì nền vẫn chạy.
fn is_desktop_covered() -> bool {
    let mon = st().mon.get();
    unsafe {
        let remaining = CreateRectRgn(mon.left, mon.top, mon.right, mon.bottom);
        if remaining.is_invalid() {
            return false;
        }
        let mut ctx = CoverCtx { remaining };
        let _ = EnumWindows(Some(enum_cover_proc), LPARAM(&mut ctx as *mut CoverCtx as isize));
        let mut bx = RECT::default();
        let t = GetRgnBox(remaining, &mut bx);
        let _ = DeleteObject(remaining);
        if t == NULLREGION {
            return true;
        }
        // phần hở quá nhỏ (viền do làm tròn) vẫn coi là kín
        (bx.right - bx.left) < 6 || (bx.bottom - bx.top) < 6
    }
}

// ============================================================================
// ĐIỀU PHỐI HÌNH NỀN: timer, tạm dừng, áp dụng, gỡ
// ============================================================================
fn set_timer_state(id: usize, want: bool, cur: &Cell<bool>, ms: u32) {
    let h = host_hwnd();
    if h.0.is_null() {
        return;
    }
    unsafe {
        if want && !cur.get() {
            SetTimer(h, id, ms, None);
        } else if !want && cur.get() {
            let _ = KillTimer(h, id);
        }
    }
    cur.set(want);
}

// Timer chỉ chạy khi thật sự cần: không hình nền = không đánh thức CPU; ảnh = chỉ timer theo dõi 400 ms;
// video = thêm timer khung hình, và dừng hẳn khi bị che.
fn sync_timers() {
    let s = st();
    set_timer_state(T_FRAME, s.wp_type.get() == WpType::Video && !s.occluded.get(), &s.frame_timer, 16);
    set_timer_state(T_WATCH, s.wp_type.get() != WpType::None, &s.watch_timer, 400);
}

fn set_occluded(occ: bool) {
    let s = st();
    if occ == s.occluded.get() {
        return;
    }
    s.occluded.set(occ);
    let fb = s.fb_hwnd.get();
    match s.wp_type.get() {
        WpType::Video => {
            if let Some(e) = s.engine.borrow().clone() {
                unsafe {
                    if occ {
                        let _ = e.Pause();
                    } else {
                        let _ = e.Play();
                    }
                }
            }
        }
        WpType::Chromium => unsafe {
            if !fb.0.is_null() && IsWindow(fb).as_bool() {
                let _ = ShowWindow(fb, if occ { SW_HIDE } else { SW_SHOWNOACTIVATE });
            }
        },
        _ => {}
    }
    sync_timers();
    if occ {
        trim_memory(); // đang bị che (chơi game...): nhả bớt bộ nhớ
    }
}

fn schedule_retry() {
    let s = st();
    let h = host_hwnd();
    if h.0.is_null() {
        return;
    }
    let n = s.retry_tries.get() + 1;
    s.retry_tries.set(n);
    if n > 10 {
        s.retry_tries.set(0);
        notify(
            "Live wallpaper",
            tr(
                "Explorer chưa sẵn sàng nên chưa gắn được hình nền. Hãy chọn lại hình nền từ menu khay.",
                "Explorer is not ready, so the wallpaper could not be attached. Choose it again from the tray menu.",
            ),
        );
        return;
    }
    unsafe {
        SetTimer(h, T_RETRY, 2000, None);
    }
}

fn apply_wallpaper(path: &str, persist: bool) {
    let s = st();
    stop_chromium_player();
    s.load_tick.set(0);
    s.occluded.set(false);
    s.occ_streak.set(0);
    s.wp_type.set(WpType::None);

    if path.is_empty() || !file_exists(path) {
        // gỡ hình nền: giải phóng hết GPU / Media Foundation
        s.path.borrow_mut().clear();
        release_wallpaper_d3d();
        stop_media_foundation();
        show_wp_window(false);
        if persist {
            save_wallpaper_config();
        }
        sync_timers();
        trim_memory();
        return;
    }

    *s.path.borrow_mut() = path.to_string();
    if persist {
        save_wallpaper_config();
    }

    if !attach_wallpaper_window() {
        // Explorer chưa sẵn sàng
        show_wp_window(false);
        sync_timers();
        schedule_retry();
        return;
    }

    s.retry_tries.set(0);
    let video = is_video_file(path);
    let mut loaded;
    if video {
        loaded = load_video_wallpaper(path);
        if !loaded {
            // thiếu Media Foundation / codec ngay từ đầu -> thử Chromium
            release_wallpaper_d3d();
            stop_media_foundation();
            show_wp_window(false);
            loaded = start_chromium_player(path);
        }
    } else {
        loaded = load_image_wallpaper(path);
    }

    if !loaded {
        s.wp_type.set(WpType::None);
        release_wallpaper_d3d();
        stop_media_foundation();
        show_wp_window(false);
        notify(
            tr("Không phát được hình nền", "Could not play the wallpaper"),
            if video {
                tr(
                    "Định dạng video này không phát được và máy không có Cốc Cốc / Chrome / Edge để phát dự phòng.",
                    "This video format cannot be played and no Cốc Cốc / Chrome / Edge is available as a fallback.",
                )
            } else {
                tr("Không mở được ảnh này.", "This image could not be opened.")
            },
        );
    }
    sync_timers();
    unsafe {
        SetTimer(host_hwnd(), T_TRIM, 6000, None);
    }
}

fn relayout_wallpaper() {
    // đổi độ phân giải / màn hình chính / Explorer khởi động lại
    let s = st();
    update_monitor();
    let p = path_str();
    if p.is_empty() {
        return;
    }
    let fb = s.fb_hwnd.get();
    if s.wp_type.get() == WpType::Chromium && !fb.0.is_null() && unsafe { IsWindow(fb).as_bool() } {
        attach_chromium_window(fb);
        return;
    }
    apply_wallpaper(&p, false); // swap chain phụ thuộc kích thước màn hình nên dựng lại
}

fn watch_tick() {
    let s = st();
    let pm = unsafe { FindWindowW(w!("Progman"), PCWSTR::null()) }.unwrap_or_default();
    let last = s.last_progman.get();
    if !pm.0.is_null() && !last.0.is_null() && pm != last {
        // Explorer đã khởi động lại: Progman mới -> gắn lại hình nền
        s.last_progman.set(pm);
        relayout_wallpaper();
        return;
    }
    if !pm.0.is_null() {
        s.last_progman.set(pm);
    }
    if s.wp_type.get() == WpType::Chromium {
        enforce_chromium_bounds();
    }
    // Chống nháy: chỉ coi là bị che khi cửa sổ toàn màn hình giữ liên tục đủ lâu
    // (Alt+Tab, Win+Tab, chụp màn hình chỉ che thoáng qua). Chromium chờ lâu hơn vì ẩn/hiện nó tốn công.
    let raw = s.auto_pause.get() && is_desktop_covered();
    s.occ_streak.set(if raw { s.occ_streak.get() + 1 } else { 0 });
    let need = if s.wp_type.get() == WpType::Chromium { 25 } else { 6 };
    set_occluded(raw && s.occ_streak.get() >= need);
}

// ============================================================================
// HỘP THOẠI CHỌN TỆP (IFileOpenDialog: theo giao diện sáng/tối của Windows)
// ============================================================================
fn pick_wallpaper_file() -> Option<String> {
    unsafe {
        let dlg: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        // Cửa sổ chủ vô hình luôn nằm trên cùng: bảo đảm hộp thoại hiện ra phía trước
        let inst = GetModuleHandleW(PCWSTR::null()).unwrap_or_default();
        let owner = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            w!("STATIC"),
            w!(""),
            WS_POPUP,
            0,
            0,
            0,
            0,
            HWND::default(),
            None,
            inst,
            None,
        )
        .unwrap_or_default();
        if !owner.0.is_null() {
            let _ = ShowWindow(owner, SW_SHOWNOACTIVATE);
        }
        let opts = dlg.GetOptions().unwrap_or_default();
        let _ = dlg.SetOptions(opts | FOS_FORCEFILESYSTEM | FOS_FILEMUSTEXIST | FOS_PATHMUSTEXIST | FOS_NOCHANGEDIR);
        let title = HSTRING::from(tr("Chọn video hoặc ảnh làm hình nền màn hình chính", "Choose a video or image as your desktop wallpaper"));
        let _ = dlg.SetTitle(&title);
        let names = [
            HSTRING::from(tr("Video & ảnh", "Videos & images")),
            HSTRING::from(tr("Video", "Videos")),
            HSTRING::from(tr("Ảnh", "Images")),
            HSTRING::from(tr("Tất cả tệp", "All files")),
        ];
        let specs = [
            HSTRING::from("*.mp4;*.mkv;*.webm;*.mov;*.avi;*.wmv;*.m4v;*.png;*.jpg;*.jpeg;*.webp;*.bmp;*.tif;*.tiff"),
            HSTRING::from("*.mp4;*.mkv;*.webm;*.mov;*.avi;*.wmv;*.m4v"),
            HSTRING::from("*.png;*.jpg;*.jpeg;*.webp;*.bmp;*.tif;*.tiff"),
            HSTRING::from("*.*"),
        ];
        let filters: Vec<COMDLG_FILTERSPEC> = names
            .iter()
            .zip(specs.iter())
            .map(|(n, s)| COMDLG_FILTERSPEC { pszName: PCWSTR(n.as_ptr()), pszSpec: PCWSTR(s.as_ptr()) })
            .collect();
        let _ = dlg.SetFileTypes(&filters);
        let _ = dlg.SetFileTypeIndex(1);

        let mut result = None;
        if dlg.Show(owner).is_ok() {
            if let Ok(item) = dlg.GetResult() {
                if let Ok(p) = item.GetDisplayName(SIGDN_FILESYSPATH) {
                    let s = p.to_string().unwrap_or_default();
                    CoTaskMemFree(Some(p.0 as *const c_void));
                    if !s.is_empty() {
                        result = Some(s);
                    }
                }
            }
        }
        if !owner.0.is_null() {
            let _ = DestroyWindow(owner);
        }
        result
    }
}

fn pick_wallpaper() {
    let s = st();
    if s.pick_busy.get() {
        return; // hộp thoại có vòng lặp riêng: chặn mở lần hai khi bấm khay lúc đang chọn
    }
    s.pick_busy.set(true);
    if let Some(p) = pick_wallpaper_file() {
        apply_wallpaper(&p, true);
    }
    s.pick_busy.set(false);
}

// ============================================================================
// KHAY HỆ THỐNG + KHỞI ĐỘNG CÙNG WINDOWS + BẢO VỆ KHỞI ĐỘNG
// ============================================================================
fn copy_wide<const N: usize>(dst: &mut [u16; N], src: &str) {
    let mut i = 0;
    for u in src.encode_utf16() {
        if i >= N - 1 {
            break;
        }
        dst[i] = u;
        i += 1;
    }
    dst[i] = 0;
}

fn tray_data(hwnd: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW { cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32, hWnd: hwnd, uID: 1, ..Default::default() }
}

fn tray_set_tip(nid: &mut NOTIFYICONDATAW) {
    nid.uFlags |= NIF_TIP;
    copy_wide(
        &mut nid.szTip,
        tr("Sidebar Widgets - hình nền động (chuột phải để mở menu)", "Sidebar Widgets - live wallpaper (right-click for the menu)"),
    );
}

fn tray_add(hwnd: HWND) {
    let s = st();
    unsafe {
        if s.tray_icon.get().0.is_null() {
            let sz = GetSystemMetrics(SM_CXSMICON);
            let inst = GetModuleHandleW(PCWSTR::null()).unwrap_or_default();
            // app.ico nhúng trong .exe (id 100)
            if let Ok(h) = LoadImageW(inst, PCWSTR(100usize as *const u16), IMAGE_ICON, sz, sz, LR_DEFAULTCOLOR) {
                s.tray_icon.set(HICON(h.0));
            }
        }
        let mut nid = tray_data(hwnd);
        nid.uFlags = NIF_ICON | NIF_MESSAGE;
        nid.uCallbackMessage = WM_APP_TRAY;
        nid.hIcon = if s.tray_icon.get().0.is_null() { LoadIconW(HINSTANCE::default(), IDI_APPLICATION).unwrap_or_default() } else { s.tray_icon.get() };
        tray_set_tip(&mut nid);
        let _ = Shell_NotifyIconW(NIM_ADD, &nid);
    }
}

fn tray_remove(hwnd: HWND) {
    let s = st();
    unsafe {
        let nid = tray_data(hwnd);
        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
        if !s.tray_icon.get().0.is_null() {
            let _ = DestroyIcon(s.tray_icon.get());
            s.tray_icon.set(HICON::default());
        }
    }
}

fn notify(title: &str, text: &str) {
    let h = host_hwnd();
    if h.0.is_null() {
        return;
    }
    let mut nid = tray_data(h);
    nid.uFlags = NIF_INFO;
    nid.dwInfoFlags = NIIF_INFO;
    copy_wide(&mut nid.szInfoTitle, title);
    copy_wide(&mut nid.szInfo, text);
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
    }
}

fn autostart_enabled() -> bool {
    unsafe {
        let mut k = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, RUN_KEY, 0, KEY_READ, &mut k) != ERROR_SUCCESS {
            return false;
        }
        let r = RegQueryValueExW(k, RUN_VALUE, None, None, None, None);
        let _ = RegCloseKey(k);
        r == ERROR_SUCCESS
    }
}

fn set_autostart(on: bool) {
    unsafe {
        let mut k = HKEY::default();
        if RegCreateKeyExW(HKEY_CURRENT_USER, RUN_KEY, 0, PCWSTR::null(), REG_OPTION_NON_VOLATILE, KEY_WRITE, None, &mut k, None)
            != ERROR_SUCCESS
        {
            return;
        }
        if on {
            let v = wide(&format!("\"{}\" /background", self_exe_path()));
            let bytes = std::slice::from_raw_parts(v.as_ptr() as *const u8, v.len() * 2);
            let _ = RegSetValueExW(k, RUN_VALUE, 0, REG_SZ, Some(bytes));
        } else {
            let _ = RegDeleteValueW(k, RUN_VALUE);
        }
        let _ = RegCloseKey(k);
    }
}

// Bảo vệ khởi động: 3 lần khởi động liên tiếp không sống nổi 30 giây -> vào chế độ an toàn (không tự phát hình nền cũ)
fn guard_read() -> i32 {
    std::fs::read_to_string(data_file("startup.guard")).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(0)
}

fn guard_write(n: i32) {
    write_atomic(&data_file("startup.guard"), n.to_string().as_bytes());
}

fn startup_guard_begin(force_safe: bool) {
    let n = guard_read();
    if n >= 3 || force_safe {
        st().safe_mode.set(true);
        guard_write(0);
    } else {
        guard_write(n + 1);
    }
}

fn menu_flags(base: MENU_ITEM_FLAGS, checked: bool) -> MENU_ITEM_FLAGS {
    if checked {
        base | MF_CHECKED
    } else {
        base
    }
}

fn show_tray_menu(hwnd: HWND) {
    let s = st();
    unsafe {
        let (Ok(m), Ok(lang)) = (CreatePopupMenu(), CreatePopupMenu()) else { return };
        let p = path_str();
        let mut info = if p.is_empty() { tr("Chưa chọn hình nền", "No wallpaper selected").to_string() } else { file_name_of(&p) };
        if info.chars().count() > 48 {
            info = info.chars().take(45).collect::<String>() + "...";
        }
        let add = |menu: HMENU, flags: MENU_ITEM_FLAGS, id: usize, text: &str| {
            let t = HSTRING::from(text);
            let _ = AppendMenuW(menu, flags, id, &t);
        };
        add(m, MF_STRING | MF_GRAYED | MF_DISABLED, M_INFO, &info);
        let _ = AppendMenuW(m, MF_SEPARATOR, 0, PCWSTR::null());
        add(m, MF_STRING, M_PICK, tr("Chọn video / ảnh nền...", "Choose video / image wallpaper..."));
        add(m, if p.is_empty() { MF_STRING | MF_GRAYED } else { MF_STRING }, M_CLEAR, tr("Gỡ hình nền", "Remove wallpaper"));
        let _ = AppendMenuW(m, MF_SEPARATOR, 0, PCWSTR::null());
        add(
            m,
            menu_flags(MF_STRING, s.auto_pause.get()),
            M_PAUSE,
            tr("Tạm dừng khi cửa sổ khác phủ kín màn hình", "Pause when another window covers the screen"),
        );
        add(m, menu_flags(MF_STRING, autostart_enabled()), M_AUTOSTART, tr("Khởi động cùng Windows", "Start with Windows"));
        add(lang, menu_flags(MF_STRING, s.lang_mode.get() == 0), M_LANG_AUTO, tr("Theo Windows", "Follow Windows"));
        add(lang, menu_flags(MF_STRING, s.lang_mode.get() == 1), M_LANG_VI, "Tiếng Việt");
        add(lang, menu_flags(MF_STRING, s.lang_mode.get() == 2), M_LANG_EN, "English");
        let t = HSTRING::from(tr("Ngôn ngữ / Language", "Language / Ngôn ngữ"));
        let _ = AppendMenuW(m, MF_POPUP, lang.0 as usize, &t);
        add(m, MF_STRING, M_DATA, tr("Mở thư mục dữ liệu và nhật ký", "Open data folder and log"));
        let _ = AppendMenuW(m, MF_SEPARATOR, 0, PCWSTR::null());
        add(m, MF_STRING, M_QUIT, tr("Thoát", "Quit"));

        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN, pt.x, pt.y, 0, hwnd, None).0 as usize;
        let _ = PostMessageW(hwnd, WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(m); // huỷ luôn menu con

        match cmd {
            M_PICK => {
                let _ = PostMessageW(hwnd, WM_APP_ACTION, WPARAM(ACT_PICK), LPARAM(0)); // chạy ngoài vòng lặp menu
            }
            M_CLEAR => apply_wallpaper("", true),
            M_PAUSE => {
                s.auto_pause.set(!s.auto_pause.get());
                settings_save();
                if !s.auto_pause.get() {
                    s.occ_streak.set(0);
                    set_occluded(false);
                }
            }
            M_AUTOSTART => set_autostart(!autostart_enabled()),
            M_LANG_AUTO | M_LANG_VI | M_LANG_EN => {
                s.lang_mode.set(match cmd {
                    M_LANG_VI => 1,
                    M_LANG_EN => 2,
                    _ => 0,
                });
                update_lang();
                settings_save();
                let mut nid = tray_data(hwnd);
                tray_set_tip(&mut nid);
                let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
            }
            M_DATA => {
                let dir = HSTRING::from(data_dir().to_string_lossy().as_ref());
                ShellExecuteW(HWND::default(), w!("open"), &dir, PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
            }
            M_QUIT => {
                let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            _ => {}
        }
    }
}

// ============================================================================
// CỬA SỔ CHỦ ẨN
// ============================================================================
unsafe extern "system" fn host_wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let s = st();
    if s.msg_taskbar.get() != 0 && msg == s.msg_taskbar.get() {
        // Explorer khởi động lại
        tray_add(hwnd);
        if !path_str().is_empty() {
            SetTimer(hwnd, T_RELAYOUT, 1500, None);
        }
        return LRESULT(0);
    }
    match msg {
        WM_TIMER => {
            match wp.0 {
                T_FRAME => tick_video_frame(false),
                T_WATCH => watch_tick(),
                T_RETRY => {
                    let _ = KillTimer(hwnd, T_RETRY);
                    let p = path_str();
                    let fb = s.fb_hwnd.get();
                    if !p.is_empty() && s.wp_type.get() == WpType::None {
                        apply_wallpaper(&p, false);
                    } else if s.wp_type.get() == WpType::Chromium && !fb.0.is_null() && IsWindow(fb).as_bool() {
                        attach_chromium_window(fb);
                    }
                }
                T_STABLE => {
                    let _ = KillTimer(hwnd, T_STABLE);
                    guard_write(0);
                    trim_memory();
                }
                T_RELAYOUT => {
                    let _ = KillTimer(hwnd, T_RELAYOUT);
                    relayout_wallpaper();
                }
                T_LATE_START => {
                    let _ = KillTimer(hwnd, T_LATE_START);
                    let p = path_str();
                    if !p.is_empty() && s.wp_type.get() == WpType::None {
                        apply_wallpaper(&p, false);
                    }
                }
                T_TRIM => {
                    let _ = KillTimer(hwnd, T_TRIM);
                    trim_memory();
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_DISPLAYCHANGE => {
            SetTimer(hwnd, T_RELAYOUT, 600, None); // đổi màn hình thường bắn nhiều thông điệp liền nhau
            LRESULT(0)
        }
        WM_APP_REAPPLY => {
            SetTimer(hwnd, T_RELAYOUT, 600, None);
            LRESULT(0)
        }
        WM_APP_WALLPAPER_EVENT => {
            let ev = wp.0 as i32;
            let Some(engine) = s.engine.borrow().clone() else { return LRESULT(0) };
            if s.wp_type.get() != WpType::Video {
                return LRESULT(0);
            }
            if ev == MF_MEDIA_ENGINE_EVENT_ERROR.0 {
                // không giải mã được (thiếu codec / định dạng lạ)
                if let Ok(merr) = engine.GetError() {
                    log(&format!(
                        "Live wallpaper: media engine error code={} ext={:?}",
                        merr.GetErrorCode(),
                        merr.GetExtendedErrorCode()
                    ));
                }
                let _ = PostMessageW(hwnd, WM_APP_WP_FB_FALLBACK, WPARAM(0), LPARAM(0));
            } else if ev == MF_MEDIA_ENGINE_EVENT_LOADEDDATA.0 || ev == MF_MEDIA_ENGINE_EVENT_CANPLAY.0 || ev == MF_MEDIA_ENGINE_EVENT_FIRSTFRAMEREADY.0 {
                if !s.occluded.get() {
                    let _ = engine.Play();
                }
                tick_video_frame(true);
            } else if ev == MF_MEDIA_ENGINE_EVENT_ENDED.0 {
                // hết video -> phát lại từ đầu
                let _ = engine.SetCurrentTime(0.0);
                if !s.occluded.get() {
                    let _ = engine.Play();
                }
            }
            LRESULT(0)
        }
        WM_APP_WP_FB_FALLBACK => {
            let p = path_str();
            if s.wp_type.get() != WpType::Video || p.is_empty() {
                return LRESULT(0);
            }
            log("Live wallpaper: Media Foundation không phát được -> dùng player Chromium");
            release_wallpaper_d3d();
            stop_media_foundation();
            show_wp_window(false);
            if !start_chromium_player(&p) {
                notify(
                    tr("Không phát được hình nền", "Could not play the wallpaper"),
                    tr(
                        "Định dạng video này không phát được và máy không có Cốc Cốc / Chrome / Edge để phát dự phòng.",
                        "This video format cannot be played and no Cốc Cốc / Chrome / Edge is available as a fallback.",
                    ),
                );
            }
            s.occluded.set(false);
            s.occ_streak.set(0);
            sync_timers();
            LRESULT(0)
        }
        WM_APP_WP_FB_READY => {
            let fb = HWND(wp.0 as *mut c_void);
            if lp.0 as u64 != G_FB_GEN.load(Ordering::SeqCst) || s.wp_type.get() != WpType::Chromium {
                return LRESULT(0);
            }
            if fb.0.is_null() || !IsWindow(fb).as_bool() {
                // player không mở được
                log("Live wallpaper: player Chromium không xuất hiện");
                stop_chromium_player();
                s.wp_type.set(WpType::None);
                sync_timers();
                notify(
                    tr("Không phát được hình nền", "Could not play the wallpaper"),
                    tr("Trình phát dự phòng không khởi động được.", "The fallback player did not start."),
                );
                return LRESULT(0);
            }
            s.fb_hwnd.set(fb);
            let mut pid = 0u32;
            GetWindowThreadProcessId(fb, Some(&mut pid));
            s.fb_pid.set(pid);
            if attach_chromium_window(fb) {
                s.retry_tries.set(0);
            } else {
                schedule_retry();
            }
            LRESULT(0)
        }
        WM_APP_TRAY => {
            let ev = (lp.0 & 0xFFFF) as u32;
            if ev == WM_RBUTTONUP || ev == WM_CONTEXTMENU {
                show_tray_menu(hwnd);
            } else if ev == WM_LBUTTONDBLCLK {
                pick_wallpaper();
            }
            LRESULT(0)
        }
        WM_APP_ACTION => {
            if wp.0 == ACT_PICK {
                pick_wallpaper();
            } else if wp.0 == ACT_QUIT {
                let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            LRESULT(0)
        }
        WM_APP_PING => {
            // người dùng mở app lần nữa (Start menu / biểu tượng)
            notify(
                tr("Sidebar Widgets đang chạy", "Sidebar Widgets is running"),
                tr(
                    "Bấm đúp biểu tượng ở khay hệ thống để chọn hình nền, chuột phải để mở menu.",
                    "Double-click the tray icon to choose a wallpaper, right-click for the menu.",
                ),
            );
            LRESULT(0)
        }
        WM_CLOSE => {
            for id in [T_FRAME, T_WATCH, T_RETRY, T_STABLE, T_RELAYOUT, T_LATE_START, T_TRIM] {
                let _ = KillTimer(hwnd, id);
            }
            tray_remove(hwnd);
            stop_chromium_player();
            release_wallpaper_d3d();
            stop_media_foundation();
            let wp_wnd = s.wp_hwnd.get();
            if !wp_wnd.0.is_null() {
                let _ = DestroyWindow(wp_wnd);
                s.wp_hwnd.set(HWND::default());
            }
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

// ============================================================================
// ĐIỂM VÀO
// ============================================================================

// Gia cố tiến trình: chỉ nạp DLL từ System32 / thư mục cài đặt, chặn DLL từ mạng, dừng ngay khi heap bị phá.
fn harden_process() {
    unsafe {
        let _ = SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32 | LOAD_LIBRARY_SEARCH_APPLICATION_DIR);
        let _ = SetDllDirectoryW(w!(""));
        let _ = HeapSetInformation(None, HeapEnableTerminationOnCorruption, None, 0);
        // ProcessImageLoadPolicy: bit0 NoRemoteImages, bit1 NoLowMandatoryLabelImages, bit2 PreferSystem32Images
        let flags: u32 = 1 | 2 | 4;
        let _ = SetProcessMitigationPolicy(PROCESS_MITIGATION_POLICY(10), &flags as *const u32 as *const c_void, 4);
    }
}

fn message_box(text: &str, title: &str) {
    unsafe {
        MessageBoxW(HWND::default(), &HSTRING::from(text), &HSTRING::from(title), MB_OK | MB_ICONERROR);
    }
}

fn main() {
    harden_process();
    let s = st();

    let (mut background, mut force_safe, mut quit_other) = (false, false, false);
    for a in std::env::args().skip(1) {
        match a.to_ascii_lowercase().as_str() {
            "/background" => background = true,
            "/safe" => force_safe = true,
            "/quit" => quit_other = true,
            _ => {}
        }
    }

    unsafe {
        // Chỉ một bản chạy cho mỗi người dùng; chạy lần hai thì báo cho bản đang chạy (hoặc yêu cầu nó thoát nếu /quit).
        let single = CreateMutexW(None, true, MUTEX_NAME).ok();
        if single.is_some() && GetLastError() == ERROR_ALREADY_EXISTS {
            if let Ok(h) = FindWindowW(HOST_CLASS, PCWSTR::null()) {
                if quit_other {
                    let _ = PostMessageW(h, WM_APP_ACTION, WPARAM(ACT_QUIT), LPARAM(0));
                } else if !background {
                    let _ = PostMessageW(h, WM_APP_PING, WPARAM(0), LPARAM(0));
                }
            }
            return;
        }
        if quit_other {
            return;
        }

        // Gom app và mọi tiến trình con (trình phát Chromium dự phòng) vào một "job": app thoát hoặc bị kết thúc
        // trong Task Manager thì Windows tự đóng luôn các tiến trình con, không để sót.
        if let Ok(job) = CreateJobObjectW(None, PCWSTR::null()) {
            let mut jl = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            jl.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            if SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                &jl as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION as *const c_void,
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
            .is_ok()
            {
                let _ = AssignProcessToJobObject(job, GetCurrentProcess());
            }
            // cố ý không đóng handle: giữ tới khi tiến trình kết thúc
        }

        settings_load();
        update_lang();

        // Chữ ký số của chính tệp chạy: chưa ký thì vẫn chạy; đã ký mà bị sửa thì dừng.
        if check_file_signature(&self_exe_path()) == SigResult::Tampered {
            message_box(
                tr(
                    "Tệp chương trình đã bị thay đổi hoặc nhiễm mã lạ sau khi được ký số.\nỨng dụng sẽ không chạy. Hãy xoá và cài lại bản gốc từ nguồn chính thức.",
                    "The program file was modified or infected after it was signed.\nThe app will not run. Delete it and reinstall the original from the official source.",
                ),
                tr("Sidebar Widgets - Cảnh báo bảo mật", "Sidebar Widgets - Security warning"),
            );
            std::process::exit(3);
        }

        startup_guard_begin(force_safe);
        let first_run = !data_file("settings.ini").exists();
        if first_run {
            settings_save();
        }
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        update_monitor();
        *s.path.borrow_mut() = load_wallpaper_config();

        // Hồ sơ trình phát Chromium dự phòng của lần chạy trước (còn sót nếu app bị tắt đột ngột): dọn cho nhẹ ổ đĩa
        let _ = std::fs::remove_dir_all(data_file("WallpaperPlayerProfile0"));
        let _ = std::fs::remove_dir_all(data_file("WallpaperPlayerProfile1"));

        let inst: HINSTANCE = GetModuleHandleW(PCWSTR::null()).unwrap_or_default().into();
        let wc = WNDCLASSW { lpfnWndProc: Some(host_wnd_proc), hInstance: inst, lpszClassName: HOST_CLASS, ..Default::default() };
        let wc_wp = WNDCLASSW { lpfnWndProc: Some(wallpaper_wnd_proc), hInstance: inst, lpszClassName: WALL_CLASS, ..Default::default() };
        if RegisterClassW(&wc) == 0 || RegisterClassW(&wc_wp) == 0 {
            std::process::exit(1);
        }

        // Cửa sổ hình nền (ẩn cho tới khi có hình nền) và cửa sổ chủ (không bao giờ hiện, chỉ nhận timer / khay)
        let mon = s.mon.get();
        let wp_wnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            WALL_CLASS,
            w!("LeftSidebar4KWallpaper"),
            WS_POPUP,
            mon.left,
            mon.top,
            s.w.get(),
            s.h.get(),
            HWND::default(),
            None,
            inst,
            None,
        );
        let host = CreateWindowExW(WS_EX_TOOLWINDOW, HOST_CLASS, w!("LeftSidebarWidgets"), WS_POPUP, 0, 0, 0, 0, HWND::default(), None, inst, None);
        let (Ok(wp_wnd), Ok(host)) = (wp_wnd, host) else { std::process::exit(1) };
        s.wp_hwnd.set(wp_wnd);
        G_HWND.store(host.0 as isize, Ordering::Relaxed);

        s.msg_taskbar.set(RegisterWindowMessageW(w!("TaskbarCreated")));
        tray_add(host);
        SetTimer(host, T_STABLE, 30000, None);

        if s.safe_mode.get() {
            notify(
                tr("Chế độ an toàn", "Safe mode"),
                tr(
                    "Lần khởi động trước gặp sự cố nên hình nền cũ chưa được phát. Chọn lại hình nền từ menu khay.",
                    "The previous start had problems, so the saved wallpaper was not played. Choose a wallpaper from the tray menu.",
                ),
            );
        } else if !path_str().is_empty() {
            if background {
                SetTimer(host, T_LATE_START, 6000, None); // chờ Explorer sau khi đăng nhập
            } else {
                let p = path_str();
                apply_wallpaper(&p, false);
            }
        } else if !background {
            let _ = PostMessageW(host, WM_APP_ACTION, WPARAM(ACT_PICK), LPARAM(0)); // chưa có hình nền: mời chọn ngay
        }

        let mut m = MSG::default();
        while GetMessageW(&mut m, HWND::default(), 0, 0).0 > 0 {
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
        }

        G_HWND.store(0, Ordering::Relaxed);
        let _ = UnregisterClassW(WALL_CLASS, inst);
        let _ = UnregisterClassW(HOST_CLASS, inst);
        guard_write(0);
        CoUninitialize();
        let _ = single; // giữ mutex tới khi tiến trình kết thúc
    }
}
