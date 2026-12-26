//! 共用狀態、鍵鼠鉤子、執行引擎。
use crate::{model::*, win};
use std::{
    collections::{HashMap, VecDeque},
    ptr::null_mut,
    sync::{Mutex, MutexGuard, OnceLock, atomic::{AtomicBool, AtomicIsize, AtomicU8, AtomicU32, Ordering::SeqCst}, mpsc},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*, System::{LibraryLoader::GetModuleHandleW, SystemInformation::GetLocalTime, Threading::GetCurrentThreadId},
    UI::{Input::KeyboardAndMouse::GetAsyncKeyState, WindowsAndMessaging::*},
};

pub const IDLE: u8 = 0;
pub const RUNNING: u8 = 1;
pub const PAUSED: u8 = 2;
pub const REC_OFF: u8 = 0;
pub const REC_POINT: u8 = 1;
pub const REC_LIVE: u8 = 2;

pub static TARGET: AtomicIsize = AtomicIsize::new(0);
pub static ARMED: AtomicBool = AtomicBool::new(false);
pub static STATE: AtomicU8 = AtomicU8::new(IDLE);
pub static STOP: AtomicBool = AtomicBool::new(false);
pub static REC: AtomicU8 = AtomicU8::new(REC_OFF);
pub static CAPTURE: AtomicBool = AtomicBool::new(false);
pub static LOOP_NO: AtomicU32 = AtomicU32::new(0);
pub static STEP_NO: AtomicU32 = AtomicU32::new(0);
/// 啟動 / 記點 / 停止熱鍵，壓成整數供鉤子無鎖讀取。
static KEYS: [AtomicU32; 3] = [const { AtomicU32::new(0) }; 3];
static HOOK_TID: AtomicU32 = AtomicU32::new(0);
static SCRIPT: Mutex<Option<Script>> = Mutex::new(None);
static LOG: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());
/// (是否來自完整錄製, 步驟)
pub static RECORDED: Mutex<Vec<(bool, Step)>> = Mutex::new(Vec::new());
pub static CAPTURED: Mutex<Option<Hotkey>> = Mutex::new(None);
static TX: OnceLock<mpsc::Sender<Ev>> = OnceLock::new();
static WAKE: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();

