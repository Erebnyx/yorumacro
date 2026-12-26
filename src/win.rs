//! Win32 包裝：找視窗、座標換算、送出輸入。
use crate::model::{Button, Mods, Target};
use std::{mem::{size_of, zeroed}, ptr::null_mut};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::{Dwm::*, Gdi::{ClientToScreen, GetDC, GetPixel, ReleaseDC, ScreenToClient}},
    Security::*,
    System::Threading::*,
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

/// 標記自己送出的輸入，鉤子才不會把它當成使用者按的。
pub const MARK: usize = 0x4E45_4F4E;

pub struct WinInfo { pub hwnd: isize, pub exe: String, pub title: String }

fn h(w: isize) -> HWND { w as HWND }

pub fn foreground() -> isize { unsafe { GetForegroundWindow() as isize } }
pub fn alive(w: isize) -> bool { w != 0 && unsafe { IsWindow(h(w)) != 0 } }
pub fn pid(w: isize) -> u32 { let mut p = 0; unsafe { GetWindowThreadProcessId(h(w), &mut p) }; p }

fn exe_of(pid: u32) -> Option<String> {
    unsafe {
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if p.is_null() { return None; }
        let mut b = [0u16; 1024];
        let mut n = b.len() as u32;
        let ok = QueryFullProcessImageNameW(p, 0, b.as_mut_ptr(), &mut n);
        CloseHandle(p);
        if ok == 0 { return None; }
        String::from_utf16_lossy(&b[..n as usize]).rsplit('\\').next().map(str::to_owned)
    }
}

/// 目標以系統管理員執行而我們沒有時，Windows 會擋掉送過去的輸入。
pub fn blocked_by_admin(w: isize) -> bool {
    fn elevated(pid: u32) -> Option<bool> {
        unsafe {
            let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if p.is_null() { return None; }
            let mut t = null_mut();
            let ok = OpenProcessToken(p, TOKEN_QUERY, &mut t);
            CloseHandle(p);
            if ok == 0 { return None; }
            let mut e: TOKEN_ELEVATION = zeroed();
            let mut n = 0;
            let ok = GetTokenInformation(t, TokenElevation, &mut e as *mut _ as *mut _, size_of::<TOKEN_ELEVATION>() as u32, &mut n);
            CloseHandle(t);
            (ok != 0).then_some(e.TokenIsElevated != 0)
        }
    }
    let me = elevated(std::process::id()).unwrap_or(false);
    !me && elevated(pid(w)).unwrap_or(true)
}

pub fn list_windows() -> Vec<WinInfo> {
    unsafe extern "system" fn cb(w: HWND, l: LPARAM) -> i32 {
        unsafe {
            let out = &mut *(l as *mut Vec<WinInfo>);
            let mut cloaked = 0u32;
            DwmGetWindowAttribute(w, DWMWA_CLOAKED as _, &mut cloaked as *mut _ as *mut _, 4);
            if IsWindowVisible(w) == 0 || cloaked != 0 { return 1; }
            let mut b = [0u16; 512];
            let n = GetWindowTextW(w, b.as_mut_ptr(), b.len() as i32);
            let p = pid(w as isize);
            if n <= 0 || p == std::process::id() { return 1; }
            let title = String::from_utf16_lossy(&b[..n as usize]);
            if title == "Program Manager" { return 1; }
            if let Some(exe) = exe_of(p) { out.push(WinInfo { hwnd: w as isize, exe, title }); }
            1
        }
    }
    let mut v: Vec<WinInfo> = vec![];
    unsafe { EnumWindows(Some(cb), &mut v as *mut _ as LPARAM) };
    v
}

pub fn find(t: &Target) -> Option<isize> {
    if t.exe.is_empty() { return None; }
    let title = t.title.to_lowercase();
    let m: Vec<_> = list_windows().into_iter()
        .filter(|w| w.exe.to_lowercase() == t.exe.to_lowercase() && w.title.to_lowercase().contains(&title)).collect();
    let fg = foreground();
    m.iter().find(|w| w.hwnd == fg).or(m.first()).map(|w| w.hwnd)
}

