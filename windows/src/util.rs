//! Small Win32 helpers: wide strings, clipboard, keyboard input, DPAPI, registry, config.
use std::ffi::c_void;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Security::Cryptography::*;
use windows_sys::Win32::System::DataExchange::*;
use windows_sys::Win32::System::Memory::*;
use windows_sys::Win32::System::Registry::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;

pub const CF_UNICODETEXT: u32 = 13;

pub fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn from_wide(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}

pub fn copy_to_fixed(dst: &mut [u16], s: &str) {
    let v: Vec<u16> = s.encode_utf16().take(dst.len() - 1).collect();
    dst[..v.len()].copy_from_slice(&v);
    dst[v.len()] = 0;
}

// ---------------- waiting on the UI thread ----------------
/// Sleep without blocking messages that other apps *send* to us. This matters for the clipboard:
/// when we own it, another app's EmptyClipboard() waits for our window to answer WM_DESTROYCLIPBOARD,
/// so a plain sleep would make their Ctrl+C hang until we give up.
pub fn sleep_pump(ms: u64) {
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    let end = std::time::Instant::now() + std::time::Duration::from_millis(ms);
    loop {
        let now = std::time::Instant::now();
        if now >= end {
            break;
        }
        let left = (end - now).as_millis() as u32;
        unsafe {
            MsgWaitForMultipleObjects(0, std::ptr::null(), 0, left, QS_SENDMESSAGE);
            let mut msg: MSG = std::mem::zeroed();
            PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_NOREMOVE | PM_QS_SENDMESSAGE);
        }
    }
}

// ---------------- clipboard ----------------
fn open_clipboard(owner: HWND) -> bool {
    for _ in 0..20 {
        if unsafe { OpenClipboard(owner) } != 0 {
            return true;
        }
        sleep_pump(15);
    }
    false
}

pub fn clipboard_text(owner: HWND) -> Option<String> {
    unsafe {
        if IsClipboardFormatAvailable(CF_UNICODETEXT) == 0 || !open_clipboard(owner) {
            return None;
        }
        let h = GetClipboardData(CF_UNICODETEXT);
        let mut out = None;
        if !h.is_null() {
            let p = GlobalLock(h) as *const u16;
            if !p.is_null() {
                let mut len = 0usize;
                while *p.add(len) != 0 {
                    len += 1;
                }
                out = Some(String::from_utf16_lossy(std::slice::from_raw_parts(p, len)));
                GlobalUnlock(h);
            }
        }
        CloseClipboard();
        out
    }
}

pub fn clipboard_clear(owner: HWND) {
    unsafe {
        if open_clipboard(owner) {
            EmptyClipboard();
            CloseClipboard();
        }
    }
}

/// Put text on the clipboard. `private` keeps it out of Windows clipboard history (Win+V).
pub fn clipboard_set(owner: HWND, text: &str, private: bool) -> bool {
    unsafe {
        if !open_clipboard(owner) {
            return false;
        }
        EmptyClipboard();
        let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        let bytes = wide.len() * 2;
        let hmem = GlobalAlloc(GMEM_MOVEABLE, bytes);
        let mut ok = false;
        if !hmem.is_null() {
            let p = GlobalLock(hmem) as *mut u16;
            if !p.is_null() {
                std::ptr::copy_nonoverlapping(wide.as_ptr(), p, wide.len());
                GlobalUnlock(hmem);
                ok = !SetClipboardData(CF_UNICODETEXT, hmem as HANDLE).is_null();
            }
        }
        if private {
            for name in ["ExcludeClipboardContentFromMonitorProcessing", "CanIncludeInClipboardHistory"] {
                let fmt = RegisterClipboardFormatW(w(name).as_ptr());
                let h = GlobalAlloc(GMEM_MOVEABLE, 4);
                if !h.is_null() {
                    let p = GlobalLock(h) as *mut u32;
                    if !p.is_null() {
                        *p = 0;
                        GlobalUnlock(h);
                    }
                    SetClipboardData(fmt, h as HANDLE);
                }
            }
        }
        CloseClipboard();
        ok
    }
}

pub fn clipboard_seq() -> u32 {
    unsafe { GetClipboardSequenceNumber() }
}