enum Ev {
    Toggle,
    LiveStart,
    Point(i32, i32),
    Key { vk: u8, up: bool, at: Instant },
    Mouse { b: Button, up: bool, x: i32, y: i32, at: Instant },
    Move { x: i32, y: i32, at: Instant },
    Wheel { delta: i32, horizontal: bool, x: i32, y: i32, at: Instant },
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> { m.lock().unwrap_or_else(|e| e.into_inner()) }
pub fn take_recorded() -> Vec<(bool, Step)> { std::mem::take(&mut *lock(&RECORDED)) }
pub fn take_captured() -> Option<Hotkey> { lock(&CAPTURED).take() }
fn wake() { if let Some(f) = WAKE.get() { f() } }
pub fn log(s: impl AsRef<str>) {
    let t = unsafe { let mut t = std::mem::zeroed(); GetLocalTime(&mut t); t };
    let mut l = lock(&LOG);
    if l.len() >= 300 { l.pop_front(); }
    l.push_back(format!("{:02}:{:02}:{:02}  {}", t.wHour, t.wMinute, t.wSecond, s.as_ref()));
    drop(l);
    wake();
}
pub fn logs() -> Vec<String> { lock(&LOG).iter().cloned().collect() }

pub fn set_script(s: &Script) {
    let pack = |k: Hotkey| k.vk as u32 | (k.mods.ctrl as u32) << 8 | (k.mods.shift as u32) << 9 | (k.mods.alt as u32) << 10;
    for (i, k) in [s.trigger, s.record, s.stop].into_iter().enumerate() { KEYS[i].store(pack(k), SeqCst); }
    let mut g = lock(&SCRIPT);
    if g.as_ref().is_none_or(|o| o.target != s.target) { TARGET.store(0, SeqCst); }
    *g = Some(s.clone());
}
pub fn set_rec(mode: u8) {
    if mode == REC_LIVE { emit(Ev::LiveStart); }
    REC.store(mode, SeqCst);
    // 滑鼠鉤子只在完整錄製時掛上，平常不影響滑鼠。
    unsafe { PostThreadMessageW(HOOK_TID.load(SeqCst), WM_APP, (mode == REC_LIVE) as usize, 0) };
    wake();
}
pub fn running() -> bool { STATE.load(SeqCst) != IDLE }
pub fn stop() { STOP.store(true, SeqCst); }

// ---------- 鉤子 ----------
// 回呼必須很快返回，只做比對，其餘丟給控制執行緒。

fn held(vk: i32) -> bool { unsafe { GetAsyncKeyState(vk) < 0 } }
fn mods_now() -> Mods { Mods { ctrl: held(0x11), shift: held(0x10), alt: held(0x12) } }
fn is_mod(vk: u8) -> bool { matches!(vk, 0x10..=0x12 | 0xA0..=0xA5 | 0x5B | 0x5C) }
fn matches_key(packed: u32, vk: u8) -> bool {
    let m = mods_now();
    packed == vk as u32 | (m.ctrl as u32) << 8 | (m.shift as u32) << 9 | (m.alt as u32) << 10
}
fn emit(e: Ev) { if let Some(t) = TX.get() { let _ = t.send(e); } }
fn on_target() -> bool { let t = TARGET.load(SeqCst); t != 0 && win::foreground() == t }

/// 回傳 true 表示攔下這個按鍵。
fn on_key(vk: u8, up: bool, time: u32) -> bool {
    // 每個鍵上次被攔下的時間；0 = 沒攔。
    static EATEN: [AtomicU32; 256] = [const { AtomicU32::new(0) }; 256];
    let eaten = &EATEN[vk as usize];
    let was = eaten.load(SeqCst);
    if up {
        if CAPTURE.load(SeqCst) && is_mod(vk) && win::pid(win::foreground()) == std::process::id() {
            let vk = match vk { 0xA0 | 0xA1 => 0x10, 0xA2 | 0xA3 => 0x11, 0xA4 | 0xA5 => 0x12, v => v };
            finish_capture(Hotkey { vk, mods: Mods::default() });
        }
        if was != 0 { eaten.store(0, SeqCst); return true; }
        if REC.load(SeqCst) == REC_LIVE { emit(Ev::Key { vk, up, at: Instant::now() }); }
        return false;
    }
    let eat = || { eaten.store(time.max(1), SeqCst); true };
    // 按住不放的自動重複；太久以前的紀錄視為漏掉放開事件。
    if was != 0 {
        if time.wrapping_sub(was) < 1200 { return eat(); }
        eaten.store(0, SeqCst);
    }
    if CAPTURE.load(SeqCst) && !is_mod(vk) && win::pid(win::foreground()) == std::process::id() {
        finish_capture(Hotkey { vk, mods: mods_now() });
        return eat();
    }
    let rec = REC.load(SeqCst);
    let key = |i: usize| KEYS[i].load(SeqCst);
    // 緊急停止：任何視窗都有效，且忽略修飾鍵（巨集可能正按著 Ctrl）。
    if vk == key(2) as u8 && (running() || rec != REC_OFF) {
        stop();
        set_rec(REC_OFF);
        return eat();
    }
    if !on_target() { return false; }
    if rec == REC_POINT && matches_key(key(1), vk) {
        let (x, y) = win::cursor();
        emit(Ev::Point(x, y));
        return eat();
    }
    if rec == REC_LIVE { emit(Ev::Key { vk, up, at: Instant::now() }); return false; }
    if rec == REC_OFF && ARMED.load(SeqCst) && (matches_key(key(0), vk) || running() && vk == key(0) as u8) {
        if running() { stop() } else { emit(Ev::Toggle) }
        return eat();
    }
    false
}
fn finish_capture(k: Hotkey) {
    CAPTURE.store(false, SeqCst);
    *lock(&CAPTURED) = Some(k);
    wake();
}

unsafe extern "system" fn kb_proc(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let k = unsafe { &*(l as *const KBDLLHOOKSTRUCT) };
        if k.dwExtraInfo != win::MARK && k.vkCode < 256
            && on_key(k.vkCode as u8, matches!(w as u32, WM_KEYUP | WM_SYSKEYUP), k.time) { return 1; }
    }
    unsafe { CallNextHookEx(null_mut(), code, w, l) }
}
unsafe extern "system" fn mouse_proc(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && REC.load(SeqCst) == REC_LIVE {
        let m = unsafe { &*(l as *const MSLLHOOKSTRUCT) };
        let e = match w as u32 {
            WM_LBUTTONDOWN => Some((Button::Left, false)), WM_LBUTTONUP => Some((Button::Left, true)),
            WM_RBUTTONDOWN => Some((Button::Right, false)), WM_RBUTTONUP => Some((Button::Right, true)),
            WM_MBUTTONDOWN => Some((Button::Middle, false)), WM_MBUTTONUP => Some((Button::Middle, true)),
            _ => None,
        };
        // 只有按住按鈕時才記錄移動，並限制取樣頻率。
        static HELD: AtomicBool = AtomicBool::new(false);
        static LAST: AtomicU32 = AtomicU32::new(0);
        let own = m.dwExtraInfo == win::MARK;
        let (x, y, at) = (m.pt.x, m.pt.y, Instant::now());
        if let Some((_, up)) = e { HELD.store(!up, SeqCst); }
        match w as u32 {
            WM_MOUSEMOVE if !own && HELD.load(SeqCst) && m.time.wrapping_sub(LAST.load(SeqCst)) >= 8 => {
                LAST.store(m.time, SeqCst);
                emit(Ev::Move { x, y, at });
            }
            k @ (WM_MOUSEWHEEL | WM_MOUSEHWHEEL) if !own && on_target() =>
                emit(Ev::Wheel { delta: (m.mouseData >> 16) as i16 as i32, horizontal: k == WM_MOUSEHWHEEL, x, y, at }),
            _ => {}
        }
        if let Some((b, up)) = e && m.dwExtraInfo != win::MARK && (up || on_target()) {
            emit(Ev::Mouse { b, up, x: m.pt.x, y: m.pt.y, at: Instant::now() });
        }
    }
    unsafe { CallNextHookEx(null_mut(), code, w, l) }
}