/// 內容區的螢幕座標 (左, 上, 寬, 高)；最小化時為 None。
pub fn client(w: isize) -> Option<(i32, i32, i32, i32)> {
    unsafe {
        if IsIconic(h(w)) != 0 { return None; }
        let mut r: RECT = zeroed();
        let mut p = POINT { x: 0, y: 0 };
        if GetClientRect(h(w), &mut r) == 0 || ClientToScreen(h(w), &mut p) == 0 || r.right <= 0 || r.bottom <= 0 { return None; }
        Some((p.x, p.y, r.right, r.bottom))
    }
}
/// 螢幕座標 → 視窗比例，以及該點是否在內容區裡（在外面會夾到邊緣）。
pub fn to_relative(w: isize, x: i32, y: i32) -> Option<(f32, f32, bool)> {
    let (l, t, cw, ch) = client(w)?;
    let (dx, dy) = ((x - l).clamp(0, cw - 1), (y - t).clamp(0, ch - 1));
    Some(((dx as f32 + 0.5) / cw as f32, (dy as f32 + 0.5) / ch as f32, dx == x - l && dy == y - t))
}
pub fn pixel(x: i32, y: i32) -> Option<[u8; 3]> {
    unsafe {
        let dc = GetDC(null_mut());
        let c = GetPixel(dc, x, y);
        ReleaseDC(null_mut(), dc);
        (c != u32::MAX).then_some([c as u8, (c >> 8) as u8, (c >> 16) as u8])
    }
}
pub fn to_screen(w: isize, fx: f32, fy: f32, jx: i32, jy: i32) -> Option<(i32, i32)> {
    let (l, t, cw, ch) = client(w)?;
    Some((l + ((fx * cw as f32) as i32 + jx).clamp(0, cw - 1), t + ((fy * ch as f32) as i32 + jy).clamp(0, ch - 1)))
}
pub fn cursor() -> (i32, i32) { unsafe { let mut p = POINT { x: 0, y: 0 }; GetCursorPos(&mut p); (p.x, p.y) } }

/// 該點最上層是不是目標視窗（避免點到蓋在上面的其他視窗）。
pub fn owns_point(w: isize, x: i32, y: i32) -> bool {
    unsafe {
        let at = WindowFromPoint(POINT { x, y });
        !at.is_null() && (GetAncestor(at, GA_ROOT) == h(w) || GetAncestor(at, GA_ROOTOWNER) == h(w))
    }
}
pub fn activate(w: isize) {
    unsafe { if IsIconic(h(w)) != 0 { ShowWindow(h(w), SW_RESTORE); } SetForegroundWindow(h(w)); }
}

fn send(list: &[INPUT]) -> bool {
    unsafe { SendInput(list.len() as u32, list.as_ptr(), size_of::<INPUT>() as i32) == list.len() as u32 }
}
fn extended(vk: u8) -> bool { matches!(vk, 0x21..=0x28 | 0x2C..=0x2E | 0x5B..=0x5D | 0x6F | 0xA3 | 0xA5) }
fn key_input(vk: u8, up: bool) -> INPUT {
    let mut f = if up { KEYEVENTF_KEYUP } else { 0 };
    if extended(vk) { f |= KEYEVENTF_EXTENDEDKEY; }
    INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk as u16,
        wScan: unsafe { MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC) } as u16, dwFlags: f, time: 0, dwExtraInfo: MARK } } }
}
pub fn send_key(vk: u8, up: bool) -> bool { send(&[key_input(vk, up)]) }

fn mouse_input(x: i32, y: i32, extra: u32, data: i32) -> INPUT {
    let (vx, vy, vw, vh) = unsafe { (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN),
        GetSystemMetrics(SM_CXVIRTUALSCREEN).max(1), GetSystemMetrics(SM_CYVIRTUALSCREEN).max(1)) };
    let n = |p: i32, o: i32, s: i32| (((p - o) as i64 * 65536 + 32768) / s as i64) as i32;
    INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dx: n(x, vx, vw), dy: n(y, vy, vh), mouseData: data as _,
        dwFlags: MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK | extra, time: 0, dwExtraInfo: MARK } } }
}
pub fn send_move(x: i32, y: i32) -> bool { send(&[mouse_input(x, y, 0, 0)]) }
pub fn send_wheel(x: i32, y: i32, notches: i32, horizontal: bool) -> bool {
    send(&[mouse_input(x, y, 0, 0), mouse_input(x, y, if horizontal { MOUSEEVENTF_HWHEEL } else { MOUSEEVENTF_WHEEL }, notches * 120)])
}
/// 移動和按下放在同一次送出，使用者同時動滑鼠也不會點歪。
pub fn send_button(b: Button, up: bool, x: i32, y: i32) -> bool {
    let f = match (b, up) {
        (Button::Left, false) => MOUSEEVENTF_LEFTDOWN, (Button::Left, true) => MOUSEEVENTF_LEFTUP,
        (Button::Right, false) => MOUSEEVENTF_RIGHTDOWN, (Button::Right, true) => MOUSEEVENTF_RIGHTUP,
        (Button::Middle, false) => MOUSEEVENTF_MIDDLEDOWN, (Button::Middle, true) => MOUSEEVENTF_MIDDLEUP,
    };
    send(&[mouse_input(x, y, 0, 0), mouse_input(x, y, f, 0)])
}

