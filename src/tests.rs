//! 真實桌面測試：會短暫移動滑鼠並搶前景，只對自己開的測試視窗送輸入。
//! cargo test -- --ignored --test-threads=1
use super::*;
use std::{mem::{size_of, zeroed}, thread::sleep};
use windows_sys::Win32::{Graphics::Gdi::UpdateWindow, UI::Input::KeyboardAndMouse::*};

#[derive(Clone, Debug, PartialEq)]
enum Got { Click(i32, i32), Key(u8, bool) }
/// 放開、拖曳移動、滾輪
static MORE: Mutex<Vec<(isize, u32, i32, i32)>> = Mutex::new(vec![]);
static GOT: Mutex<Vec<(isize, Got)>> = Mutex::new(vec![]);

unsafe extern "system" fn wp(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let g = match m {
        WM_LBUTTONDOWN => Some(Got::Click(l as i16 as i32, (l >> 16) as i16 as i32)),
        WM_KEYDOWN => Some(Got::Key(w as u8, unsafe { GetKeyState(0x11) } < 0)),
        _ => None,
    };
    if let Some(g) = g { lock(&GOT).push((h as isize, g)); }
    let (lx, ly) = (l as i16 as i32, (l >> 16) as i16 as i32);
    match m {
        WM_LBUTTONUP => lock(&MORE).push((h as isize, m, lx, ly)),
        WM_MOUSEMOVE if w & 1 != 0 => lock(&MORE).push((h as isize, m, lx, ly)),
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL => lock(&MORE).push((h as isize, m, (w >> 16) as i16 as i32, 0)),
        _ => {}
    }
    if m == WM_CLOSE { unsafe { DestroyWindow(h) }; return 0; }
    unsafe { DefWindowProcW(h, m, w, l) }
}
fn windows() -> (isize, isize) {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || unsafe {
        windows_sys::Win32::UI::Input::Ime::ImmDisableIME(0);
        let class: Vec<u16> = "YoruTest\0".encode_utf16().collect();
        let mut c: WNDCLASSW = zeroed();
        c.lpfnWndProc = Some(wp);
        c.hInstance = GetModuleHandleW(null_mut());
        c.hbrBackground = windows_sys::Win32::Graphics::Gdi::GetStockObject(windows_sys::Win32::Graphics::Gdi::WHITE_BRUSH) as _;
        c.lpszClassName = class.as_ptr();
        RegisterClassW(&c);
        for x in [60, 520] {
            let w = CreateWindowExW(WS_EX_TOPMOST, class.as_ptr(), class.as_ptr(), WS_OVERLAPPEDWINDOW | WS_VISIBLE, x, 80, 420, 320, null_mut(), null_mut(), c.hInstance, null_mut());
            UpdateWindow(w);
            tx.send(w as isize).unwrap();
        }
        let mut m: MSG = zeroed();
        while GetMessageW(&mut m, null_mut(), 0, 0) > 0 { TranslateMessage(&m); DispatchMessageW(&m); }
    });
    (rx.recv().unwrap(), rx.recv().unwrap())
}
fn ms(n: u64) { sleep(Duration::from_millis(n)) }
fn until(what: &str, f: impl Fn() -> bool) {
    let t = Instant::now();
    while !f() { assert!(t.elapsed() < Duration::from_secs(4), "逾時：{what}；{:?}", logs()); ms(10); }
}
/// 模擬真人輸入（沒有 MARK），只在自己的視窗位於前景時才送。
fn human(w: isize, vk: u8, up: bool) {
    assert_eq!(win::foreground(), w, "測試視窗不在前景，不送按鍵");
    let i = INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk as u16, wScan: 0, dwFlags: if up { KEYEVENTF_KEYUP } else { 0 }, time: 0, dwExtraInfo: 0 } } };
    assert_eq!(unsafe { SendInput(1, &i, size_of::<INPUT>() as i32) }, 1);
}
fn tap(w: isize, vk: u8) { human(w, vk, false); ms(30); human(w, vk, true); ms(60); }
fn focus(w: isize) {
    let (x, y) = win::to_screen(w, 0.9, 0.9, 0, 0).unwrap();
    until("測試視窗可點", || win::owns_point(w, x, y));
    win::send_button(Button::Left, false, x, y);
    win::send_button(Button::Left, true, x, y);
    until("取得前景", || win::foreground() == w);
    ms(80);
    lock(&GOT).clear();
    lock(&MORE).clear();
}
fn got(w: isize) -> Vec<Got> { lock(&GOT).iter().filter(|g| g.0 == w).map(|g| g.1.clone()).collect() }
fn state(s: u8) -> impl Fn() -> bool { move || STATE.load(SeqCst) == s }
fn near(g: &Got, w: isize, fx: f32, fy: f32) -> bool {
    let (_, _, cw, ch) = win::client(w).unwrap();
    matches!(g, Got::Click(x, y) if (*x - (fx * cw as f32) as i32).abs() <= 1 && (*y - (fy * ch as f32) as i32).abs() <= 1)
}