pub fn init(on_change: impl Fn() + Send + Sync + 'static) {
    let _ = WAKE.set(Box::new(on_change));
    let (tx, rx) = mpsc::channel();
    if TX.set(tx).is_err() { return; }
    let (ready_tx, ready) = mpsc::channel();
    std::thread::spawn(move || unsafe {
        let module = GetModuleHandleW(null_mut());
        let mut msg: MSG = std::mem::zeroed();
        PeekMessageW(&mut msg, null_mut(), 0, 0, PM_NOREMOVE);
        HOOK_TID.store(GetCurrentThreadId(), SeqCst);
        if SetWindowsHookExW(WH_KEYBOARD_LL, Some(kb_proc), module, 0).is_null() { log("錯誤：鍵盤鉤子掛載失敗，熱鍵無法使用"); }
        let _ = ready_tx.send(());
        let mut mouse: HHOOK = null_mut();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            if msg.message == WM_APP {
                if msg.wParam == 1 && mouse.is_null() {
                    mouse = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), module, 0);
                    if mouse.is_null() { log("錯誤：滑鼠鉤子掛載失敗"); }
                } else if msg.wParam == 0 && !mouse.is_null() {
                    UnhookWindowsHookEx(mouse);
                    mouse = null_mut();
                }
            }
        }
    });
    let _ = ready.recv_timeout(Duration::from_secs(3));
    std::thread::spawn(move || controller(rx));
    std::thread::spawn(watch_target);
}