/// 背景模式：找出該點最內層的子視窗，訊息要送給它才有用。
pub fn child_at(w: isize, x: i32, y: i32) -> isize {
    unsafe {
        let mut cur = h(w);
        for _ in 0..32 {
            let mut p = POINT { x, y };
            ScreenToClient(cur, &mut p);
            let c = ChildWindowFromPointEx(cur, p, CWP_SKIPINVISIBLE | CWP_SKIPDISABLED | CWP_SKIPTRANSPARENT);
            if c.is_null() || c == cur { break; }
            cur = c;
        }
        cur as isize
    }
}
pub fn post_button(child: isize, b: Button, up: bool, x: i32, y: i32, m: Mods) -> bool {
    unsafe {
        let mut p = POINT { x, y };
        ScreenToClient(h(child), &mut p);
        let l = ((p.y as u16 as u32) << 16 | p.x as u16 as u32) as LPARAM;
        let (msg, held) = match (b, up) {
            (Button::Left, false) => (WM_LBUTTONDOWN, 1), (Button::Left, true) => (WM_LBUTTONUP, 1),
            (Button::Right, false) => (WM_RBUTTONDOWN, 2), (Button::Right, true) => (WM_RBUTTONUP, 2),
            (Button::Middle, false) => (WM_MBUTTONDOWN, 0x10), (Button::Middle, true) => (WM_MBUTTONUP, 0x10),
        };
        let k = if m.shift { 4 } else { 0 } | if m.ctrl { 8 } else { 0 } | if up { 0 } else { held };
        if !up { PostMessageW(h(child), WM_MOUSEMOVE, k & 0xC, l); }
        PostMessageW(h(child), msg, k as WPARAM, l) != 0
    }
}
pub fn post_move(child: isize, b: Button, x: i32, y: i32, m: Mods) -> bool {
    unsafe {
        let mut p = POINT { x, y };
        ScreenToClient(h(child), &mut p);
        let k = match b { Button::Left => 1, Button::Right => 2, Button::Middle => 0x10 } | if m.shift { 4 } else { 0 } | if m.ctrl { 8 } else { 0 };
        PostMessageW(h(child), WM_MOUSEMOVE, k, ((p.y as u16 as u32) << 16 | p.x as u16 as u32) as LPARAM) != 0
    }
}
/// 滾輪訊息用的是螢幕座標。
pub fn post_wheel(child: isize, x: i32, y: i32, notches: i32, horizontal: bool, m: Mods) -> bool {
    let k = if m.shift { 4u32 } else { 0 } | if m.ctrl { 8 } else { 0 } | (((notches * 120) as i16 as u16 as u32) << 16);
    unsafe { PostMessageW(h(child), if horizontal { WM_MOUSEHWHEEL } else { WM_MOUSEWHEEL }, k as WPARAM, ((y as u16 as u32) << 16 | x as u16 as u32) as LPARAM) != 0 }
}
pub fn post_key(w: isize, vk: u8, up: bool) -> bool {
    unsafe {
        let mut g: GUITHREADINFO = zeroed();
        g.cbSize = size_of::<GUITHREADINFO>() as u32;
        let tid = GetWindowThreadProcessId(h(w), null_mut());
        let ok = GetGUIThreadInfo(tid, &mut g) != 0;
        // 同一執行緒可能有別的視窗，只接受屬於目標的焦點控制項。
        let to = if ok && !g.hwndFocus.is_null() && GetAncestor(g.hwndFocus, GA_ROOT) == h(w) { g.hwndFocus } else { h(w) };
        let mut l = 1u32 | (MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC) & 0xFF) << 16;
        if extended(vk) { l |= 1 << 24; }
        if up { l |= 0xC000_0000; }
        PostMessageW(to, if up { WM_KEYUP } else { WM_KEYDOWN }, vk as WPARAM, l as i32 as LPARAM) != 0
    }
}
pub fn dark_titlebar(w: isize) {
    let on = 1i32;
    unsafe { DwmSetWindowAttribute(h(w), DWMWA_USE_IMMERSIVE_DARK_MODE as _, &on as *const _ as *const _, 4) };
}
/// 互斥鎖握到程式結束為止，刻意不關閉。
pub fn first_instance(dir: &std::path::Path) -> bool {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut d = DefaultHasher::new();
    dir.hash(&mut d);
    let n: Vec<u16> = format!("Local\\Yorumacro-{:x}\0", d.finish()).encode_utf16().collect();
    unsafe { !CreateMutexW(null_mut(), 0, n.as_ptr()).is_null() && GetLastError() != ERROR_ALREADY_EXISTS }
}
pub fn alert(t: &str) {
    let w = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    unsafe { MessageBoxW(null_mut(), w(t).as_ptr(), w("YORUMACRO").as_ptr(), MB_ICONERROR) };
}
pub fn by_title(t: &str) -> isize {
    let w: Vec<u16> = t.encode_utf16().chain([0]).collect();
    unsafe { FindWindowW(null_mut(), w.as_ptr()) as isize }
}
/// 要在建立任何視窗前呼叫，否則高 DPI 螢幕上座標會偏掉。
pub fn dpi_aware() {
    unsafe { windows_sys::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(windows_sys::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
}
