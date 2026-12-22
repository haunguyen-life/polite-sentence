//! PoliteSentence for Windows: write a message anywhere, press the hotkey, pick a more polite version.
#![cfg_attr(not(test), windows_subsystem = "windows")]

mod api;
mod util;

use api::{ApiResult, Suggestion};
use std::cell::RefCell;
use std::ptr::{null, null_mut};
use util::*;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const WM_TRAY: u32 = WM_APP + 1;
const WM_RESULT: u32 = WM_APP + 2;
const WM_CLOSE_POPUP: u32 = WM_APP + 3;
const HOTKEY_ID: i32 = 0x5053;
const TIMER_RESTORE: usize = 1;
const WM_MOUSELEAVE_: u32 = 0x02A3;

const ID_SETTINGS: usize = 201;
const ID_AUTOSTART: usize = 202;
const ID_HELP: usize = 203;
const ID_EXIT: usize = 204;

const MODELS: [(&str, &str); 3] = [
    ("claude-opus-5-5", "Claude Opus 5.5 – hay nhất (mặc định)"),
    ("claude-sonnet-5-5", "Claude Sonnet 5.5 – cân bằng"),
    ("claude-haiku-5-5", "Claude Haiku 5.5 – nhanh và rẻ nhất"),
];
const TONES: [(&str, &str); 3] = [
    ("friendly-professional", "Thân thiện, chuyên nghiệp"),
    ("formal", "Trang trọng (sếp, khách hàng)"),
    ("casual-kind", "Thoải mái nhưng tử tế"),
];

// ---------------------------------------------------------------- state
enum View {
    Loading,
    Error(String),
    List(Vec<Suggestion>),
}

#[derive(Clone, Copy, PartialEq)]
enum Action {
    Choose(usize),
    Retry,
    Close,
    Settings,
}

struct Popup {
    target: HWND,
    text: String,
    saved_clip: Option<String>,
    app_name: String,
    req_id: u64,
    view: View,
    hover: Option<Action>,
    hits: Vec<(RECT, Action)>,
    choosing: bool,
    anchor: POINT,
}

struct App {
    hinst: HINSTANCE,
    main: HWND,
    popup_hwnd: HWND,
    settings: HWND,
    icon: HICON,
    cfg: Config,
    popup: Option<Popup>,
    req_counter: u64,
    pending_restore: Option<Option<String>>,
    taskbar_created: u32,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Run `f` with the app state. Never call Win32 functions that send messages back to us inside `f`.
fn with<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| a.try_borrow_mut().ok().and_then(|mut g| g.as_mut().map(f)))
}

// ---------------------------------------------------------------- entry
fn main() {
    let args: Vec<String> = std::env::args().skip(1).map(|a| a.to_ascii_lowercase()).collect();
    let autostart_launch = args.iter().any(|a| a == "--autostart");
    unsafe {
        if args.iter().any(|a| a == "--quit") {
            // Used by the installer before an upgrade or uninstall: ask a running copy to exit.
            let cls = w("PoliteSentenceMain");
            for _ in 0..50 {
                let h = FindWindowW(cls.as_ptr(), null());
                if h.is_null() {
                    break;
                }
                PostMessageW(h, WM_CLOSE, 0, 0);
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            return;
        }
        let mutex = CreateMutexW(null(), 1, w("Local\\PoliteSentence_SingleInstance").as_ptr());
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if autostart_launch {
                return;
            }
            MessageBoxW(null_mut(), w("PoliteSentence đang chạy rồi.\nXem biểu tượng ở khay hệ thống (góc phải dưới màn hình).").as_ptr(), w("PoliteSentence").as_ptr(), MB_ICONINFORMATION);
            return;
        }
        let _keep = mutex;
        let hinst = GetModuleHandleW(null());
        let icon = LoadImageW(hinst, 1 as _, IMAGE_ICON, GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON), LR_SHARED) as HICON;
        let cursor = LoadCursorW(null_mut(), IDC_ARROW);

        register_class(hinst, "PoliteSentenceMain", Some(main_proc), icon, cursor, 0, null_mut());
        register_class(hinst, "PoliteSentencePopup", Some(popup_proc), icon, cursor, CS_DROPSHADOW, null_mut());
        register_class(hinst, "PoliteSentenceSettings", Some(settings_proc), icon, cursor, 0, (COLOR_WINDOW + 1) as _);

        let main = CreateWindowExW(0, w("PoliteSentenceMain").as_ptr(), w("PoliteSentence").as_ptr(), WS_OVERLAPPED, 0, 0, 0, 0, null_mut(), null_mut(), hinst, null());
        let popup_hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            w("PoliteSentencePopup").as_ptr(),
            w("PoliteSentence").as_ptr(),
            WS_POPUP,
            0, 0, 100, 100, null_mut(), null_mut(), hinst, null(),
        );
        let taskbar_created = RegisterWindowMessageW(w("TaskbarCreated").as_ptr());
        let cfg = Config::load();
        let no_key = cfg.api_key().is_empty();
        APP.with(|a| {
            *a.borrow_mut() = Some(App {
                hinst, main, popup_hwnd, settings: null_mut(), icon, cfg, popup: None,
                req_counter: 0, pending_restore: None, taskbar_created,
            })
        });
        tray_add(NIM_ADD);
        let hk_ok = register_hotkey();
        if no_key {
            balloon("Chào bạn!", "Dán Claude API key vào cửa sổ Cài đặt để bắt đầu.", NIIF_INFO);
            open_settings();
        } else if hk_ok && !autostart_launch {
            let hk = with(|a| a.cfg.hotkey.clone()).unwrap_or_default();
            balloon("PoliteSentence đang chạy", &format!("Viết tin nhắn ở bất kỳ đâu rồi bấm {} để có phiên bản lịch sự hơn.", hk), NIIF_INFO);
        }

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            let settings = with(|a| a.settings).unwrap_or(null_mut());
            if !settings.is_null() && IsDialogMessageW(settings, &msg) != 0 {
                continue;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        tray_add(NIM_DELETE);
    }
}