/// 目標關閉就解除綁定，重開後自動綁回。
fn watch_target() {
    let mut bound_pid = 0;
    let mut last = 0;
    loop {
        let cur = TARGET.load(SeqCst);
        if cur != 0 && cur == last && (!win::alive(cur) || win::pid(cur) != bound_pid) {
            let _ = TARGET.compare_exchange(cur, 0, SeqCst, SeqCst);
            log("目標視窗已關閉");
        }
        if TARGET.load(SeqCst) == 0 {
            let want = lock(&SCRIPT).as_ref().map(|s| s.target.clone()).unwrap_or_default();
            if let Some(w) = win::find(&want) {
                // 搜尋期間使用者可能換了目標，拿著鎖再確認一次。
                let g = lock(&SCRIPT);
                if g.as_ref().is_some_and(|s| s.target == want) {
                    bound_pid = win::pid(w);
                    last = w;
                    TARGET.store(w, SeqCst);
                    drop(g);
                    log(format!("已綁定目標：{}", want.exe));
                    if win::blocked_by_admin(w) { log("警告：目標可能以系統管理員執行，本程式也要以系統管理員開啟才能操作它"); }
                }
            }
        }
        std::thread::sleep(Duration::from_millis(700));
    }
}

fn controller(rx: mpsc::Receiver<Ev>) {
    let mut live = Live::default();
    while let Ok(e) = rx.recv() {
        match e {
            Ev::Toggle => start(),
            Ev::LiveStart => live = Live::default(),
            Ev::Point(x, y) => match win::to_relative(TARGET.load(SeqCst), x, y) {
                Some((fx, fy, true)) => {
                    let color = win::pixel(x, y).unwrap_or([255; 3]);
                    lock(&RECORDED).push((false, Step { x: fx, y: fy, color, ..Default::default() }));
                    log(format!("記下一個點：{:.1}% , {:.1}%", fx * 100.0, fy * 100.0));
                }
                _ => log("滑鼠不在目標視窗的內容區，沒有記點"),
            },
            e => { if let Some(s) = live.feed(e, |x, y| win::to_relative(TARGET.load(SeqCst), x, y)) { lock(&RECORDED).push((true, s)); wake(); } }
        }
    }
}

