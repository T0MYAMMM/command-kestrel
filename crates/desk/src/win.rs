//! Window, message loop, placement and the polling thread.

use std::ptr::{null, null_mut};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::Value;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Dwm::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::HiDpi::*;
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::draw::{render, Painter, View, CARD, LINE};
use crate::lang::{self, t};
use crate::net;
use crate::watchdog::{self, Watchdog};
use crate::Opts;

const WM_DATA: u32 = WM_APP + 1;
const CMD_OPEN: usize = 1;
const CMD_REFRESH: usize = 2;
const CMD_QUIT: usize = 3;
const CMD_AUTOSTART: usize = 4;
/// Poll interval while the dashboard is unreachable.
const OFFLINE_INTERVAL: Duration = Duration::from_secs(10);
const WIDTH: f32 = 340.0;
const MARGIN: f32 = 28.0;

struct Shared {
    data: Option<Value>,
    online: bool,
    error: Option<String>,
    note: Option<String>,
}

static SHARED: Mutex<Shared> = Mutex::new(Shared {
    data: None,
    online: false,
    error: None,
    note: None,
});
static OPTS: Mutex<Option<Opts>> = Mutex::new(None);
static REFRESH: Mutex<Option<Sender<()>>> = Mutex::new(None);
static QUITTING: Mutex<bool> = Mutex::new(false);

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn opts() -> Opts {
    OPTS.lock().ok().and_then(|o| o.clone()).unwrap_or_default()
}

/// Entry point: single instance, poller thread, then (re)create the window
/// whenever Explorer restarts and takes its owned windows with it.
pub fn run(o: Opts) {
    unsafe {
        let name = wide("Local\\kestrel-desk");
        CreateMutexW(null(), 0, name.as_ptr());
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return;
        }
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    if let Ok(mut g) = OPTS.lock() {
        *g = Some(o);
    }
    let (tx, rx) = channel();
    if let Ok(mut g) = REFRESH.lock() {
        *g = Some(tx);
    }
    let hwnd_cell = std::sync::Arc::new(std::sync::atomic::AtomicIsize::new(0));
    let cell = hwnd_cell.clone();
    std::thread::spawn(move || poll_loop(rx, cell));

    let class = wide("KestrelDeskWidget");
    unsafe {
        let hinst = GetModuleHandleW(null());
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: null_mut(),
            hCursor: LoadCursorW(null_mut(), IDC_HAND),
            hbrBackground: null_mut(),
            lpszMenuName: null(),
            lpszClassName: class.as_ptr(),
            hIconSm: null_mut(),
        };
        RegisterClassExW(&wc);
        loop {
            let hwnd = create(hinst, &class);
            if hwnd.is_null() {
                std::thread::sleep(Duration::from_secs(5));
                continue;
            }
            hwnd_cell.store(hwnd as isize, std::sync::atomic::Ordering::SeqCst);
            refresh_now();
            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            hwnd_cell.store(0, std::sync::atomic::Ordering::SeqCst);
            if QUITTING.lock().map(|q| *q).unwrap_or(true) {
                return;
            }
            // Explorer restarted (owner destroyed): wait for a new desktop.
            std::thread::sleep(Duration::from_secs(3));
        }
    }
}

unsafe fn create(hinst: HINSTANCE, class: &[u16]) -> HWND {
    let progman = FindWindowW(wide("Progman").as_ptr(), null());
    if progman.is_null() {
        // Explorer is not up yet (logon or restart); the caller retries.
        return null_mut();
    }
    let title = wide("Command Kestrel");
    let hwnd = CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        class.as_ptr(),
        title.as_ptr(),
        WS_POPUP,
        0,
        0,
        10,
        10,
        progman, // owner: the desktop, so "Show desktop" leaves us visible
        null_mut(),
        hinst,
        null(),
    );
    if hwnd.is_null() {
        return hwnd;
    }
    let corner = DWMWCP_ROUND;
    DwmSetWindowAttribute(
        hwnd,
        DWMWA_WINDOW_CORNER_PREFERENCE as u32,
        &corner as *const _ as *const _,
        4,
    );
    let border: u32 = LINE;
    DwmSetWindowAttribute(
        hwnd,
        DWMWA_BORDER_COLOR as u32,
        &border as *const _ as *const _,
        4,
    );
    place(hwnd);
    // The first ShowWindow takes the launcher's STARTUPINFO (SW_HIDE when the
    // Startup script runs us hidden); the second one really shows the panel.
    ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    hwnd
}

fn refresh_now() {
    if let Ok(g) = REFRESH.lock() {
        if let Some(tx) = g.as_ref() {
            let _ = tx.send(());
        }
    }
}