#[test]
fn random_stays_in_range() {
    let mut r = Rng::new();
    let v: Vec<u32> = (0..20_000).map(|_| r.span(Span { min: 10, max: 100 })).collect();
    assert_eq!((v.iter().min(), v.iter().max()), (Some(&10), Some(&100)));
    assert!((0..5000).all(|_| r.offset(3).abs() <= 3));
    assert_eq!(r.offset(0), 0);
}

#[test]
fn live_recording_pairs_events() {
    let t = Instant::now();
    let at = |n| t + Duration::from_millis(n);
    let mut l = Live::default();
    let rel = |x: i32, y: i32| Some((x as f32 / 100.0, y as f32 / 100.0, true));
    let mut out = vec![];
    for e in [Ev::Key { vk: 0xA2, up: false, at: at(0) }, Ev::Key { vk: b'C', up: false, at: at(10) }, Ev::Key { vk: b'C', up: false, at: at(30) },
        Ev::Key { vk: b'C', up: true, at: at(50) }, Ev::Key { vk: 0xA2, up: true, at: at(60) },
        Ev::Mouse { b: Button::Right, up: false, x: 25, y: 50, at: at(250) }, Ev::Mouse { b: Button::Right, up: true, x: 25, y: 50, at: at(280) }] {
        if let Some(s) = l.feed(e, rel) { let first = out.is_empty(); merge_live(&mut out, first, s); }
    }
    // 拖曳：帶路徑；滾輪：連續三格合併，觸控板的小量要累積
    for e in [Ev::Mouse { b: Button::Left, up: false, x: 10, y: 10, at: at(500) }, Ev::Move { x: 40, y: 80, at: at(550) }, Ev::Mouse { b: Button::Left, up: true, x: 90, y: 10, at: at(600) },
        Ev::Wheel { delta: -120, horizontal: false, x: 5, y: 5, at: at(700) }, Ev::Wheel { delta: -60, horizontal: false, x: 5, y: 5, at: at(720) }, Ev::Wheel { delta: -60, horizontal: false, x: 5, y: 5, at: at(740) },
        Ev::Wheel { delta: -120, horizontal: false, x: 5, y: 5, at: at(800) }, Ev::Key { vk: b'Z', up: false, at: at(1800) }, Ev::Key { vk: b'Z', up: true, at: at(1810) }] {
        if let Some(s) = l.feed(e, rel) { merge_live(&mut out, false, s); }
    }
    let d = &out[2];
    assert!(d.kind == Kind::Drag && d.x2 == 0.9 && d.hold.min == 100 && d.path.len() == 1 && (d.path[0][2] - 0.5).abs() < 0.01);
    assert!((along(d, 0.25).0 - 0.25).abs() < 0.01 && (along(d, 0.5).1 - 0.8).abs() < 0.01 && (along(d, 1.0).0 - 0.9).abs() < 1e-5 && (along(d, 1.0).1 - 0.1).abs() < 1e-5);
    assert!(out[3].kind == Kind::Wheel && (out[3].wheel, out[3].repeat, out[3].delay.min, out[3].delay.max) == (-1, 3, 40, 60), "{:?}", out[3]);
    assert!(out[4].kind == Kind::Wait && out[4].delay.min == 1000 && out[5].vk == b'Z');
    out.truncate(2);
    assert_eq!(out.len(), 2);
    assert!(out[0].vk == b'C' && out[0].mods.ctrl && out[0].hold.min == 40 && out[0].delay.min == 200);
    assert!(out[1].button == Button::Right && out[1].x == 0.25 && !out[1].mods.ctrl && out[1].hold.min == 30);
}