/// 把按下 / 放開配對成步驟；間隔寫進步驟的前置等待。
#[derive(Default)]
struct Live { keys: HashMap<u8, (Instant, Mods)>, mouse: Option<Press>, mods: Mods, last_end: Option<Instant>, acc: (i32, bool) }
struct Press { b: Button, x: f32, y: f32, px: (i32, i32), at: Instant, mods: Mods, path: Vec<(Instant, f32, f32)>, moved: bool }
impl Press { fn far(&self, x: i32, y: i32) -> bool { (x - self.px.0).abs() > 4 || (y - self.px.1).abs() > 4 } }
impl Live {
    fn feed(&mut self, e: Ev, rel: impl Fn(i32, i32) -> Option<(f32, f32, bool)>) -> Option<Step> {
        let ms = |a: Instant, b: Instant| b.saturating_duration_since(a).as_millis().min(600_000) as u32;
        let (mut step, from, to) = match e {
            Ev::Key { vk, up, .. } if is_mod(vk) => {
                match vk { 0x10 | 0xA0 | 0xA1 => self.mods.shift = !up, 0x11 | 0xA2 | 0xA3 => self.mods.ctrl = !up, 0x12 | 0xA4 | 0xA5 => self.mods.alt = !up, _ => {} }
                return None;
            }
            Ev::Key { vk, up: false, at } => { self.keys.entry(vk).or_insert((at, self.mods)); return None; }
            Ev::Key { vk, at, .. } => {
                let (t, mods) = self.keys.remove(&vk)?;
                (Step { kind: Kind::Key, vk, mods, ..Default::default() }, t, at)
            }
            Ev::Mouse { b, up: false, x, y, at } => {
                let (fx, fy, true) = rel(x, y)? else { return None };
                self.mouse = Some(Press { b, x: fx, y: fy, px: (x, y), at, mods: self.mods, path: vec![], moved: false });
                return None;
            }
            Ev::Move { x, y, at } => {
                let p = self.mouse.as_mut()?;
                let (fx, fy, _) = rel(x, y)?;
                p.moved |= p.far(x, y);
                if p.path.len() < 20_000 { p.path.push((at, fx, fy)); }
                return None;
            }
            Ev::Mouse { b, x, y, at, .. } => {
                let p = self.mouse.take()?;
                if p.b != b { return None; }
                let mut s = Step { x: p.x, y: p.y, button: b, mods: p.mods, jitter: 0, ..Default::default() };
                if p.moved || p.far(x, y) {
                    let (x2, y2, _) = rel(x, y)?;
                    let total = at.saturating_duration_since(p.at).as_secs_f32().max(0.001);
                    let skip = p.path.len().div_ceil(MAX_PATH_POINTS).max(1);
                    s.path = p.path.iter().step_by(skip).map(|(t, x, y)| [*x, *y, (t.saturating_duration_since(p.at).as_secs_f32() / total).min(1.0)]).collect();
                    (s.kind, s.x2, s.y2) = (Kind::Drag, x2, y2);
                }
                (s, p.at, at)
            }
            Ev::Wheel { delta, horizontal, x, y, at } => {
                let (fx, fy, true) = rel(x, y)? else { return None };
                // 觸控板會送出不滿一格的量，累積滿一格才算。
                if self.acc.1 != horizontal || self.acc.0.signum() * delta.signum() < 0 { self.acc.0 = 0; }
                self.acc = (self.acc.0 + delta, horizontal);
                let wheel = self.acc.0 / 120;
                if wheel == 0 { return None; }
                self.acc.0 %= 120;
                (Step { kind: Kind::Wheel, x: fx, y: fy, wheel, horizontal, mods: self.mods, jitter: 0, ..Default::default() }, at, at)
            }
            _ => return None,
        };
        let hold = ms(from, to);
        step.hold = Span { min: hold, max: hold };
        // 先暫存「距離上一步多久」，由 merge_live 移到上一步的 delay。
        let gap = self.last_end.map_or(0, |l| ms(l, from));
        step.delay = Span { min: gap, max: gap };
        self.last_end = Some(to);
        Some(step)
    }
}
/// 錄製得到的 delay 是「這一步之前」的間隔，引擎用的是「之後」，在這裡往前挪。
pub fn merge_live(steps: &mut Vec<Step>, first: bool, mut s: Step) {
    let gap = s.delay.min.max(MIN_DELAY_MS);
    if let Some(p) = steps.last_mut() && !first {
        // 連續滾動合併成一步，不然滾一下就是幾十步。
        if p.kind == Kind::Wheel && s.kind == Kind::Wheel && gap < 300 && p.enabled && (p.wheel, p.horizontal, p.mods) == (s.wheel, s.horizontal, s.mods)
            && (p.x - s.x).abs() < 0.01 && (p.y - s.y).abs() < 0.01 {
            p.delay = if p.repeat == 1 { Span { min: gap, max: gap } } else { Span { min: p.delay.min.min(gap), max: p.delay.max.max(gap) } };
            p.repeat += 1;
            return;
        }
        if p.repeat == 1 { p.delay = Span { min: gap, max: gap }; }
        else if gap > p.delay.max { steps.push(Step { kind: Kind::Wait, delay: Span { min: gap, max: gap }, ..Default::default() }); }
    }
    s.delay = Span { min: 100, max: 100 };
    steps.push(s);
}

/// 拖曳進度 t (0..1) 對應的位置。
fn along(st: &Step, t: f32) -> (f32, f32) {
    let mut a = [st.x, st.y, 0.0];
    for b in st.path.iter().copied().chain([[st.x2, st.y2, 1.0]]) {
        if t <= b[2] {
            let k = if b[2] > a[2] { (t - a[2]) / (b[2] - a[2]) } else { 1.0 };
            return (a[0] + (b[0] - a[0]) * k, a[1] + (b[1] - a[1]) * k);
        }
        a = b;
    }
    (st.x2, st.y2)
}

// ---------- 引擎 ----------
pub fn start() {
    let Some(s) = lock(&SCRIPT).clone() else { return };
    if let Some(p) = s.problem() { return log(format!("無法啟動：{p}")); }
    if TARGET.load(SeqCst) == 0 { return log("無法啟動：找不到目標視窗，請先開啟它"); }
    if STATE.compare_exchange(IDLE, RUNNING, SeqCst, SeqCst).is_err() { return; }
    STOP.store(false, SeqCst);
    std::thread::spawn(move || {
        struct Reset;
        impl Drop for Reset { fn drop(&mut self) { STATE.store(IDLE, SeqCst); wake(); } }
        let _r = Reset;
        log(format!("開始執行「{}」", s.name));
        log(match run(&s, TARGET.load(SeqCst)) { Ok(()) => "執行完成".to_string(), Err(e) => format!("已停止：{e}") });
    });
}