unsafe fn register_class(hinst: HINSTANCE, name: &str, proc_: WNDPROC, icon: HICON, cursor: HCURSOR, style: u32, bg: HBRUSH) {
    let cls = w(name);
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style,
        lpfnWndProc: proc_,
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: hinst,
        hIcon: icon,
        hCursor: cursor,
        hbrBackground: bg,
        lpszMenuName: null(),
        lpszClassName: cls.as_ptr(),
        hIconSm: icon,
    };
    RegisterClassExW(&wc);
    std::mem::forget(cls);
}

// ---------------------------------------------------------------- tray
fn tray_data() -> Option<NOTIFYICONDATAW> {
    with(|a| {
        let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = a.main;
        nid.uID = 1;
        nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        nid.uCallbackMessage = WM_TRAY;
        nid.hIcon = a.icon;
        copy_to_fixed(&mut nid.szTip, &format!("PoliteSentence – {} để gợi ý câu lịch sự", a.cfg.hotkey));
        nid
    })
}

fn tray_add(op: NOTIFY_ICON_MESSAGE) {
    if let Some(nid) = tray_data() {
        unsafe { Shell_NotifyIconW(op, &nid) };
    }
}

fn balloon(title: &str, text: &str, flags: NOTIFY_ICON_INFOTIP_FLAGS) {
    if let Some(mut nid) = tray_data() {
        nid.uFlags = NIF_INFO;
        copy_to_fixed(&mut nid.szInfoTitle, title);
        copy_to_fixed(&mut nid.szInfo, text);
        nid.dwInfoFlags = flags;
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &nid) };
    }
}

fn register_hotkey() -> bool {
    let Some((main, hk)) = with(|a| (a.main, a.cfg.hotkey.clone())) else { return false };
    unsafe { UnregisterHotKey(main, HOTKEY_ID) };
    let ok = match parse_hotkey(&hk) {
        Some((mods, vk)) => unsafe { RegisterHotKey(main, HOTKEY_ID, mods | 0x4000 /* MOD_NOREPEAT */, vk) != 0 },
        None => false,
    };
    if !ok {
        balloon("Không dùng được phím tắt", &format!("'{}' đang bị app khác dùng hoặc không hợp lệ. Đổi trong Cài đặt nhé.", hk), NIIF_WARNING);
    }
    tray_add(NIM_MODIFY);
    ok
}

fn show_tray_menu() {
    let Some(main) = with(|a| a.main) else { return };
    unsafe {
        let m = CreatePopupMenu();
        AppendMenuW(m, MF_STRING, ID_SETTINGS, w("Cài đặt…").as_ptr());
        AppendMenuW(m, MF_STRING | if autostart_enabled() { MF_CHECKED } else { 0 }, ID_AUTOSTART, w("Chạy cùng Windows").as_ptr());
        AppendMenuW(m, MF_STRING, ID_HELP, w("Cách dùng").as_ptr());
        AppendMenuW(m, MF_SEPARATOR, 0, null());
        AppendMenuW(m, MF_STRING, ID_EXIT, w("Thoát").as_ptr());
        let mut pt = POINT { x: 0, y: 0 };
        GetCursorPos(&mut pt);
        SetForegroundWindow(main);
        let cmd = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY, pt.x, pt.y, 0, main, null()) as usize;
        PostMessageW(main, WM_NULL, 0, 0);
        DestroyMenu(m);
        match cmd {
            ID_SETTINGS => open_settings(),
            ID_AUTOSTART => set_autostart(!autostart_enabled()),
            ID_HELP => {
                let hk = with(|a| a.cfg.hotkey.clone()).unwrap_or_default();
                balloon("Cách dùng", &format!("Click vào ô chat, viết xong bấm {}. Chọn câu bằng phím 1–3 hoặc click. Bôi đen trước nếu chỉ muốn sửa một đoạn. Esc để giữ nguyên.", hk), NIIF_INFO);
            }
            ID_EXIT => {
                tray_add(NIM_DELETE);
                PostQuitMessage(0);
            }
            _ => {}
        }
    }
}

unsafe extern "system" fn main_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_HOTKEY if wp as i32 == HOTKEY_ID => {
            on_hotkey();
            0
        }
        WM_TRAY => {
            match lp as u32 {
                WM_RBUTTONUP | WM_CONTEXTMENU => show_tray_menu(),
                WM_LBUTTONDBLCLK => open_settings(),
                _ => {}
            }
            0
        }
        WM_CLOSE => {
            tray_add(NIM_DELETE);
            PostQuitMessage(0);
            0
        }
        WM_ENDSESSION if wp != 0 => {
            tray_add(NIM_DELETE);
            0
        }
        WM_TIMER if wp == TIMER_RESTORE => {
            KillTimer(hwnd, TIMER_RESTORE);
            if let Some(Some(saved)) = with(|a| a.pending_restore.take()) {
                restore_clip(hwnd, &saved);
            }
            0
        }
        _ => {
            if msg != 0 && Some(msg) == with(|a| a.taskbar_created) {
                tray_add(NIM_ADD);
                return 0;
            }
            DefWindowProcW(hwnd, msg, wp, lp)
        }
    }
}