#[test]
#[ignore = "會操作真實桌面"]
fn desktop() {
    win::dpi_aware();
    init(|| {});
    let (a, b) = windows();
    ms(300);
    let click = Step { x: 0.25, y: 0.5, jitter: 0, hold: Span { min: 10, max: 10 }, delay: Span { min: 10, max: 20 }, ..Default::default() };
    let key = Step { kind: Kind::Key, vk: b'K', ..click.clone() };
    let mut s = Script { mode: Mode::Foreground, steps: vec![click.clone(), Step { mods: Mods { ctrl: true, ..Default::default() }, repeat: 3, ..key.clone() }], ..Default::default() };
    s.target.exe = "yoru-test-never-matches.exe".into();
    let load = |s: &Script| { until("引擎閒置", state(IDLE)); set_script(s); TARGET.store(a, SeqCst); };
    // watch_target 只綁定過它自己找到的視窗；這裡手動指定，關閉偵測另外測。

    // 1. N 觸發：被攔下、點擊位置正確、組合鍵與連點正確
    load(&s);
    ARMED.store(true, SeqCst);
    focus(a);
    tap(a, b'N');
    until("執行完成", || state(IDLE)() && got(a).len() >= 5);
    let g = got(a);
    assert!(near(&g[0], a, 0.25, 0.5), "{g:?}");
    assert_eq!(g.iter().filter(|k| **k == Got::Key(b'K', true)).count(), 3, "{g:?}");
    assert!(!g.iter().any(|k| matches!(k, Got::Key(b'N', _))), "N 應被攔下 {g:?}");
    assert!(unsafe { GetAsyncKeyState(0x11) } >= 0, "Ctrl 沒放開");
    println!("1 ok");

    // 2. 其他視窗在前景時 N 是普通的 N
    focus(b);
    tap(b, b'N');
    ms(150);
    assert_eq!(got(b), vec![Got::Key(b'N', false)]);
    assert!(state(IDLE)());
    println!("2 ok");

    // 3. 移動並縮放視窗後仍點對位置
    unsafe { SetWindowPos(a as HWND, null_mut(), 90, 420, 360, 260, SWP_NOZORDER) };
    ms(150);
    load(&s);
    focus(a);
    tap(a, b'N');
    until("縮放後執行", || state(IDLE)() && got(a).len() >= 5);
    assert!(near(&got(a)[0], a, 0.25, 0.5), "{:?}", got(a));
    println!("3 ok");

    // 4. 失焦暫停、其他視窗收不到、回來繼續、F12 立即停止
    s.loops = 0;
    s.steps = vec![Step { mods: Mods { ctrl: true, ..Default::default() }, ..key.clone() }];
    load(&s);
    focus(a);
    tap(a, b'N');
    until("開始", || got(a).len() > 3);
    focus(b);
    until("暫停", state(PAUSED));
    lock(&GOT).clear();
    ms(400);
    assert!(got(b).is_empty(), "按鍵漏到別的視窗 {:?}", got(b));
    focus(a);
    until("繼續", || state(RUNNING)() && got(a).len() > 3);
    let t = Instant::now();
    human(a, 0x7B, false);
    until("緊急停止", state(IDLE));
    let took = t.elapsed();
    human(a, 0x7B, true);
    assert!(took < Duration::from_millis(200), "{took:?}");
    assert!(unsafe { GetAsyncKeyState(0x11) } >= 0 && unsafe { GetAsyncKeyState(b'K' as i32) } >= 0);
    println!("4 ok，停止耗時 {took:?}");

    // 5. 再按一次 N 也能停
    load(&s);
    focus(a);
    tap(a, b'N');
    until("開始", || got(a).len() > 2);
    tap(a, b'N');
    until("N 停止", state(IDLE));
    println!("5 ok");

    // 6. 點擊位置被別的視窗蓋住時不點
    s.loops = 1;
    s.steps = vec![click.clone()];
    load(&s);
    focus(a);
    let (x, y) = win::to_screen(a, 0.25, 0.5, 0, 0).unwrap();
    unsafe { SetWindowPos(b as HWND, HWND_TOPMOST, x - 100, y - 60, 160, 120, SWP_NOACTIVATE) };
    ms(150);
    assert!(!win::owns_point(a, x, y));
    lock(&GOT).clear();
    start();
    until("被蓋住而暫停", state(PAUSED));
    ms(300);
    assert!(got(b).is_empty() && got(a).is_empty());
    unsafe { SetWindowPos(b as HWND, HWND_TOPMOST, 520, 80, 420, 320, SWP_NOACTIVATE) };
    until("移開後完成", || state(IDLE)() && got(a).len() == 1);
    println!("6 ok");

    // 7. 背景模式：不搶滑鼠、不影響前景視窗
    s.mode = Mode::Background;
    s.steps = vec![click.clone(), Step { repeat: 4, ..key.clone() }];
    load(&s);
    focus(b);
    let before = win::cursor();
    start();
    until("背景完成", || state(IDLE)() && got(a).len() == 5);
    assert!(near(&got(a)[0], a, 0.25, 0.5));
    assert!(got(b).is_empty() && win::foreground() == b);
    let after = win::cursor();
    assert!((before.0 - after.0).abs() < 3 && (before.1 - after.1).abs() < 3, "滑鼠被移動（或測試時有人動滑鼠）{before:?} {after:?}");
    println!("7 ok");

    // 10. 切走後持續執行：a 一直收到、b 完全沒有；在 b 按 N 是普通的 N，按 F12 能停
    s.loops = 0;
    s.steps = vec![click.clone(), key.clone()];
    load(&s);
    focus(a);
    tap(a, b'N');
    until("背景開始", || got(a).len() > 3);
    focus(b);
    let before = win::cursor();
    ms(500);
    assert!(state(RUNNING)() && got(a).len() > 5, "切走後停了 {:?}", logs());
    assert!(got(b).is_empty(), "漏到別的視窗 {:?}", got(b));
    let after = win::cursor();
    assert!((before.0 - after.0).abs() < 3 && (before.1 - after.1).abs() < 3, "滑鼠被移動 {before:?} {after:?}");
    tap(b, b'N');
    assert!(state(RUNNING)() && got(b) == vec![Got::Key(b'N', false)]);
    tap(b, 0x7B);
    until("在別的視窗緊急停止", state(IDLE));
    println!("10 ok");

    // 11. 拖曳與滾輪，兩種模式都要對
    s.loops = 1;
    let d = Step { kind: Kind::Drag, x: 0.2, y: 0.3, x2: 0.7, y2: 0.6, hold: Span { min: 200, max: 200 }, ..click.clone() };
    s.steps = vec![d, Step { kind: Kind::Wheel, wheel: -2, repeat: 3, ..click.clone() }, Step { kind: Kind::Wheel, wheel: 1, horizontal: true, ..click.clone() }];
    for (mode, front) in [(Mode::Background, b), (Mode::Foreground, a)] {
        s.mode = mode;
        load(&s);
        focus(front);
        start();
        until("拖曳滾輪完成", || state(IDLE)() && lock(&MORE).iter().filter(|m| m.1 == WM_MOUSEWHEEL || m.1 == WM_MOUSEHWHEEL).count() == 4);
        let m = lock(&MORE).clone();
        assert!(m.iter().all(|m| m.0 == a), "{mode:?} {m:?}");
        assert_eq!(m.iter().filter(|m| m.1 == WM_MOUSEWHEEL).map(|m| m.2).collect::<Vec<_>>(), [-240; 3]);
        assert_eq!(m.iter().filter(|m| m.1 == WM_MOUSEHWHEEL).map(|m| m.2).collect::<Vec<_>>(), [120]);
        assert!(m.iter().filter(|m| m.1 == WM_MOUSEMOVE).count() > 5, "{mode:?} 拖曳中途沒有移動");
        let up = m.iter().find(|m| m.1 == WM_LBUTTONUP).unwrap();
        assert!(near(&got(a)[0], a, 0.2, 0.3) && near(&Got::Click(up.2, up.3), a, 0.7, 0.6), "{mode:?} {up:?}");
    }
    println!("11 ok");

    // 12. 等待顏色：已符合立即過、逾時停止、中途變色後繼續
    let red = Step { kind: Kind::Color, x: 0.5, y: 0.5, color: [255, 0, 0], timeout: 300, ..click.clone() };
    s.steps = vec![Step { color: [255, 255, 255], ..red.clone() }, key.clone()];
    load(&s);
    focus(a);
    start();
    until("白色符合", || state(IDLE)() && got(a).len() == 1);
    s.steps = vec![red.clone(), key.clone()];
    load(&s);
    focus(a);
    start();
    until("逾時", state(IDLE));
    assert!(got(a).is_empty());
    s.steps[0].timeout = 0;
    load(&s);
    start();
    ms(400);
    assert!(state(RUNNING)() && got(a).is_empty());
    unsafe {
        use windows_sys::Win32::Graphics::Gdi::*;
        let dc = GetDC(a as HWND);
        FillRect(dc, &RECT { left: 0, top: 0, right: 2000, bottom: 2000 }, CreateSolidBrush(0x0000FF));
        ReleaseDC(a as HWND, dc);
    }
    until("變紅後繼續", || state(IDLE)() && got(a).len() == 1);
    println!("12 ok");

    // 8. P 記點與完整錄製
    ARMED.store(false, SeqCst);
    focus(a);
    let _ = take_recorded();
    set_rec(REC_POINT);
    let (x, y) = win::to_screen(a, 0.3, 0.6, 0, 0).unwrap();
    win::send_move(x, y);
    ms(50);
    tap(a, b'P');
    let r = take_recorded();
    assert!(r.len() == 1 && (r[0].1.x - 0.3).abs() < 0.01 && (r[0].1.y - 0.6).abs() < 0.01, "{r:?}");
    assert!(got(a).is_empty(), "P 應被攔下");
    set_rec(REC_LIVE);
    ms(100);
    tap(a, b'Q');
    human(a, 0x10, false);
    tap(a, b'W');
    human(a, 0x10, true);
    ms(100);
    set_rec(REC_OFF);
    tap(a, b'P');
    let r = take_recorded();
    assert!(r.len() == 2 && r[0].1.vk == b'Q' && r[1].1.vk == b'W' && r[1].1.mods.shift, "{r:?}");
    assert_eq!(got(a).last(), Some(&Got::Key(b'P', false)), "沒在錄製時 P 應是普通的 P");
    println!("8 ok");

    // 9. 目標關閉就停止
    s.mode = Mode::Foreground;
    s.loops = 0;
    s.steps = vec![key];
    load(&s);
    focus(a);
    start();
    until("開始", || got(a).len() > 2);
    unsafe { PostMessageW(a as HWND, WM_CLOSE, 0, 0) };
    until("關閉後停止", state(IDLE));
    println!("9 ok");
}