struct Rng(u64);
impl Rng {
    fn new() -> Self { use std::hash::{BuildHasher, Hasher}; Rng(std::collections::hash_map::RandomState::new().build_hasher().finish() | 1) }
    fn next(&mut self) -> u64 { self.0 ^= self.0 << 13; self.0 ^= self.0 >> 7; self.0 ^= self.0 << 17; self.0 }
    fn span(&mut self, s: Span) -> u32 { s.min + (self.next() % (s.max.saturating_sub(s.min) as u64 + 1)) as u32 }
    fn offset(&mut self, j: u32) -> i32 { (self.next() % (2 * j as u64 + 1)) as i32 - j as i32 }
}

type Res<T = ()> = Result<T, String>;
const SENDFAIL: &str = "Windows 拒絕了輸入（目標可能以系統管理員執行）";

struct Run<'a> { w: isize, bg: bool, rng: Rng, down: Vec<u8>, btn: Option<(Button, i32, i32, isize, Mods)>, s: &'a Script }
impl Drop for Run<'_> { fn drop(&mut self) { self.release(); } }

impl Run<'_> {
    /// 任何離開路徑（停止、暫停、出錯、panic）都會放開所有按住的鍵。
    fn release(&mut self) {
        if let Some((b, x, y, c, m)) = self.btn.take() {
            if self.bg { win::post_button(c, b, true, x, y, m); } else {
                // 已失去焦點就原地放開，不再搶滑鼠。
                let (x, y) = if self.ready() { (x, y) } else { win::cursor() };
                win::send_button(b, true, x, y);
            }
        }
        while let Some(vk) = self.down.pop() { if self.bg { win::post_key(self.w, vk, true); } else { win::send_key(vk, true); } }
    }
    fn ready(&self) -> bool { win::client(self.w).is_some() && (self.bg || win::foreground() == self.w) }
    fn check(&self) -> Res {
        if STOP.load(SeqCst) { return Err("使用者停止".into()); }
        if !win::alive(self.w) || TARGET.load(SeqCst) != self.w { return Err("目標視窗已關閉或已更換".into()); }
        Ok(())
    }
    fn nap(&self, ms: u32) -> Res {
        let end = Instant::now() + Duration::from_millis(ms as u64);
        loop {
            self.check()?;
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() { return Ok(()); }
            std::thread::sleep(left.min(Duration::from_millis(10)));
        }
    }
    /// 按住期間失去焦點就提早放開。
    fn hold(&self, ms: u32) -> Res {
        let end = Instant::now() + Duration::from_millis(ms as u64);
        while Instant::now() < end && self.ready() { self.nap((end - Instant::now()).as_millis().min(10) as u32)?; }
        self.check()
    }
    fn pause_until(&self, why: &str, ok: impl Fn(&Self) -> bool) -> Res {
        if ok(self) { return Ok(()); }
        STATE.store(PAUSED, SeqCst);
        log(format!("暫停：{why}"));
        while !ok(self) { self.nap(100)?; }
        self.nap(150)?;
        STATE.store(RUNNING, SeqCst);
        log("繼續執行");
        Ok(())
    }
    fn press(&mut self, vk: u8) -> Res {
        let ok = if self.bg { win::post_key(self.w, vk, false) } else { win::send_key(vk, false) };
        if !ok { return Err(SENDFAIL.into()); }
        self.down.push(vk);
        Ok(())
    }
    fn press_mods(&mut self, m: Mods) -> Res {
        for (on, vk) in [(m.ctrl, 0x11), (m.shift, 0x10), (m.alt, 0x12)] { if on { self.press(vk)?; } }
        if m != Mods::default() { self.nap(8)?; }
        Ok(())
    }
    fn drag(&mut self, st: &Step, total: u32, jx: i32, jy: i32) -> Res {
        let t0 = Instant::now();
        loop {
            let t = if total == 0 { 1.0 } else { (t0.elapsed().as_secs_f32() * 1000.0 / total as f32).min(1.0) };
            // 失去焦點就在原地放開，不把拖曳帶到別的視窗。
            if !self.ready() { return self.check(); }
            let (fx, fy) = along(st, t);
            if let Some((x, y)) = win::to_screen(self.w, fx, fy, jx, jy) && let Some(b) = self.btn.as_mut() {
                (b.1, b.2) = (x, y);
                let ok = if self.bg { win::post_move(b.3, b.0, x, y, b.4) } else { win::send_move(x, y) };
                if !ok { return Err(SENDFAIL.into()); }
            }
            self.nap(8)?;
            if t >= 1.0 { return Ok(()); }
        }
    }
    fn act(&mut self, st: &Step) -> Res {
        self.pause_until(if self.bg { "目標視窗已最小化" } else { "目標視窗不在前景或已最小化" }, Self::ready)?;
        let hold = self.rng.span(st.hold);
        match st.kind {
            Kind::Wait => {}
            Kind::Key => {
                self.press_mods(st.mods)?;
                if self.ready() { self.press(st.vk)?; self.hold(hold)?; }
            }
            Kind::Click | Kind::Drag | Kind::Wheel => {
                let (jx, jy) = (self.rng.offset(st.jitter), self.rng.offset(st.jitter));
                if !self.bg {
                    self.pause_until("操作位置被其他視窗蓋住，或目標不在前景", |r| r.ready()
                        && win::to_screen(r.w, st.x, st.y, jx, jy).is_some_and(|(x, y)| win::owns_point(r.w, x, y)))?;
                }
                let Some((x, y)) = win::to_screen(self.w, st.x, st.y, jx, jy) else { return Ok(()) };
                let child = if self.bg { win::child_at(self.w, x, y) } else {
                    if !win::send_move(x, y) { return Err(SENDFAIL.into()); }
                    self.press_mods(st.mods)?;
                    self.nap(8)?;
                    if !self.ready() || !win::owns_point(self.w, x, y) { self.release(); return Ok(()); }
                    0
                };
                let ok = match (st.kind == Kind::Wheel, self.bg) {
                    (true, true) => win::post_wheel(child, x, y, st.wheel, st.horizontal, st.mods),
                    (true, false) => win::send_wheel(x, y, st.wheel, st.horizontal),
                    (false, true) => win::post_button(child, st.button, false, x, y, st.mods),
                    (false, false) => win::send_button(st.button, false, x, y),
                };
                if !ok { return Err(SENDFAIL.into()); }
                if st.kind != Kind::Wheel { self.btn = Some((st.button, x, y, child, st.mods)); }
                match st.kind {
                    Kind::Click => self.hold(hold)?,
                    Kind::Drag => self.drag(st, hold, jx, jy)?,
                    _ => {}
                }
            }
            Kind::Color => {
                let t = Instant::now();
                loop {
                    self.check()?;
                    if let Some((x, y)) = win::to_screen(self.w, st.x, st.y, 0, 0) && win::owns_point(self.w, x, y)
                        && let Some(c) = win::pixel(x, y) && c.iter().zip(st.color).all(|(a, b)| a.abs_diff(b) <= st.tolerance) { break; }
                    if st.timeout > 0 && t.elapsed() >= Duration::from_millis(st.timeout as u64) {
                        if st.stop_on_timeout { return Err("等不到指定的顏色".into()); }
                        log("等不到指定的顏色，繼續下一步");
                        break;
                    }
                    self.nap(50)?;
                }
            }
        }
        self.release();
        Ok(())
    }
}

pub fn run(s: &Script, w: isize) -> Res {
    let mut r = Run { w, bg: s.mode == Mode::Background, rng: Rng::new(), down: vec![], btn: None, s };
    let mut n = 0u32;
    while s.loops == 0 || n < s.loops {
        n = n.saturating_add(1);
        LOOP_NO.store(n, SeqCst);
        for (i, st) in r.s.steps.iter().enumerate().filter(|(_, st)| st.enabled) {
            STEP_NO.store(i as u32, SeqCst);
            for _ in 0..st.repeat {
                r.act(st)?;
                let d = r.rng.span(st.delay);
                r.nap(d)?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
