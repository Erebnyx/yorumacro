#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod bundle;
mod engine;
mod model;
mod runner;
mod win;

use eframe::egui::{self, Align, Color32, CornerRadius, DragValue, FontData, FontDefinitions, FontFamily, FontId, Frame, Layout,
    Margin, Panel, RichText, ScrollArea, Sense, Shadow, Stroke, StrokeKind, Ui, vec2};
use model::*;
use std::{path::PathBuf, sync::{Arc, atomic::{AtomicBool, Ordering::SeqCst}}, time::{Duration, Instant}};

const TITLE: &str = "YORUMACRO";
const BG: Color32 = Color32::from_rgb(9, 5, 18);
const PANEL: Color32 = Color32::from_rgb(17, 9, 33);
const CARD: Color32 = Color32::from_rgb(27, 14, 52);
const LINE: Color32 = Color32::from_rgb(74, 38, 128);
const TEXT: Color32 = Color32::from_rgb(226, 216, 250);
const DIM: Color32 = Color32::from_rgb(158, 138, 200);
const CYAN: Color32 = Color32::from_rgb(38, 240, 255);
const PINK: Color32 = Color32::from_rgb(255, 56, 178);
const AMBER: Color32 = Color32::from_rgb(255, 196, 64);

fn main() -> eframe::Result {
    win::dpi_aware();
    // 匯出的獨立 exe 尾端帶著腳本，只開精簡的執行視窗。
    match std::env::current_exe().and_then(|p| bundle::read(&p).map(|s| (p, s))) {
        Ok((p, Some(s))) => return runner::start(&p, s),
        Err(e) => { win::alert(&format!("無法開啟：{e}")); return Ok(()); }
        _ => {}
    }
    let dir = scripts_dir();
    // 同一份腳本只允許開一個程式，否則兩邊的鉤子會各觸發一次。
    if !win::first_instance(&dir) { let w = win::by_title(TITLE); if w != 0 { win::activate(w); } return Ok(()); }
    let opt = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_title(TITLE).with_icon(icon()).with_inner_size([1120.0, 760.0]).with_min_inner_size([1040.0, 640.0]),
        ..Default::default()
    };
    eframe::run_native(TITLE, opt, Box::new(|cc| {
        theme(&cc.egui_ctx);
        let ctx = cc.egui_ctx.clone();
        engine::init(move || ctx.request_repaint());
        Ok(Box::new(App::new(dir)))
    }))
}