// ---------------------------------------------------------------- hotkey flow
fn restore_clip(owner: HWND, saved: &Option<String>) {
    match saved {
        Some(s) => { clipboard_set(owner, s, true); }
        None => clipboard_clear(owner),
    }
}

fn wait_clipboard_text(owner: HWND, seq_before: u32, ms: u64) -> String {
    let end = std::time::Instant::now() + std::time::Duration::from_millis(ms);
    while std::time::Instant::now() < end {
        sleep_pump(30);
        if clipboard_seq() != seq_before {
            if let Some(t) = clipboard_text(owner) {
                if !t.trim().is_empty() {
                    return t;
                }
            }
        }
    }
    String::new()
}

fn describe_window(hwnd: HWND) -> String {
    unsafe {
        let mut title = [0u16; 256];
        GetWindowTextW(hwnd, title.as_mut_ptr(), title.len() as i32);
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        let mut exe = String::new();
        let hp = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if !hp.is_null() {
            let mut buf = [0u16; 512];
            let mut len = buf.len() as u32;
            if QueryFullProcessImageNameW(hp, 0, buf.as_mut_ptr(), &mut len) != 0 {
                let full = String::from_utf16_lossy(&buf[..len as usize]);
                exe = full.rsplit('\\').next().unwrap_or("").to_string();
            }
            CloseHandle(hp);
        }
        let t = from_wide(&title);
        if exe.is_empty() && t.is_empty() { "a text box in a Windows app".into() } else { format!("{} ({})", exe, t) }
    }
}

fn on_hotkey() {
    let Some((main, popup_hwnd, settings, busy)) = with(|a| (a.main, a.popup_hwnd, a.settings, a.popup.is_some())) else { return };
    if busy {
        return;
    }
    let target = unsafe { GetForegroundWindow() };
    if target.is_null() || target == popup_hwnd || target == settings || target == main {
        return;
    }
    let app_name = describe_window(target);
    // Finish a pending clipboard restore from the previous paste first.
    if let Some(Some(saved)) = with(|a| a.pending_restore.take()) {
        unsafe { KillTimer(main, TIMER_RESTORE) };
        restore_clip(main, &saved);
    }
    let saved_clip = clipboard_text(main);

    log(&format!("hotkey in {}", app_name));
    wait_modifiers_released(2000);
    sleep_pump(40);
    // 1) copy the current selection (two tries; Electron apps can be slow)
    let mut text = String::new();
    for attempt in 1..=2 {
        let seq = clipboard_seq();
        ctrl_combo('C');
        text = wait_clipboard_text(main, seq, if attempt == 1 { 500 } else { 400 });
        log(&format!("  ctrl+c #{} -> seq {} -> {} chars", attempt, if clipboard_seq() != seq { "changed" } else { "same" }, text.chars().count()));
        if !text.trim().is_empty() || unsafe { GetForegroundWindow() } != target {
            break;
        }
    }
    // 2) nothing selected: select all in the box, then copy (two tries)
    if text.trim().is_empty() && unsafe { GetForegroundWindow() } == target {
        ctrl_combo('A');
        sleep_pump(150);
        for attempt in 1..=2 {
            let seq = clipboard_seq();
            ctrl_combo('C');
            text = wait_clipboard_text(main, seq, if attempt == 1 { 1000 } else { 800 });
            log(&format!("  ctrl+a, ctrl+c #{} -> seq {} -> {} chars", attempt, if clipboard_seq() != seq { "changed" } else { "same" }, text.chars().count()));
            if !text.trim().is_empty() {
                break;
            }
        }
    }
    let restore = restore_clip;
    if text.trim().is_empty() {
        log("  FAILED: no text");
        restore(main, &saved_clip);
        balloon("Không lấy được chữ", "Hãy click vào ô chat (hoặc bôi đen đoạn cần sửa) rồi bấm lại phím tắt.", NIIF_INFO);
        return;
    }
    if text.chars().count() > 6000 {
        restore(main, &saved_clip);
        balloon("Đoạn văn quá dài", "Đoạn này trên 6000 ký tự. Hãy bôi đen phần cần sửa thôi.", NIIF_INFO);
        return;
    }
    // Put the user's clipboard back right away; we paste our own text later.
    restore(main, &saved_clip);

    let anchor = anchor_point(target);
    let _ = &anchor;
    with(|a| {
        a.popup = Some(Popup {
            target, text, saved_clip, app_name, req_id: 0, view: View::Loading,
            hover: None, hits: vec![], choosing: false, anchor,
        })
    });
    unsafe {
        SetWindowPos(popup_hwnd, HWND_TOPMOST, anchor.x, anchor.y, 10, 10, SWP_NOACTIVATE);
    }
    start_request();
    relayout();
    unsafe {
        ShowWindow(popup_hwnd, SW_SHOW);
        SetForegroundWindow(popup_hwnd);
        SetFocus(popup_hwnd);
    }
}