fn poll_loop(rx: Receiver<()>, hwnd: std::sync::Arc<std::sync::atomic::AtomicIsize>) {
    let o = opts();
    let base = net::parse_base(&o.url);
    let appdata = std::env::var("APPDATA").unwrap_or_default();
    let data_dir = watchdog::data_dir();
    let mut wd = Watchdog::default();
    loop {
        let result = match &base {
            Ok(b) => net::get_json(b, "/api/desk"),
            Err(e) => Err(e.clone()),
        };
        let online = result.is_ok();
        if let Ok(v) = &result {
            lang::update(v);
        }
        let blocked = watchdog::blocked_reason(&data_dir);
        let mut note = None;
        if wd.observe(online, blocked.is_some(), Instant::now()) {
            note = Some(match watchdog::startup_script(&appdata) {
                Some(vbs) => match std::process::Command::new("wscript.exe").arg(&vbs).spawn() {
                    Ok(_) => tr!("starting the dashboard…", "menyalakan dashboard…"),
                    Err(e) => tr!(
                        "could not start the dashboard: {e}",
                        "gagal menyalakan dashboard: {e}"
                    ),
                },
                None => tr!(
                    "dashboard auto-start is not installed",
                    "auto-start dashboard belum dipasang"
                ),
            });
        } else if !online {
            note = blocked.map(|r| tr!("not restarted: {r}", "tidak dinyalakan ulang: {r}"));
        }
        if let Ok(mut s) = SHARED.lock() {
            match result {
                Ok(v) => {
                    s.data = Some(v);
                    s.online = true;
                    s.error = None;
                    s.note = None;
                }
                Err(e) => {
                    s.online = false;
                    s.error = Some(e);
                    if note.is_some() {
                        s.note = note;
                    }
                }
            }
        }
        let h = hwnd.load(std::sync::atomic::Ordering::SeqCst);
        if h != 0 {
            unsafe {
                PostMessageW(h as HWND, WM_DATA, 0, 0);
            }
        }
        let wait = if online {
            Duration::from_secs(o.interval_s)
        } else {
            OFFLINE_INTERVAL
        };
        match rx.recv_timeout(wait) {
            Ok(()) | Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

/// Pause or resume the watchdog by creating or deleting the pause file.
fn toggle_autostart() {
    let dir = watchdog::data_dir();
    let f = watchdog::pause_file(&dir);
    if f.exists() {
        let _ = std::fs::remove_file(&f);
    } else {
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(&f, "dashboard auto-start paused from the widget\r\n");
    }
    refresh_now();
}

struct Mon {
    work: RECT,
    area: i64,
    primary: bool,
    handle: HMONITOR,
}

unsafe extern "system" fn enum_mon(h: HMONITOR, _: HDC, _: *mut RECT, lp: LPARAM) -> BOOL {
    let list = &mut *(lp as *mut Vec<Mon>);
    let mut mi: MONITORINFO = std::mem::zeroed();
    mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(h, &mut mi) != 0 {
        let r = mi.rcMonitor;
        list.push(Mon {
            work: mi.rcWork,
            area: (r.right - r.left) as i64 * (r.bottom - r.top) as i64,
            primary: mi.dwFlags & MONITORINFOF_PRIMARY != 0,
            handle: h,
        });
    }
    1
}

/// Pick the monitor: `auto` = the largest secondary monitor if there is one.
fn pick(mons: &[Mon], mode: &str) -> Option<usize> {
    let primary = mons.iter().position(|m| m.primary);
    let secondary = mons
        .iter()
        .enumerate()
        .filter(|(_, m)| !m.primary)
        .max_by_key(|(_, m)| m.area)
        .map(|(i, _)| i);
    match mode {
        "primary" => primary,
        _ => secondary.or(primary),
    }
    .or(if mons.is_empty() { None } else { Some(0) })
}

fn dpi_of(h: HMONITOR) -> u32 {
    let (mut x, mut y) = (96u32, 96u32);
    unsafe {
        if GetDpiForMonitor(h, MDT_EFFECTIVE_DPI, &mut x, &mut y) != 0 {
            return 96;
        }
    }
    x.max(96)
}

/// Size the window for the current content and move it into its corner.
fn place(hwnd: HWND) {
    let mut mons: Vec<Mon> = Vec::new();
    unsafe {
        EnumDisplayMonitors(
            null_mut(),
            null(),
            Some(enum_mon),
            &mut mons as *mut _ as LPARAM,
        );
    }
    let o = opts();
    let Some(i) = pick(&mons, &o.monitor) else {
        return;
    };
    let m = &mons[i];
    let dpi = dpi_of(m.handle);
    let s = dpi as f32 / 96.0;
    let w = (WIDTH * s).round() as i32;
    let h = measure(dpi, w);
    let mg = (MARGIN * s).round() as i32;
    let wr = m.work;
    let x = if o.corner.ends_with('l') {
        wr.left + mg
    } else {
        wr.right - w - mg
    };
    let y = if o.corner.starts_with('b') {
        wr.bottom - h - mg
    } else {
        wr.top + mg
    };
    unsafe {
        SetWindowPos(hwnd, HWND_BOTTOM, x, y, w, h, SWP_NOACTIVATE);
        InvalidateRect(hwnd, null(), 0);
    }
}

/// Lay the card out on a scratch DC to learn its height.
fn measure(dpi: u32, w: i32) -> i32 {
    unsafe {
        let screen = GetDC(null_mut());
        let dc = CreateCompatibleDC(screen);
        let bmp = CreateCompatibleBitmap(screen, w, 1);
        let old = SelectObject(dc, bmp);
        let h = {
            let s = SHARED.lock();
            let mut p = Painter::new(dc, dpi);
            match s {
                Ok(s) => render(&mut p, &view(&s), w),
                Err(_) => 100,
            }
        };
        SelectObject(dc, old);
        DeleteObject(bmp);
        DeleteDC(dc);
        ReleaseDC(null_mut(), screen);
        h
    }
}

fn view(s: &Shared) -> View<'_> {
    View {
        data: s.data.as_ref(),
        online: s.online,
        error: s.error.as_deref(),
        note: s.note.as_deref(),
    }
}

unsafe fn paint(hwnd: HWND) {
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let hdc = BeginPaint(hwnd, &mut ps);
    let mut rc: RECT = std::mem::zeroed();
    GetClientRect(hwnd, &mut rc);
    let (w, h) = (rc.right - rc.left, rc.bottom - rc.top);
    let dc = CreateCompatibleDC(hdc);
    let bmp = CreateCompatibleBitmap(hdc, w.max(1), h.max(1));
    let old = SelectObject(dc, bmp);
    let br = CreateSolidBrush(CARD);
    FillRect(dc, &rc, br);
    DeleteObject(br);
    if let Ok(s) = SHARED.lock() {
        let mut p = Painter::new(dc, GetDpiForWindow(hwnd));
        render(&mut p, &view(&s), w);
    }
    BitBlt(hdc, 0, 0, w, h, dc, 0, 0, SRCCOPY);
    SelectObject(dc, old);
    DeleteObject(bmp);
    DeleteDC(dc);
    EndPaint(hwnd, &ps);
}

fn open_dashboard() {
    let url = wide(&opts().url);
    let verb = wide("open");
    unsafe {
        ShellExecuteW(
            null_mut(),
            verb.as_ptr(),
            url.as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        );
    }
}

unsafe fn menu(hwnd: HWND) {
    let m = CreatePopupMenu();
    AppendMenuW(
        m,
        MF_STRING,
        CMD_OPEN,
        wide(t("Open dashboard", "Buka dashboard")).as_ptr(),
    );
    AppendMenuW(
        m,
        MF_STRING,
        CMD_REFRESH,
        wide(t("Refresh now", "Perbarui sekarang")).as_ptr(),
    );
    let paused = watchdog::pause_file(&watchdog::data_dir()).exists();
    AppendMenuW(
        m,
        MF_STRING | if paused { MF_UNCHECKED } else { MF_CHECKED },
        CMD_AUTOSTART,
        wide(t(
            "Restart the dashboard automatically",
            "Nyalakan ulang dashboard otomatis",
        ))
        .as_ptr(),
    );
    AppendMenuW(m, MF_SEPARATOR, 0, null());
    AppendMenuW(
        m,
        MF_STRING,
        CMD_QUIT,
        wide(t("Close widget", "Tutup widget")).as_ptr(),
    );
    let mut pt = POINT { x: 0, y: 0 };
    GetCursorPos(&mut pt);
    SetForegroundWindow(hwnd);
    let cmd = TrackPopupMenu(
        m,
        TPM_RETURNCMD | TPM_RIGHTBUTTON,
        pt.x,
        pt.y,
        0,
        hwnd,
        null(),
    );
    PostMessageW(hwnd, WM_NULL, 0, 0);
    DestroyMenu(m);
    match cmd as usize {
        CMD_OPEN => open_dashboard(),
        CMD_REFRESH => refresh_now(),
        CMD_AUTOSTART => toggle_autostart(),
        CMD_QUIT => {
            if let Ok(mut q) = QUITTING.lock() {
                *q = true;
            }
            DestroyWindow(hwnd);
        }
        _ => {}
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            paint(hwnd);
            0
        }
        WM_ERASEBKGND => 1,
        WM_DATA | WM_DISPLAYCHANGE | WM_DPICHANGED => {
            place(hwnd);
            0
        }
        WM_SETTINGCHANGE => {
            if wp as u32 == SPI_SETWORKAREA {
                place(hwnd);
            }
            0
        }
        WM_WINDOWPOSCHANGING => {
            // Stay on the wallpaper: never rise above other windows.
            let pos = &mut *(lp as *mut WINDOWPOS);
            pos.hwndInsertAfter = HWND_BOTTOM;
            pos.flags &= !SWP_NOZORDER;
            0
        }
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        WM_LBUTTONUP => {
            open_dashboard();
            0
        }
        WM_RBUTTONUP => {
            menu(hwnd);
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}