/// 自繪圖示：深紫底、青色與洋紅的 Y。
fn icon() -> egui::IconData {
    const S: usize = 64;
    let seg = |x: f32, y: f32, a: (f32, f32), b: (f32, f32)| {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let t = (((x - a.0) * dx + (y - a.1) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
        (x - a.0 - t * dx).hypot(y - a.1 - t * dy)
    };
    let mut rgba = Vec::with_capacity(S * S * 4);
    for i in 0..S * S {
        let (x, y) = ((i % S) as f32, (i / S) as f32);
        let arms = seg(x, y, (16.0, 15.0), (32.0, 33.0)).min(seg(x, y, (48.0, 15.0), (32.0, 33.0)));
        let c = if seg(x, y, (32.0, 35.0), (32.0, 50.0)) < 3.5 { PINK } else if arms < 3.5 { CYAN } else { CARD };
        rgba.extend([c.r(), c.g(), c.b(), 255]);
    }
    egui::IconData { rgba, width: S as u32, height: S as u32 }
}
/// 各套件要求隨執行檔附上的授權聲明；匯出的 exe 也帶著同一份。
const NOTICES: &str = concat!(include_str!("../LICENSE"), "\n\n", include_str!("../THIRD-PARTY-LICENSES.txt"));
fn notices(ui: &mut Ui, open: &mut bool) {
    if ui.small_button("授權聲明").clicked() { *open = !*open; }
    egui::Window::new("授權聲明").open(open).default_size([460.0, 220.0]).show(ui.ctx(), |ui| {
        ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, 18.0, NOTICES.lines().count(), |ui, r| {
            for l in NOTICES.lines().skip(r.start).take(r.len()) { ui.add(egui::Label::new(RichText::new(l).size(12.0)).extend()); }
        });
    });
}
fn scripts_dir() -> PathBuf {
    std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| ".".into()).join("Yorumacro").join("scripts")
}
fn theme(ctx: &egui::Context) {
    let mut f = FontDefinitions::default();
    let dir = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
    // 只用電腦上的系統字型，不隨程式散布任何字型檔。
    for name in ["msjh.ttc", "msyh.ttc", "segoeui.ttf", "arial.ttf"] {
        if let Ok(b) = std::fs::read(format!("{dir}\\Fonts\\{name}")) {
            f.font_data.insert(name.into(), Arc::new(FontData::from_owned(b)));
            for fam in [FontFamily::Proportional, FontFamily::Monospace] { f.families.entry(fam).or_default().push(name.into()); }
            break; // 一套就夠，每套約 20 MB
        }
    }
    if f.font_data.is_empty() { win::alert("找不到可用的系統字型"); std::process::exit(1); }
    ctx.set_fonts(f);
    ctx.set_theme(egui::Theme::Dark);
    ctx.style_mut_of(egui::Theme::Dark, |s| {
        let v = &mut s.visuals;
        v.override_text_color = Some(TEXT);
        v.panel_fill = BG;
        v.window_fill = PANEL;
        v.window_stroke = Stroke::new(1.0, PINK);
        v.window_shadow = glow(PINK, 90);
        v.popup_shadow = glow(CYAN, 60);
        v.extreme_bg_color = Color32::from_rgb(6, 3, 13);
        v.faint_bg_color = CARD;
        v.selection.bg_fill = Color32::from_rgb(110, 24, 120);
        v.selection.stroke = Stroke::new(1.0, CYAN);
        v.slider_trailing_fill = true;
        for (w, line) in [(&mut v.widgets.inactive, LINE), (&mut v.widgets.hovered, CYAN), (&mut v.widgets.active, PINK), (&mut v.widgets.open, PINK)] {
            w.bg_fill = CARD;
            w.weak_bg_fill = CARD;
            w.bg_stroke = Stroke::new(1.0, line);
            w.fg_stroke = Stroke::new(1.5, if line == LINE { DIM } else { line });
            w.corner_radius = CornerRadius::same(3);
        }
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, LINE);
        s.spacing.item_spacing = vec2(8.0, 8.0);
        s.spacing.button_padding = vec2(10.0, 5.0);
        s.spacing.interact_size.y = 26.0;
        for f in s.text_styles.values_mut() { if f.size < 14.0 { f.size = 14.0; } }
    });
}
fn glow(c: Color32, a: u8) -> Shadow {
    Shadow { offset: [0, 0], blur: 16, spread: 1, color: Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a) }
}
fn neon(ui: &mut Ui, text: &str, c: Color32, lit: bool, size: f32) -> egui::Response {
    let g = ui.painter().layout_no_wrap(text.into(), FontId::proportional(size), if lit { BG } else { c });
    let (r, resp) = ui.allocate_exact_size(g.size() + vec2(26.0, 14.0), Sense::click());
    let p = ui.painter();
    let on = ui.is_enabled();
    if on && (lit || resp.hovered() || resp.has_focus()) { p.add(glow(c, if lit { 120 } else { 70 }).as_shape(r, 3)); }
    p.rect(r, 3, if lit { c } else { CARD }, Stroke::new(1.5, c), StrokeKind::Inside);
    p.galley(r.center() - g.size() / 2.0, g, c);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}
fn card(accent: Color32) -> Frame {
    Frame::new().fill(PANEL).stroke(Stroke::new(1.0, accent)).corner_radius(4).inner_margin(Margin::same(12))
}
fn head(ui: &mut Ui, t: &str) { ui.label(RichText::new(t).color(CYAN).size(15.0).strong()); }
fn dim(t: impl Into<String>) -> RichText { RichText::new(t).color(DIM).size(13.0) }

/// 以秒顯示的隨機區間。
fn span(ui: &mut Ui, v: &mut Span, floor: u32) {
    let sec = |ui: &mut Ui, ms: &mut u32| {
        let mut s = *ms as f64 / 1000.0;
        if ui.add(DragValue::new(&mut s).speed(0.005).range(floor as f64 / 1000.0..=3600.0).max_decimals(3).suffix(" 秒")).changed() { *ms = (s * 1000.0).round() as u32; true } else { false }
    };
    if sec(ui, &mut v.min) { v.max = v.max.max(v.min); }
    ui.label("到");
    if sec(ui, &mut v.max) { v.min = v.min.min(v.max); }
}
fn mods(ui: &mut Ui, m: &mut Mods) {
    ui.checkbox(&mut m.ctrl, "Ctrl");
    ui.checkbox(&mut m.shift, "Shift");
    ui.checkbox(&mut m.alt, "Alt");
}