fn anchor_point(target: HWND) -> POINT {
    unsafe {
        let tid = GetWindowThreadProcessId(target, null_mut());
        let mut gi: GUITHREADINFO = std::mem::zeroed();
        gi.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
        if GetGUIThreadInfo(tid, &mut gi) != 0 && !gi.hwndCaret.is_null() && (gi.rcCaret.bottom > gi.rcCaret.top) {
            let mut pt = POINT { x: gi.rcCaret.left, y: gi.rcCaret.top };
            ClientToScreen(gi.hwndCaret, &mut pt);
            return pt;
        }
        let mut pt = POINT { x: 0, y: 0 };
        GetCursorPos(&mut pt);
        pt
    }
}

fn start_request() {
    let Some(job) = with(|a| {
        a.req_counter += 1;
        let id = a.req_counter;
        let p = a.popup.as_mut()?;
        p.req_id = id;
        p.view = View::Loading;
        p.hover = None;
        Some((id, a.popup_hwnd as usize, a.cfg.clone(), a.cfg.api_key(), p.text.clone(), p.app_name.clone()))
    })
    .flatten() else { return };
    let (id, hwnd, cfg, key, text, app) = job;
    std::thread::spawn(move || {
        let r = api::suggest(&key, &cfg.model, &cfg.tone, cfg.count, &app, &text);
        let ptr = Box::into_raw(Box::new(r));
        unsafe {
            if PostMessageW(hwnd as HWND, WM_RESULT, id as usize, ptr as isize) == 0 {
                drop(Box::from_raw(ptr));
            }
        }
    });
}

fn close_popup(focus_target: bool) {
    let Some((hwnd, p)) = with(|a| (a.popup_hwnd, a.popup.take())) else { return };
    unsafe {
        ShowWindow(hwnd, SW_HIDE);
        if let Some(p) = p {
            if focus_target {
                SetForegroundWindow(p.target);
            }
        }
    }
}

fn choose(i: usize) {
    let Some(Some((popup_hwnd, main, target, text, saved))) = with(|a| {
        let p = a.popup.as_mut()?;
        let View::List(list) = &p.view else { return None };
        let s = list.get(i)?.text.clone();
        p.choosing = true;
        Some((a.popup_hwnd, a.main, p.target, s, p.saved_clip.clone()))
    }) else { return };
    unsafe {
        ShowWindow(popup_hwnd, SW_HIDE);
        with(|a| a.popup = None);
        SetForegroundWindow(target);
        sleep_pump(150);
        clipboard_set(main, &text, true);
        wait_modifiers_released(1000);
        ctrl_combo('V'); // the original text is still selected, so this replaces it
        with(|a| a.pending_restore = Some(saved));
        SetTimer(main, TIMER_RESTORE, 800, None);
    }
}

fn do_action(act: Action) {
    match act {
        Action::Choose(i) => choose(i),
        Action::Retry => {
            start_request();
            relayout();
        }
        Action::Close => close_popup(true),
        Action::Settings => {
            close_popup(true);
            open_settings();
        }
    }
}

// ---------------------------------------------------------------- popup drawing
struct Fonts {
    head: HFONT,
    body: HFONT,
    small: HFONT,
    small_bold: HFONT,
}

fn make_font(px: i32, weight: i32) -> HFONT {
    unsafe {
        CreateFontW(-px, 0, 0, 0, weight, 0, 0, 0, DEFAULT_CHARSET as u32, OUT_DEFAULT_PRECIS as u32, CLIP_DEFAULT_PRECIS as u32, CLEARTYPE_QUALITY as u32, (DEFAULT_PITCH | FF_DONTCARE) as u32, w("Segoe UI").as_ptr())
    }
}

impl Fonts {
    fn new(s: f32) -> Fonts {
        Fonts {
            head: make_font((15.0 * s) as i32, 600),
            body: make_font((14.0 * s) as i32, 400),
            small: make_font((12.0 * s) as i32, 400),
            small_bold: make_font((12.0 * s) as i32, 600),
        }
    }
}
impl Drop for Fonts {
    fn drop(&mut self) {
        unsafe {
            DeleteObject(self.head);
            DeleteObject(self.body);
            DeleteObject(self.small);
            DeleteObject(self.small_bold);
        }
    }
}

const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    r as u32 | (g as u32) << 8 | (b as u32) << 16
}
const ACCENT: COLORREF = rgb(91, 91, 214);
const TEXT: COLORREF = rgb(28, 28, 30);
const GRAY: COLORREF = rgb(120, 120, 128);
const RED: COLORREF = rgb(180, 35, 24);
const BG: COLORREF = rgb(255, 255, 255);
const ITEM_BG: COLORREF = rgb(250, 250, 255);
const ITEM_HOVER: COLORREF = rgb(238, 238, 255);
const ITEM_BORDER: COLORREF = rgb(226, 226, 236);

unsafe fn text_block(hdc: HDC, font: HFONT, color: COLORREF, s: &str, x: i32, y: i32, width: i32, draw: bool) -> i32 {
    let ws: Vec<u16> = s.encode_utf16().collect();
    SelectObject(hdc, font);
    let mut r = RECT { left: x, top: y, right: x + width, bottom: y };
    let flags = DT_WORDBREAK | DT_NOPREFIX | DT_EDITCONTROL;
    DrawTextW(hdc, ws.as_ptr(), ws.len() as i32, &mut r, flags | DT_CALCRECT);
    let h = r.bottom - r.top;
    if draw {
        let mut r2 = RECT { left: x, top: y, right: x + width, bottom: y + h };
        SetTextColor(hdc, color);
        DrawTextW(hdc, ws.as_ptr(), ws.len() as i32, &mut r2, flags);
    }
    h
}