// ---------------- keyboard ----------------
pub fn wait_modifiers_released(timeout_ms: u64) {
    let keys = [VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN];
    let end = std::time::Instant::now() + std::time::Duration::from_millis(timeout_ms);
    while std::time::Instant::now() < end {
        let any = keys.iter().any(|&k| unsafe { GetAsyncKeyState(k as i32) } as u16 & 0x8000 != 0);
        if !any {
            return;
        }
        sleep_pump(20);
    }
}

fn key(vk: u16, up: bool) -> INPUT {
    let mut i: INPUT = unsafe { std::mem::zeroed() };
    i.r#type = INPUT_KEYBOARD;
    // Send the scan code too: some apps (Chromium/Electron, Vietnamese input tools) look at it.
    let scan = unsafe { MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC) } as u16;
    i.Anonymous.ki = KEYBDINPUT { wVk: vk, wScan: scan, dwFlags: if up { KEYEVENTF_KEYUP } else { 0 }, time: 0, dwExtraInfo: 0x5053 };
    i
}

fn send(inputs: &[INPUT]) {
    unsafe {
        SendInput(inputs.len() as u32, inputs.as_ptr(), std::mem::size_of::<INPUT>() as i32);
    }
}

/// Press Ctrl+<letter>, with small pauses so slow apps (Teams, Slack) see a real key press.
pub fn ctrl_combo(letter: char) {
    let vk = letter.to_ascii_uppercase() as u16;
    let pause = || sleep_pump(15);
    // if Shift (from Ctrl+Shift+Y) is still held, release it so we send Ctrl+C and not Ctrl+Shift+C
    if unsafe { GetAsyncKeyState(VK_SHIFT as i32) } as u16 & 0x8000 != 0 {
        send(&[key(VK_SHIFT, true), key(VK_LSHIFT, true), key(VK_RSHIFT, true)]);
    }
    send(&[key(VK_CONTROL, false)]);
    pause();
    send(&[key(vk, false)]);
    pause();
    send(&[key(vk, true)]);
    pause();
    send(&[key(VK_CONTROL, true)]);
}

// ---------------- log (helps diagnose copy problems) ----------------
pub fn log(msg: &str) {
    use std::io::Write;
    let base = std::env::var_os("APPDATA").map(std::path::PathBuf::from).unwrap_or_else(|| ".".into());
    let dir = base.join("PoliteSentence");
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("log.txt");
    if std::fs::metadata(&path).map(|m| m.len() > 200_000).unwrap_or(false) {
        let _ = std::fs::rename(&path, dir.join("log.old.txt"));
    }
    let mut st: windows_sys::Win32::Foundation::SYSTEMTIME = unsafe { std::mem::zeroed() };
    unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut st) };
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}  {}", st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond, st.wMilliseconds, msg);
    }
}

// ---------------- DPAPI ----------------
pub fn protect(plain: &str) -> Option<String> {
    use base64::Engine;
    unsafe {
        let data = plain.as_bytes();
        let inb = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
        let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: null_mut() };
        if CryptProtectData(&inb, null(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out) == 0 {
            return None;
        }
        let v = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        LocalFree(out.pbData as *mut c_void);
        Some(base64::engine::general_purpose::STANDARD.encode(v))
    }
}

pub fn unprotect(b64: &str) -> Option<String> {
    use base64::Engine;
    let data = base64::engine::general_purpose::STANDARD.decode(b64.trim()).ok()?;
    unsafe {
        let inb = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
        let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: null_mut() };
        if CryptUnprotectData(&inb, null_mut(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out) == 0 {
            return None;
        }
        let v = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        LocalFree(out.pbData as *mut c_void);
        String::from_utf8(v).ok()
    }
}

// ---------------- autostart (HKCU Run key) ----------------
const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const RUN_VALUE: &str = "PoliteSentence";

fn open_run_key(access: u32) -> Option<HKEY> {
    let mut hk: HKEY = null_mut();
    let r = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, w(RUN_KEY).as_ptr(), 0, access, &mut hk) };
    if r == 0 { Some(hk) } else { None }
}