fn state_light(ui: &mut Ui) {
    let (txt, c) = match engine::STATE.load(SeqCst) {
        engine::RUNNING => ("執行中", CYAN),
        engine::PAUSED => ("已暫停", AMBER),
        _ if engine::REC.load(SeqCst) != engine::REC_OFF => ("錄製中", PINK),
        _ if engine::ARMED.load(SeqCst) => ("待命中", CYAN),
        _ => ("閒置", DIM),
    };
    let (r, _) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
    ui.painter().add(glow(c, 130).as_shape(r, 6));
    ui.painter().circle_filled(r.center(), 5.0, c);
    ui.label(RichText::new(txt).color(c).size(16.0));
    if engine::running() { ui.label(dim(format!("第 {} 輪，步驟 {}", engine::LOOP_NO.load(SeqCst), engine::STEP_NO.load(SeqCst) + 1))); }
}
fn show_logs(ui: &mut Ui) {
    ScrollArea::vertical().id_salt("log").stick_to_bottom(true).auto_shrink([false, false]).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        for l in engine::logs() {
            let c = if ["錯誤", "警告", "無法", "等不到"].iter().any(|w| l.contains(w)) { AMBER } else { DIM };
            ui.label(RichText::new(l).color(c).size(13.0));
        }
    });
}
/// 執行前景模式時先把目標帶到最前面。
fn launch(s: &Script) {
    engine::set_rec(engine::REC_OFF);
    let t = engine::TARGET.load(SeqCst);
    if t != 0 && s.mode == Mode::Foreground && s.problem().is_none() { win::activate(t); }
    engine::start();
}
fn percent(ui: &mut Ui, label: &str, v: &mut f32) {
    let mut p = *v * 100.0;
    ui.label(label);
    if ui.add(DragValue::new(&mut p).speed(0.1).range(0.0..=100.0).max_decimals(2).suffix(" %")).changed() { *v = p / 100.0; }
}

#[derive(Clone, Copy, PartialEq)]
enum Cap { Trigger, Record, Stop, Step(usize) }

struct Item { path: PathBuf, s: Script }
struct App {
    dir: PathBuf,
    items: Vec<Item>,
    cur: usize,
    sel: Option<usize>,
    pushed: Script,
    dirty: Option<Instant>,
    cap: Option<Cap>,
    ask_delete: bool,
    live_first: bool,
    windows: Vec<win::WinInfo>,
    titled: bool,
    /// 正在重新指定位置的步驟；true = 拖曳終點
    pick: Option<(usize, bool)>,
    undo: Vec<Script>,
    legal: bool,
}

impl App {
    fn new(dir: PathBuf) -> Self {
        if let Err(e) = std::fs::create_dir_all(&dir) { engine::log(format!("錯誤：無法建立腳本資料夾：{e}")); }
        let (ok, bad) = load_all(&dir);
        for b in bad { engine::log(b); }
        let mut items: Vec<Item> = ok.into_iter().map(|(path, s)| Item { path, s }).collect();
        if items.is_empty() { items.push(Item { path: new_path(&dir), s: Script::default() }); }
        let pushed = items[0].s.clone();
        engine::set_script(&pushed);
        engine::log("就緒。先選目標視窗，再記點或加步驟。");
        App { dir, items, cur: 0, sel: None, pushed, dirty: None, cap: None, ask_delete: false, live_first: false, windows: vec![], titled: false, pick: None, undo: vec![], legal: false }
    }
    fn s(&mut self) -> &mut Script { &mut self.items[self.cur].s }
    fn save(&mut self) {
        self.dirty = None;
        let it = &self.items[self.cur];
        if let Err(e) = save(&it.path, &it.s) { engine::log(format!("錯誤：存檔失敗：{e}")); }
    }
    fn halt(&mut self) {
        engine::stop();
        engine::ARMED.store(false, SeqCst);
        engine::set_rec(engine::REC_OFF);
        self.pick = None;
        self.cancel_capture();
    }
    fn cancel_capture(&mut self) { self.cap = None; engine::CAPTURE.store(false, SeqCst); }
    fn switch(&mut self, i: usize) {
        self.drain();
        if self.dirty.is_some() { self.save(); }
        self.halt();
        self.cur = i;
        self.sel = None;
        self.undo.clear();
        self.pushed = self.s().clone();
        engine::set_script(&self.pushed);
    }
    fn drain(&mut self) {
        for (live, st) in engine::take_recorded() {
            if let (false, Some((i, end))) = (live, self.pick) {
                if let Some(old) = self.s().steps.get_mut(i) {
                    if end { (old.x2, old.y2) = (st.x, st.y); } else { (old.x, old.y, old.color) = (st.x, st.y, st.color); }
                    old.path.clear();
                }
                self.pick = None;
                engine::set_rec(engine::REC_OFF);
                continue;
            }
            if self.s().steps.len() >= MAX_STEPS { engine::log("步驟已達上限"); engine::set_rec(engine::REC_OFF); break; }
            if live {
                let first = std::mem::take(&mut self.live_first);
                engine::merge_live(&mut self.s().steps, first, st);
            } else { self.s().steps.push(st); }
            self.sel = Some(self.s().steps.len() - 1);
        }
        if engine::REC.load(SeqCst) != engine::REC_POINT { self.pick = None; }
        if let Some(k) = engine::take_captured() {
            let s = &mut self.items[self.cur].s;
            match self.cap.take() {
                Some(Cap::Trigger) => s.trigger = k,
                Some(Cap::Record) => s.record = k,
                Some(Cap::Stop) => s.stop = Hotkey { vk: k.vk, mods: Mods::default() },
                Some(Cap::Step(i)) => if let Some(st) = s.steps.get_mut(i) { st.vk = k.vk; st.mods = k.mods; },
                None => {}
            }
        }
    }
    fn key_button(&mut self, ui: &mut Ui, which: Cap, label: String) {
        let on = self.cap == Some(which);
        if neon(ui, if on { "請按鍵…" } else { &label }, if on { PINK } else { CYAN }, on, 14.0).clicked() {
            if on { self.cancel_capture(); } else { self.cap = Some(which); engine::CAPTURE.store(true, SeqCst); }
        }
    }