unsafe fn text_width(hdc: HDC, font: HFONT, s: &str) -> i32 {
    let ws: Vec<u16> = s.encode_utf16().collect();
    SelectObject(hdc, font);
    let mut r = RECT { left: 0, top: 0, right: 10000, bottom: 0 };
    DrawTextW(hdc, ws.as_ptr(), ws.len() as i32, &mut r, DT_SINGLELINE | DT_NOPREFIX | DT_CALCRECT);
    r.right
}

unsafe fn round_box(hdc: HDC, r: &RECT, fill: COLORREF, border: COLORREF, radius: i32) {
    let pen = CreatePen(PS_SOLID, 1, border);
    let br = CreateSolidBrush(fill);
    let op = SelectObject(hdc, pen);
    let ob = SelectObject(hdc, br);
    RoundRect(hdc, r.left, r.top, r.right, r.bottom, radius, radius);
    SelectObject(hdc, op);
    SelectObject(hdc, ob);
    DeleteObject(pen);
    DeleteObject(br);
}

/// Lays out (and optionally draws) the popup. Returns total height and the clickable areas.
unsafe fn layout(hdc: HDC, s: f32, p: &Popup, draw: bool) -> (i32, Vec<(RECT, Action)>) {
    let f = Fonts::new(s);
    let sc = |v: f32| (v * s) as i32;
    let width = sc(460.0);
    let pad = sc(14.0);
    let inner = width - 2 * pad;
    let mut hits = vec![];
    let mut y = pad;
    SetBkMode(hdc, TRANSPARENT as i32);

    y += text_block(hdc, f.head, ACCENT, "Phiên bản lịch sự hơn", pad, y, inner, draw) + sc(8.0);

    let mut buttons: Vec<(&str, Action)> = vec![];
    match &p.view {
        View::Loading => {
            y += text_block(hdc, f.body, GRAY, "Đang viết lại cho lịch sự hơn…", pad, y, inner, draw) + sc(6.0);
            buttons.push(("Huỷ (Esc)", Action::Close));
        }
        View::Error(e) => {
            let no_key = e == "NO_KEY";
            let msg = if no_key { "Chưa có Claude API key. Mở Cài đặt để thêm key." } else { e.as_str() };
            y += text_block(hdc, f.body, RED, msg, pad, y, inner, draw) + sc(10.0);
            if no_key || msg.contains("API key") {
                buttons.push(("Mở cài đặt", Action::Settings));
            } else {
                buttons.push(("Thử lại (R)", Action::Retry));
            }
            buttons.push(("Đóng (Esc)", Action::Close));
        }
        View::List(list) => {
            let ip = sc(10.0);
            for (i, sug) in list.iter().enumerate() {
                let label = if sug.label.is_empty() { format!("{}  ·  Gợi ý {}", i + 1, i + 1) } else { format!("{}  ·  {}", i + 1, sug.label) };
                let lh = text_block(hdc, f.small_bold, ACCENT, &label, 0, 0, inner - 2 * ip, false);
                let th = text_block(hdc, f.body, TEXT, &sug.text, 0, 0, inner - 2 * ip, false);
                let r = RECT { left: pad, top: y, right: pad + inner, bottom: y + ip + lh + sc(3.0) + th + ip };
                if draw {
                    let hov = p.hover == Some(Action::Choose(i));
                    round_box(hdc, &r, if hov { ITEM_HOVER } else { ITEM_BG }, if hov { ACCENT } else { ITEM_BORDER }, sc(10.0));
                    text_block(hdc, f.small_bold, ACCENT, &label, r.left + ip, r.top + ip, inner - 2 * ip, true);
                    text_block(hdc, f.body, TEXT, &sug.text, r.left + ip, r.top + ip + lh + sc(3.0), inner - 2 * ip, true);
                }
                hits.push((r, Action::Choose(i)));
                y = r.bottom + sc(8.0);
            }
            buttons.push(("Gợi ý khác (R)", Action::Retry));
            buttons.push(("Giữ nguyên (Esc)", Action::Close));
        }
    }

    // button row
    let bh = sc(28.0);
    let mut x = pad;
    for (label, act) in buttons {
        let bw = text_width(hdc, f.small, label) + sc(22.0);
        let r = RECT { left: x, top: y, right: x + bw, bottom: y + bh };
        if draw {
            let hov = p.hover == Some(act);
            round_box(hdc, &r, if hov { ITEM_HOVER } else { BG }, if hov { ACCENT } else { ITEM_BORDER }, sc(8.0));
            let ws: Vec<u16> = label.encode_utf16().collect();
            let mut rr = r;
            SelectObject(hdc, f.small);
            SetTextColor(hdc, TEXT);
            DrawTextW(hdc, ws.as_ptr(), ws.len() as i32, &mut rr, DT_SINGLELINE | DT_CENTER | DT_VCENTER | DT_NOPREFIX);
        }
        hits.push((r, act));
        x = r.right + sc(8.0);
    }
    y += bh + sc(8.0);
    if let View::List(list) = &p.view {
        let hint = format!("Bấm phím 1–{} hoặc click để thay vào ô chat", list.len());
        y += text_block(hdc, f.small, GRAY, &hint, pad, y, inner, draw);
    }
    (y + pad, hits)
}