pub fn autostart_enabled() -> bool {
    if let Some(hk) = open_run_key(KEY_QUERY_VALUE) {
        let r = unsafe { RegQueryValueExW(hk, w(RUN_VALUE).as_ptr(), null(), null_mut(), null_mut(), null_mut()) };
        unsafe { RegCloseKey(hk) };
        return r == 0;
    }
    false
}

pub fn set_autostart(on: bool) {
    if let Some(hk) = open_run_key(KEY_SET_VALUE) {
        unsafe {
            if on {
                let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default();
                let val = w(&format!("\"{}\" --autostart", exe));
                RegSetValueExW(hk, w(RUN_VALUE).as_ptr(), 0, REG_SZ, val.as_ptr() as *const u8, (val.len() * 2) as u32);
            } else {
                RegDeleteValueW(hk, w(RUN_VALUE).as_ptr());
            }
            RegCloseKey(hk);
        }
    }
}

// ---------------- config ----------------
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Config {
    pub api_key_protected: String,
    pub model: String,
    pub tone: String,
    pub count: u32,
    pub hotkey: String,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            api_key_protected: String::new(),
            model: "claude-opus-5-5".into(),
            tone: "friendly-professional".into(),
            count: 3,
            hotkey: "Ctrl+Shift+Y".into(),
        }
    }
}

fn config_path() -> std::path::PathBuf {
    let base = std::env::var_os("APPDATA").map(std::path::PathBuf::from).unwrap_or_else(|| ".".into());
    base.join("PoliteSentence").join("config.json")
}

impl Config {
    pub fn load() -> Config {
        std::fs::read_to_string(config_path())
            .ok()
            .and_then(|s| serde_json::from_str(s.trim_start_matches('\u{feff}')).ok())
            .unwrap_or_default()
    }
    pub fn save(&self) {
        let p = config_path();
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::write(p, serde_json::to_string_pretty(self).unwrap_or_default());
    }
    pub fn api_key(&self) -> String {
        if !self.api_key_protected.is_empty() {
            if let Some(k) = unprotect(&self.api_key_protected) {
                return k;
            }
        }
        std::env::var("ANTHROPIC_API_KEY").unwrap_or_default()
    }
    pub fn set_api_key(&mut self, key: &str) {
        let k = key.trim();
        self.api_key_protected = if k.is_empty() { String::new() } else { protect(k).unwrap_or_default() };
    }
}

// ---------------- hotkey parsing (pure, unit-tested) ----------------
pub const MOD_ALT: u32 = 1;
pub const MOD_CONTROL: u32 = 2;
pub const MOD_SHIFT: u32 = 4;
pub const MOD_WIN: u32 = 8;

pub fn parse_hotkey(s: &str) -> Option<(u32, u32)> {
    let mut mods = 0u32;
    let mut vk = 0u32;
    for part in s.split('+').map(|p| p.trim()).filter(|p| !p.is_empty()) {
        match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => mods |= MOD_CONTROL,
            "shift" => mods |= MOD_SHIFT,
            "alt" => mods |= MOD_ALT,
            "win" => mods |= MOD_WIN,
            "space" => vk = 0x20,
            k if k.len() == 1 && k.chars().all(|c| c.is_ascii_alphanumeric()) => {
                vk = k.chars().next()?.to_ascii_uppercase() as u32
            }
            k if k.starts_with('f') && k.len() <= 3 => {
                let n: u32 = k[1..].parse().ok()?;
                if !(1..=12).contains(&n) {
                    return None;
                }
                vk = 0x6F + n;
            }
            _ => return None,
        }
    }
    if mods == 0 || vk == 0 { None } else { Some((mods, vk)) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hotkeys() {
        assert_eq!(parse_hotkey("Ctrl+Shift+Y"), Some((MOD_CONTROL | MOD_SHIFT, b'Y' as u32)));
        assert_eq!(parse_hotkey("ctrl + alt + p"), Some((MOD_CONTROL | MOD_ALT, b'P' as u32)));
        assert_eq!(parse_hotkey("Win+F9"), Some((MOD_WIN, 0x78)));
        assert_eq!(parse_hotkey("Y"), None);
        assert_eq!(parse_hotkey("Ctrl+Shift+Banana"), None);
    }
}