    fn header(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("YORU").color(CYAN).size(26.0).strong());
            ui.label(RichText::new("MACRO").color(PINK).size(26.0).strong());
            ui.add_space(16.0);
            state_light(ui);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if engine::running() {
                    if neon(ui, "停止", PINK, true, 17.0).clicked() { engine::stop(); }
                } else if neon(ui, "立即執行", CYAN, false, 17.0).on_hover_text("不用按啟動鍵，直接開始").clicked() {
                    launch(&self.items[self.cur].s);
                }
                let armed = engine::ARMED.load(SeqCst);
                let k = combo_name(self.s().trigger.mods, &key_name(self.s().trigger.vk));
                if neon(ui, &if armed { format!("待命中：按 {k} 啟動") } else { "開啟待命".into() }, CYAN, armed, 17.0)
                    .on_hover_text("待命時，只有目標視窗在最前面，啟動鍵才會觸發巨集").clicked() {
                    match self.s().problem() {
                        Some(p) if !armed => engine::log(format!("無法待命：{p}")),
                        _ => { engine::set_rec(engine::REC_OFF); engine::ARMED.store(!armed, SeqCst); }
                    }
                }
            });
        });
    }

    fn scripts(&mut self, ui: &mut Ui) {
        head(ui, "腳本");
        let mut go = None;
        ScrollArea::vertical().id_salt("scripts").max_height(ui.available_height() - 154.0).auto_shrink([false, true]).show(ui, |ui| {
            for (i, it) in self.items.iter().enumerate() {
                let on = i == self.cur;
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 46.0), Sense::click());
                let p = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
                if on || resp.hovered() { p.rect(r, 3, CARD, Stroke::new(1.0, if on { PINK } else { LINE }), StrokeKind::Inside); }
                let name = if it.s.name.trim().is_empty() { "（未命名）" } else { &it.s.name };
                p.text(r.left_top() + vec2(10.0, 5.0), egui::Align2::LEFT_TOP, name, FontId::proportional(15.0), if on { TEXT } else { DIM });
                let exe = if it.s.target.exe.is_empty() { "未綁定" } else { &it.s.target.exe };
                p.text(r.left_top() + vec2(10.0, 26.0), egui::Align2::LEFT_TOP, format!("{exe}  {} 步", it.s.steps.len()), FontId::proportional(12.0), DIM);
                if resp.clicked() && !on { go = Some(i); }
            }
        });
        if let Some(i) = go { self.switch(i); }
        ui.horizontal(|ui| {
            if ui.button("新增").clicked() {
                self.items.push(Item { path: new_path(&self.dir), s: Script::default() });
                self.switch(self.items.len() - 1);
                self.save();
            }
            if ui.button("複製").clicked() {
                let mut s = self.s().clone();
                s.name = format!("{} 副本", s.name);
                self.items.push(Item { path: new_path(&self.dir), s });
                self.switch(self.items.len() - 1);
                self.save();
            }
            if ui.button("刪除").clicked() { self.ask_delete = true; }
        });
        if ui.button("匯出獨立 exe").on_hover_text("做成單一檔案，不開主程式也能執行這個腳本").clicked() { self.export(); }
        ui.label(dim(if self.dirty.is_some() { "儲存中…" } else { "已自動儲存" }));
        notices(ui, &mut self.legal);
    }

    fn export(&mut self) {
        static BUSY: AtomicBool = AtomicBool::new(false);
        let s = self.s().clone();
        if let Some(p) = s.problem() { return engine::log(format!("無法匯出：{p}")); }
        if BUSY.swap(true, SeqCst) { return; }
        std::thread::spawn(move || {
            if let Some(out) = bundle::ask_path(&s.name) {
                match std::env::current_exe().and_then(|me| bundle::write(&me, &s, &out)) {
                    Ok(()) => engine::log(format!("已匯出：{}", out.display())),
                    Err(e) => engine::log(format!("錯誤：匯出失敗：{e}")),
                }
            }
            BUSY.store(false, SeqCst);
        });
    }
    fn settings(&mut self, ui: &mut Ui) {
        card(LINE).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label("名稱");
                ui.add(egui::TextEdit::singleline(&mut self.s().name).desired_width(200.0).char_limit(60));
                ui.label("目標");
                let bound = engine::TARGET.load(SeqCst) != 0;
                let label = if self.s().target.exe.is_empty() { "選擇已開啟的視窗".into() } else { self.s().target.exe.clone() };
                let mut pick = None;
                let r = egui::ComboBox::from_id_salt("target").width(230.0).selected_text(label).show_ui(ui, |ui| {
                    for w in &self.windows {
                        let t: String = w.title.chars().take(40).collect();
                        if ui.selectable_label(false, format!("{t}  [{}]", w.exe)).clicked() {
                            // UWP 程式共用同一個外殼，得靠標題分辨。
                            let title = if w.exe.eq_ignore_ascii_case("ApplicationFrameHost.exe") { w.title.clone() } else { String::new() };
                            pick = Some(Target { exe: w.exe.clone(), title });
                        }
                    }
                });
                if r.response.clicked() { self.windows = win::list_windows(); }
                if let Some(t) = pick { self.halt(); self.s().target = t; }
                ui.add(egui::TextEdit::singleline(&mut self.s().target.title).desired_width(130.0).hint_text("標題包含（可空）").char_limit(200));
                let (t, c) = if bound { ("已連上", CYAN) } else { ("等待視窗開啟", AMBER) };
                if !self.s().target.exe.is_empty() { ui.label(RichText::new(t).color(c)); }
            });
            ui.horizontal(|ui| {
                let (a, b, c) = { let s = self.s(); (combo_name(s.trigger.mods, &key_name(s.trigger.vk)), combo_name(s.record.mods, &key_name(s.record.vk)), key_name(s.stop.vk)) };
                ui.label("啟動"); self.key_button(ui, Cap::Trigger, a);
                ui.label("記點"); self.key_button(ui, Cap::Record, b);
                ui.label("緊急停止"); self.key_button(ui, Cap::Stop, c);
                ui.separator();
                ui.label("循環");
                let s = self.s();
                let lo = (s.loops != 0) as u32;
                ui.add_enabled(lo == 1, DragValue::new(&mut s.loops).range(lo..=1_000_000).suffix(" 次"));
                let mut inf = s.loops == 0;
                if ui.checkbox(&mut inf, "無限").changed() { s.loops = if inf { 0 } else { 1 }; }
            });
            ui.horizontal(|ui| {
                let s = self.s();
                ui.label("切走視窗時");
                ui.selectable_value(&mut s.mode, Mode::Background, "繼續執行").on_hover_text("只對目標視窗送出，不搶滑鼠，也不影響你正在用的視窗。部分遊戲不接受，組合鍵也可能無效");
                ui.selectable_value(&mut s.mode, Mode::Foreground, "自動暫停").on_hover_text("使用真實的滑鼠鍵盤，相容性較高。目標不理會「繼續執行」時改用這個");
                if let Some(p) = s.problem() { ui.label(RichText::new(p).color(AMBER).size(13.0)); }
            });
        });
    }

    fn steps(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            head(ui, "步驟");
            ui.add_space(8.0);
            let rec = engine::REC.load(SeqCst);
            let bound = engine::TARGET.load(SeqCst) != 0;
            let key = key_name(self.s().record.vk);
            ui.add_enabled_ui(bound && !engine::running(), |ui| {
                let toggle = |on: u8| { engine::ARMED.store(false, SeqCst); engine::set_rec(if rec == on { engine::REC_OFF } else { on }); };
                if neon(ui, &if rec == engine::REC_POINT && self.pick.is_none() { format!("指到位置按 {key}，點此結束") } else { "記點".into() }, PINK, rec == engine::REC_POINT && self.pick.is_none(), 14.0)
                    .on_hover_text("滑鼠指到目標視窗裡的位置按記點鍵，依序新增點").clicked() { if self.pick.take().is_some() { engine::set_rec(engine::REC_POINT); } else { toggle(engine::REC_POINT); } }
                if neon(ui, if rec == engine::REC_LIVE { "錄製中，點此結束" } else { "完整錄製" }, PINK, rec == engine::REC_LIVE, 14.0)
                    .on_hover_text("錄下你在目標視窗裡的點擊、拖曳、滾輪和按鍵。會以明文存檔，錄製時不要輸入密碼").clicked() { self.live_first = rec != engine::REC_LIVE; toggle(engine::REC_LIVE); }
            });
            ui.separator();
            for (t, k) in [("+ 點擊", Kind::Click), ("+ 拖曳", Kind::Drag), ("+ 滾輪", Kind::Wheel), ("+ 按鍵", Kind::Key), ("+ 等待", Kind::Wait), ("+ 等顏色", Kind::Color)] {
                if ui.button(t).clicked() && self.s().steps.len() < MAX_STEPS {
                    let at = self.sel.map_or(self.s().steps.len(), |i| i + 1);
                    let delay = if k == Kind::Wait { Span { min: 1000, max: 1000 } } else { Step::default().delay };
                    self.s().steps.insert(at, Step { kind: k, delay, hold: if k == Kind::Drag { Span { min: 300, max: 500 } } else { Step::default().hold }, ..Default::default() });
                    self.sel = Some(at);
                    self.cancel_capture();
                }
            }
            if ui.add_enabled(!self.undo.is_empty(), egui::Button::new("復原")).clicked() && let Some(old) = self.undo.pop() {
                self.cancel_capture();
                self.pushed = old.clone();
                *self.s() = old;
                engine::set_script(&self.pushed);
                self.dirty = Some(Instant::now());
            }
        });
        let running = engine::running().then(|| engine::STEP_NO.load(SeqCst) as usize);
        let mut sel = self.sel;
        let steps = &mut self.items[self.cur].s.steps;
        if steps.is_empty() { ui.add_space(20.0); ui.vertical_centered(|ui| ui.label(dim("還沒有步驟。按「記點」或「完整錄製」，也可以手動新增。"))); }
        ScrollArea::vertical().id_salt("steps").auto_shrink([false, false]).show_rows(ui, 34.0, steps.len(), |ui, range| {
            for i in range {
                let st = &mut steps[i];
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::click());
                let (on, live) = (sel == Some(i), running == Some(i));
                let edge = if live { CYAN } else if on { PINK } else { LINE };
                ui.painter().rect(r, 3, if on || live || resp.hovered() { CARD } else { PANEL }, Stroke::new(1.0, edge), StrokeKind::Inside);
                if resp.clicked() { sel = Some(i); }
                let mut row = ui.new_child(egui::UiBuilder::new().id_salt(i).max_rect(r.shrink2(vec2(10.0, 3.0))).layout(Layout::left_to_right(Align::Center)));
                row.checkbox(&mut st.enabled, "");
                let p = ui.painter();
                let c = if st.enabled { TEXT } else { DIM };
                let put = |x: f32, t: String, c: Color32| { p.text(r.left_center() + vec2(x, 0.0), egui::Align2::LEFT_CENTER, t, FontId::proportional(14.0), c); };
                put(44.0, format!("{:02}", i + 1), if live { CYAN } else { PINK });
                put(82.0, match st.kind {
                    Kind::Click => combo_name(st.mods, match st.button { Button::Left => "左鍵點擊", Button::Right => "右鍵點擊", Button::Middle => "中鍵點擊" }),
                    Kind::Drag => combo_name(st.mods, match st.button { Button::Left => "左鍵拖曳", Button::Right => "右鍵拖曳", Button::Middle => "中鍵拖曳" }),
                    Kind::Wheel => combo_name(st.mods, &format!("滾輪{} {} 格", match (st.horizontal, st.wheel > 0) { (false, true) => "向上", (false, false) => "向下", (true, true) => "向右", (true, false) => "向左" }, st.wheel.abs())),
                    Kind::Color => "等待顏色".into(),
                    Kind::Key => format!("按鍵 {}", combo_name(st.mods, &key_name(st.vk))),
                    Kind::Wait => "等待".into(),
                }, c);
                match st.kind {
                    Kind::Click | Kind::Wheel | Kind::Color => put(250.0, format!("{:.1}% , {:.1}%", st.x * 100.0, st.y * 100.0), DIM),
                    Kind::Drag => put(250.0, format!("{:.0}%,{:.0}% → {:.0}%,{:.0}%", st.x * 100.0, st.y * 100.0, st.x2 * 100.0, st.y2 * 100.0), DIM),
                    _ => {}
                }
                if st.kind == Kind::Color { p.rect(egui::Rect::from_center_size(r.left_center() + vec2(400.0, 0.0), vec2(16.0, 16.0)), 2, Color32::from_rgb(st.color[0], st.color[1], st.color[2]), Stroke::new(1.0, DIM), StrokeKind::Outside); }
                if st.repeat > 1 { put(430.0, format!("x {}", st.repeat), AMBER); }
                put(500.0, format!("{:.3} 到 {:.3} 秒", st.delay.min as f32 / 1000.0, st.delay.max as f32 / 1000.0), DIM);
            }
        });
        if sel != self.sel { self.sel = sel; self.cancel_capture(); if self.pick.is_some() { engine::set_rec(engine::REC_OFF); } }
    }

    fn editor(&mut self, ui: &mut Ui) {
        let n = self.s().steps.len();
        let Some(i) = self.sel.filter(|&i| i < n) else { self.sel = None; ui.label(dim("點選一個步驟來編輯")); return };
        ui.horizontal(|ui| {
            head(ui, &format!("步驟 {:02}", i + 1));
            let kind = self.s().steps[i].kind;
            let can = engine::TARGET.load(SeqCst) != 0 && !engine::running();
            for (end, label, show) in [(false, match kind { Kind::Drag => "重取起點", Kind::Color => "重取位置與顏色", _ => "重取位置" }, matches!(kind, Kind::Click | Kind::Drag | Kind::Wheel | Kind::Color)), (true, "重取終點", kind == Kind::Drag)] {
                if !show { continue; }
                let on = self.pick == Some((i, end));
                let key = combo_name(self.s().record.mods, &key_name(self.s().record.vk));
                ui.add_enabled_ui(can, |ui| if neon(ui, &if on { format!("到目標視窗指好按 {key}") } else { label.into() }, PINK, on, 14.0).clicked() {
                    engine::ARMED.store(false, SeqCst);
                    self.pick = (!on).then_some((i, end));
                    engine::set_rec(if on { engine::REC_OFF } else { engine::REC_POINT });
                });
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let mut to = None;
                if ui.button("刪除").clicked() { self.s().steps.remove(i); self.cancel_capture(); self.sel = (n > 1).then(|| i.min(n - 2)); }
                else if ui.button("複製").clicked() && n < MAX_STEPS { let s = self.s().steps[i].clone(); self.s().steps.insert(i + 1, s); to = Some(i + 1); }
                else if ui.add_enabled(i + 1 < n, egui::Button::new("下移")).clicked() { self.s().steps.swap(i, i + 1); to = Some(i + 1); }
                else if ui.add_enabled(i > 0, egui::Button::new("上移")).clicked() { self.s().steps.swap(i, i - 1); to = Some(i - 1); }
                if to.is_some() { self.sel = to; self.cancel_capture(); }
            });
        });
        let Some(st) = self.items[self.cur].s.steps.get(i) else { return };
        let (kind, vk) = (st.kind, st.vk);
        ui.horizontal(|ui| match kind {
            Kind::Click | Kind::Drag => {
                let st = &mut self.items[self.cur].s.steps[i];
                ui.selectable_value(&mut st.button, Button::Left, "左鍵");
                ui.selectable_value(&mut st.button, Button::Right, "右鍵");
                ui.selectable_value(&mut st.button, Button::Middle, "中鍵");
                ui.separator();
                if kind == Kind::Drag && !st.path.is_empty() {
                    ui.label(dim(format!("使用錄到的路徑，{} 個點", st.path.len())));
                    if ui.button("改成直線").clicked() { st.path.clear(); }
                } else {
                    percent(ui, "X", &mut st.x);
                    percent(ui, "Y", &mut st.y);
                    if kind == Kind::Drag { ui.label("拖到"); percent(ui, "X", &mut st.x2); percent(ui, "Y", &mut st.y2); }
                }
                ui.label("隨機偏移");
                ui.add(DragValue::new(&mut st.jitter).range(0..=500).suffix(" 像素"));
            }
            Kind::Wheel => {
                let st = &mut self.items[self.cur].s.steps[i];
                let mut dir = (st.horizontal, st.wheel > 0);
                for (d, l) in [((false, true), "向上"), ((false, false), "向下"), ((true, false), "向左"), ((true, true), "向右")] { ui.selectable_value(&mut dir, d, l); }
                let mut n = st.wheel.abs().max(1);
                ui.add(DragValue::new(&mut n).range(1..=100).suffix(" 格"));
                (st.horizontal, st.wheel) = (dir.0, if dir.1 { n } else { -n });
                ui.separator();
                percent(ui, "X", &mut st.x);
                percent(ui, "Y", &mut st.y);
            }
            Kind::Color => {
                let st = &mut self.items[self.cur].s.steps[i];
                ui.label("顏色");
                ui.color_edit_button_srgb(&mut st.color);
                ui.label("容許誤差");
                ui.add(DragValue::new(&mut st.tolerance).range(0..=255));
                ui.separator();
                percent(ui, "X", &mut st.x);
                percent(ui, "Y", &mut st.y);
                ui.label(dim("該點必須看得到，被蓋住時會一直等"));
            }
            Kind::Key => {
                let name = key_name(vk);
                ui.label("按鍵");
                self.key_button(ui, Cap::Step(i), name);
                ui.label(dim("可直接按組合鍵。目標開著中文輸入法時，字母會被輸入法接走，請先切英文"));
            }
            Kind::Wait => { ui.label(dim("等待時間由下方的間隔決定")); }
        });
        let Some(st) = self.items[self.cur].s.steps.get_mut(i) else { return };
        ui.horizontal(|ui| {
            if st.kind == Kind::Color {
                ui.label("最多等");
                let mut s = st.timeout as f64 / 1000.0;
                if ui.add(DragValue::new(&mut s).speed(0.1).range(0.0..=3600.0).max_decimals(1).suffix(" 秒")).changed() { st.timeout = (s * 1000.0).round() as u32; }
                ui.label(dim("0 = 一直等"));
                ui.label("等不到就");
                ui.selectable_value(&mut st.stop_on_timeout, true, "停止");
                ui.selectable_value(&mut st.stop_on_timeout, false, "繼續下一步");
            } else if st.kind != Kind::Wait {
                mods(ui, &mut st.mods);
                ui.separator();
                ui.label("重複");
                ui.add(DragValue::new(&mut st.repeat).range(1..=100_000).suffix(" 次"));
                if st.kind != Kind::Wheel {
                    ui.label(if st.kind == Kind::Drag { "拖曳時間" } else { "按住" });
                    span(ui, &mut st.hold, 0);
                }
            }
        });
        ui.horizontal(|ui| {
            ui.label(if st.kind == Kind::Wait { "等待時間" } else { "每次之後間隔" });
            span(ui, &mut st.delay, MIN_DELAY_MS);
            ui.label(dim("在區間內隨機取值"));
        });
    }

    fn delete_dialog(&mut self, ctx: &egui::Context) {
        if !self.ask_delete { return; }
        egui::Window::new("刪除腳本").collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, vec2(0.0, 0.0)).show(ctx, |ui| {
            ui.label(format!("要刪除「{}」嗎？檔案會移到 deleted 資料夾。", self.s().name));
            ui.horizontal(|ui| {
                if neon(ui, "刪除", PINK, true, 15.0).clicked() {
                    self.ask_delete = false;
                    self.halt();
                    let it = &self.items[self.cur];
                    if it.path.exists() && let Err(e) = discard(&it.path) { engine::log(format!("錯誤：刪除失敗：{e}")); return; }
                    self.dirty = None;
                    self.items.remove(self.cur);
                    if self.items.is_empty() { self.items.push(Item { path: new_path(&self.dir), s: Script::default() }); }
                    self.cur = self.cur.min(self.items.len() - 1);
                    self.switch(self.cur);
                }
                if neon(ui, "取消", CYAN, false, 15.0).clicked() { self.ask_delete = false; }
            });
        });
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        if !self.titled { let w = win::by_title(TITLE); if w != 0 { win::dark_titlebar(w); self.titled = true; } }
        self.drain();
        if self.items[self.cur].s != self.pushed {
            // 執行中的巨集用的是啟動當下的版本，改動下次生效。
            if self.s().problem().is_some() { engine::ARMED.store(false, SeqCst); }
            // 連續調整合併成一次復原；儲存完成後的下一次改動才另開一筆。
            if self.dirty.is_none() {
                self.undo.push(self.pushed.clone());
                if self.undo.len() > 50 { self.undo.remove(0); }
            }
            self.pushed = self.s().clone();
            engine::set_script(&self.pushed);
            self.dirty = Some(Instant::now());
        }
        if let Some(t) = self.dirty {
            if t.elapsed() > Duration::from_millis(700) { self.save(); } else { ctx.request_repaint_after(Duration::from_millis(750)); }
        }
        if engine::running() { ctx.request_repaint_after(Duration::from_millis(100)); }
    }
    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let r = ui.max_rect();
        ui.painter().rect_filled(r, 0, BG);
        let side = |c| Frame::new().fill(c).inner_margin(Margin::same(14));
        let top = Panel::top("top").frame(side(PANEL)).show_separator_line(false).show(ui, |ui| self.header(ui)).response.rect;
        // 標題列底下的霓虹燈管
        ui.painter().add(glow(PINK, 150).as_shape(egui::Rect::from_min_max(top.left_bottom() - vec2(0.0, 1.0), top.right_bottom() + vec2(0.0, 1.0)), 0));
        ui.painter().hline(top.x_range(), top.bottom(), Stroke::new(2.0, PINK));
        Panel::left("left").exact_size(220.0).resizable(false).frame(side(PANEL)).show(ui, |ui| self.scripts(ui));
        Panel::bottom("log").exact_size(120.0).resizable(false).frame(side(PANEL)).show(ui, |ui| {
            head(ui, "紀錄");
            show_logs(ui);
        });
        egui::CentralPanel::default().frame(side(BG)).show(ui, |ui| {
            self.settings(ui);
            Panel::bottom("editor").exact_size(176.0).resizable(false).show_separator_line(false).frame(card(PINK)).show(ui, |ui| self.editor(ui));
            self.steps(ui);
        });
        self.delete_dialog(&ctx);
    }
    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        self.halt();
        self.drain();
        self.save();
        // 等引擎放開所有按住的鍵再離開。
        for _ in 0..100 { if !engine::running() { break; } std::thread::sleep(Duration::from_millis(10)); }
    }
}