fn relayout() {
    let Some((hwnd, Some(anchor))) = with(|a| (a.popup_hwnd, a.popup.as_ref().map(|p| p.anchor))) else { return };
    unsafe {
        let dpi = GetDpiForWindow(hwnd).max(96);
        let s = dpi as f32 / 96.0;
        let hdc = GetDC(hwnd);
        let res = with(|a| a.popup.as_ref().map(|p| layout(hdc, s, p, false))).flatten();
        ReleaseDC(hwnd, hdc);
        let Some((h, hits)) = res else { return };
        with(|a| if let Some(p) = a.popup.as_mut() { p.hits = hits });
        let width = (460.0 * s) as i32;
        // place above the caret/mouse if there is room, else below
        let (ax, ay) = (anchor.x, anchor.y);
        let mon = MonitorFromPoint(anchor, MONITOR_DEFAULTTONEAREST);
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(mon, &mut mi);
        let wa = mi.rcWork;
        let m = (8.0 * s) as i32;
        let x = (ax - width / 2).clamp(wa.left + m, (wa.right - width - m).max(wa.left + m));
        let y = if ay - h - 2 * m >= wa.top { ay - h - m } else { (ay + (24.0 * s) as i32).min(wa.bottom - h - m).max(wa.top + m) };
        SetWindowPos(hwnd, HWND_TOPMOST, x, y, width, h, SWP_NOACTIVATE);
        InvalidateRect(hwnd, null(), 0);
    }
}

unsafe extern "system" fn popup_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            let mut rc = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            GetClientRect(hwnd, &mut rc);
            let mem = CreateCompatibleDC(hdc);
            let bmp = CreateCompatibleBitmap(hdc, rc.right, rc.bottom);
            let old = SelectObject(mem, bmp);
            let bg = CreateSolidBrush(BG);
            FillRect(mem, &rc, bg);
            DeleteObject(bg);
            let s = GetDpiForWindow(hwnd).max(96) as f32 / 96.0;
            with(|a| if let Some(p) = a.popup.as_ref() { layout(mem, s, p, true); });
            // 1px border
            let br = CreateSolidBrush(rgb(200, 200, 210));
            FrameRect(mem, &rc, br);
            DeleteObject(br);
            BitBlt(hdc, 0, 0, rc.right, rc.bottom, mem, 0, 0, SRCCOPY);
            SelectObject(mem, old);
            DeleteObject(bmp);
            DeleteDC(mem);
            EndPaint(hwnd, &ps);
            0
        }
        WM_ERASEBKGND => 1,
        WM_MOUSEMOVE => {
            let pt = POINT { x: (lp & 0xFFFF) as i16 as i32, y: ((lp >> 16) & 0xFFFF) as i16 as i32 };
            let changed = with(|a| {
                let p = a.popup.as_mut()?;
                let h = p.hits.iter().find(|(r, _)| PtInRect(r, pt) != 0).map(|(_, a)| *a);
                if h != p.hover { p.hover = h; Some(()) } else { None }
            }).flatten().is_some();
            let mut tme = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
            TrackMouseEvent(&mut tme);
            if changed { InvalidateRect(hwnd, null(), 0); }
            0
        }
        WM_MOUSELEAVE_ => {
            with(|a| if let Some(p) = a.popup.as_mut() { p.hover = None });
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_SETCURSOR => {
            let over = with(|a| a.popup.as_ref().map(|p| p.hover.is_some())).flatten().unwrap_or(false);
            SetCursor(LoadCursorW(null_mut(), if over { IDC_HAND } else { IDC_ARROW }));
            1
        }
        WM_LBUTTONUP => {
            let pt = POINT { x: (lp & 0xFFFF) as i16 as i32, y: ((lp >> 16) & 0xFFFF) as i16 as i32 };
            let act = with(|a| a.popup.as_ref().and_then(|p| p.hits.iter().find(|(r, _)| PtInRect(r, pt) != 0).map(|(_, a)| *a))).flatten();
            if let Some(act) = act { do_action(act); }
            0
        }
        WM_KEYDOWN => {
            let vk = wp as u32;
            let n = with(|a| a.popup.as_ref().map(|p| if let View::List(l) = &p.view { l.len() } else { 0 })).flatten().unwrap_or(0);
            let hover = with(|a| a.popup.as_ref().and_then(|p| p.hover)).flatten();
            match vk {
                0x1B => do_action(Action::Close),
                0x31..=0x39 if ((vk - 0x31) as usize) < n => do_action(Action::Choose((vk - 0x31) as usize)),
                0x61..=0x69 if ((vk - 0x61) as usize) < n => do_action(Action::Choose((vk - 0x61) as usize)),
                0x52 => do_action(Action::Retry), // R
                0x26 | 0x28 if n > 0 => {
                    // Up / Down
                    let cur = match hover { Some(Action::Choose(i)) => i as i32, _ => -1 };
                    let next = if vk == 0x28 { (cur + 1).min(n as i32 - 1) } else { (cur - 1).max(0) };
                    with(|a| if let Some(p) = a.popup.as_mut() { p.hover = Some(Action::Choose(next as usize)) });
                    InvalidateRect(hwnd, null(), 0);
                }
                0x0D => { if let Some(act) = hover { do_action(act) } }
                _ => {}
            }
            0
        }
        WM_ACTIVATE => {
            if (wp & 0xFFFF) as u32 == WA_INACTIVE {
                let choosing = with(|a| a.popup.as_ref().map(|p| p.choosing)).flatten();
                if choosing == Some(false) {
                    PostMessageW(hwnd, WM_CLOSE_POPUP, 0, 0);
                }
            }
            0
        }
        WM_CLOSE_POPUP => {
            // user clicked somewhere else: just hide, don't steal focus back
            let still = with(|a| a.popup.is_some()).unwrap_or(false);
            if still && GetForegroundWindow() != hwnd { close_popup(false); }
            0
        }
        WM_RESULT => {
            let res = Box::from_raw(lp as *mut ApiResult);
            let id = wp as u64;
            let applied = with(|a| {
                let p = a.popup.as_mut()?;
                if p.req_id != id { return None; }
                p.view = match *res {
                    ApiResult::Ok(list) => View::List(list),
                    ApiResult::Err(e) => View::Error(e),
                };
                p.hover = None;
                Some(())
            }).flatten();
            if applied.is_some() { relayout(); }
            0
        }
        WM_DPICHANGED => { relayout(); 0 }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

// ---------------------------------------------------------------- settings window
const IDC_KEY: i32 = 101;
const IDC_MODEL: i32 = 102;
const IDC_TONE: i32 = 103;
const IDC_COUNT: i32 = 104;
const IDC_HOTKEY: i32 = 105;
const IDC_AUTO: i32 = 106;
const IDC_GETKEY: i32 = 109;
const IDOK_: i32 = 1;
const IDCANCEL_: i32 = 2;

thread_local! {
    static SETTINGS_FONT: RefCell<HFONT> = const { RefCell::new(null_mut()) };
}

fn open_settings() {
    let Some((existing, hinst, cfg)) = with(|a| (a.settings, a.hinst, a.cfg.clone())) else { return };
    unsafe {
        if !existing.is_null() {
            ShowWindow(existing, SW_SHOW);
            SetForegroundWindow(existing);
            return;
        }
        let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU;
        let hwnd = CreateWindowExW(WS_EX_TOPMOST | WS_EX_CONTROLPARENT, w("PoliteSentenceSettings").as_ptr(), w("PoliteSentence – Cài đặt").as_ptr(), style, CW_USEDEFAULT, CW_USEDEFAULT, 100, 100, null_mut(), null_mut(), hinst, null());
        with(|a| a.settings = hwnd);
        let s = GetDpiForWindow(hwnd).max(96) as f32 / 96.0;
        let sc = |v: i32| (v as f32 * s) as i32;
        let font = make_font(sc(15), 400);
        SETTINGS_FONT.with(|f| *f.borrow_mut() = font);

        let mk = |class: &str, text: &str, st: u32, ex: u32, x: i32, y: i32, cw: i32, ch: i32, id: i32| -> HWND {
            let h = CreateWindowExW(ex, w(class).as_ptr(), w(text).as_ptr(), WS_CHILD | WS_VISIBLE | st, sc(x), sc(y), sc(cw), sc(ch), hwnd, id as isize as HMENU, hinst, null());
            SendMessageW(h, WM_SETFONT, font as usize, 1);
            h
        };
        let lx = 16; let cx = 150; let cw = 330; let mut y = 18;
        mk("STATIC", "Claude API key", 0, 0, lx, y + 4, 130, 22, -1);
        let key = mk("EDIT", &cfg.api_key(), WS_TABSTOP | ES_PASSWORD as u32 | ES_AUTOHSCROLL as u32, WS_EX_CLIENTEDGE, cx, y, cw, 26, IDC_KEY);
        y += 32;
        mk("BUTTON", "Lấy API key ở console.anthropic.com…", WS_TABSTOP | BS_PUSHBUTTON as u32, 0, cx, y, cw, 26, IDC_GETKEY);
        y += 40;
        mk("STATIC", "Mô hình", 0, 0, lx, y + 4, 130, 22, -1);
        let model = mk("COMBOBOX", "", WS_TABSTOP | WS_VSCROLL | CBS_DROPDOWNLIST as u32, 0, cx, y, cw, 200, IDC_MODEL);
        for (_, label) in MODELS { SendMessageW(model, CB_ADDSTRING, 0, w(label).as_ptr() as isize); }
        SendMessageW(model, CB_SETCURSEL, MODELS.iter().position(|(id, _)| *id == cfg.model).unwrap_or(0), 0);
        y += 36;
        mk("STATIC", "Giọng văn", 0, 0, lx, y + 4, 130, 22, -1);
        let tone = mk("COMBOBOX", "", WS_TABSTOP | WS_VSCROLL | CBS_DROPDOWNLIST as u32, 0, cx, y, cw, 200, IDC_TONE);
        for (_, label) in TONES { SendMessageW(tone, CB_ADDSTRING, 0, w(label).as_ptr() as isize); }
        SendMessageW(tone, CB_SETCURSEL, TONES.iter().position(|(id, _)| *id == cfg.tone).unwrap_or(0), 0);
        y += 36;
        mk("STATIC", "Số gợi ý (1–5)", 0, 0, lx, y + 4, 130, 22, -1);
        mk("EDIT", &cfg.count.to_string(), WS_TABSTOP | ES_NUMBER as u32, WS_EX_CLIENTEDGE, cx, y, 60, 26, IDC_COUNT);
        y += 36;
        mk("STATIC", "Phím tắt", 0, 0, lx, y + 4, 130, 22, -1);
        mk("EDIT", &cfg.hotkey, WS_TABSTOP | ES_AUTOHSCROLL as u32, WS_EX_CLIENTEDGE, cx, y, 160, 26, IDC_HOTKEY);
        mk("STATIC", "vd: Ctrl+Shift+Y, Ctrl+Alt+P", 0, 0, cx + 170, y + 4, 170, 22, -1);
        y += 36;
        let auto = mk("BUTTON", "Chạy cùng Windows", WS_TABSTOP | BS_AUTOCHECKBOX as u32, 0, cx, y, cw, 24, IDC_AUTO);
        SendMessageW(auto, BM_SETCHECK, if autostart_enabled() { 1 } else { 0 }, 0);
        y += 34;
        mk("STATIC", "API key được mã hoá bằng tài khoản Windows của bạn. Chữ chỉ được gửi tới Claude khi bạn bấm phím tắt.", 0, 0, lx, y, 464, 40, -1);
        y += 50;
        mk("BUTTON", "Lưu", WS_TABSTOP | BS_DEFPUSHBUTTON as u32, 0, 300, y, 88, 30, IDOK_);
        mk("BUTTON", "Huỷ", WS_TABSTOP | BS_PUSHBUTTON as u32, 0, 396, y, 88, 30, IDCANCEL_);
        y += 46;

        // size the window so the client area fits, center it
        let mut r = RECT { left: 0, top: 0, right: sc(500), bottom: sc(y) };
        AdjustWindowRectEx(&mut r, style, 0, WS_EX_TOPMOST);
        let (ww, wh) = (r.right - r.left, r.bottom - r.top);
        let mut pt = POINT { x: 0, y: 0 };
        GetCursorPos(&mut pt);
        let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(mon, &mut mi);
        let wa = mi.rcWork;
        SetWindowPos(hwnd, null_mut(), wa.left + (wa.right - wa.left - ww) / 2, wa.top + (wa.bottom - wa.top - wh) / 2, ww, wh, SWP_NOZORDER);
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
        SetFocus(key);
    }
}

unsafe fn get_text(h: HWND) -> String {
    let len = GetWindowTextLengthW(h);
    let mut buf = vec![0u16; (len + 1) as usize];
    GetWindowTextW(h, buf.as_mut_ptr(), len + 1);
    from_wide(&buf)
}

unsafe fn save_settings(hwnd: HWND) -> bool {
    let item = |id: i32| GetDlgItem(hwnd, id);
    let hk = get_text(item(IDC_HOTKEY)).trim().to_string();
    if parse_hotkey(&hk).is_none() {
        MessageBoxW(hwnd, w(&format!("Phím tắt '{}' không hợp lệ.\nVí dụ hợp lệ: Ctrl+Shift+Y, Ctrl+Alt+P, Ctrl+Shift+F9", hk)).as_ptr(), w("PoliteSentence").as_ptr(), MB_ICONWARNING);
        return false;
    }
    let key = get_text(item(IDC_KEY));
    let m = SendMessageW(item(IDC_MODEL), CB_GETCURSEL, 0, 0).max(0) as usize;
    let t = SendMessageW(item(IDC_TONE), CB_GETCURSEL, 0, 0).max(0) as usize;
    let count: u32 = get_text(item(IDC_COUNT)).trim().parse().unwrap_or(3).clamp(1, 5);
    let auto = SendMessageW(item(IDC_AUTO), BM_GETCHECK, 0, 0) == 1;
    with(|a| {
        a.cfg.set_api_key(&key);
        a.cfg.model = MODELS[m.min(MODELS.len() - 1)].0.to_string();
        a.cfg.tone = TONES[t.min(TONES.len() - 1)].0.to_string();
        a.cfg.count = count;
        a.cfg.hotkey = hk.clone();
        a.cfg.save();
    });
    set_autostart(auto);
    if register_hotkey() {
        if key.trim().is_empty() {
            balloon("Đã lưu", "Chưa có API key nên app chưa gợi ý được.", NIIF_WARNING);
        } else {
            balloon("Đã lưu", &format!("Viết tin nhắn ở bất kỳ đâu rồi bấm {}.", hk), NIIF_INFO);
        }
    }
    true
}

unsafe extern "system" fn settings_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_COMMAND => {
            match (wp & 0xFFFF) as i32 {
                IDOK_ => { if save_settings(hwnd) { DestroyWindow(hwnd); } }
                IDCANCEL_ => { DestroyWindow(hwnd); }
                IDC_GETKEY => {
                    ShellExecuteW(null_mut(), w("open").as_ptr(), w("https://console.anthropic.com/settings/keys").as_ptr(), null(), null(), SW_SHOWNORMAL);
                }
                _ => {}
            }
            0
        }
        WM_CTLCOLORSTATIC => {
            SetBkMode(wp as HDC, TRANSPARENT as i32);
            GetSysColorBrush(COLOR_WINDOW) as LRESULT
        }
        WM_CLOSE => { DestroyWindow(hwnd); 0 }
        WM_DESTROY => {
            with(|a| a.settings = null_mut());
            SETTINGS_FONT.with(|f| { let h = std::mem::replace(&mut *f.borrow_mut(), null_mut()); if !h.is_null() { DeleteObject(h); } });
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}
