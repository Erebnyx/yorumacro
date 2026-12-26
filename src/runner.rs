//! 匯出的獨立 exe：只有狀態、啟停和紀錄。
use crate::*;

pub fn start(exe: &std::path::Path, s: Script) -> eframe::Result {
    let title = format!("{TITLE} - {}", s.name);
    if !win::first_instance(exe) { let w = win::by_title(&title); if w != 0 { win::activate(w); } return Ok(()); }
    let opt = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_title(&title).with_icon(icon()).with_inner_size([480.0, 330.0]).with_min_inner_size([420.0, 280.0]),
        ..Default::default()
    };
    eframe::run_native(&title.clone(), opt, Box::new(|cc| {
        theme(&cc.egui_ctx);
        let ctx = cc.egui_ctx.clone();
        engine::init(move || ctx.request_repaint());
        engine::set_script(&s);
        match s.problem() { Some(p) => engine::log(format!("無法待命：{p}")), None => engine::ARMED.store(true, SeqCst) }
        Ok(Box::new(Runner { s, title, titled: false, legal: false }))
    }))
}

struct Runner { s: Script, title: String, titled: bool, legal: bool }
impl eframe::App for Runner {
    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        if !self.titled { let w = win::by_title(&self.title); if w != 0 { win::dark_titlebar(w); self.titled = true; } }
        if engine::running() { ctx.request_repaint_after(Duration::from_millis(100)); }
    }
    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        ui.painter().rect_filled(ui.max_rect(), 0, BG);
        egui::CentralPanel::default().frame(Frame::new().fill(BG).inner_margin(Margin::same(16))).show(ui, |ui| {
            ui.add(egui::Label::new(RichText::new(&self.s.name).color(PINK).size(24.0).strong()).truncate());
            ui.horizontal(|ui| {
                state_light(ui);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if engine::running() { if neon(ui, "停止", PINK, true, 17.0).clicked() { engine::stop(); } }
                    else if neon(ui, "立即執行", CYAN, false, 17.0).clicked() { launch(&self.s); }
                });
            });
            let on = engine::TARGET.load(SeqCst) != 0;
            ui.horizontal(|ui| {
                ui.label(dim(format!("目標 {}", self.s.target.exe)));
                notices(ui, &mut self.legal);
                ui.label(RichText::new(if on { "已連上" } else { "等待視窗開啟" }).color(if on { CYAN } else { AMBER }).size(13.0));
            });
            ui.label(dim(format!("在目標視窗按 {} 啟動或停止，{} 緊急停止", combo_name(self.s.trigger.mods, &key_name(self.s.trigger.vk)), key_name(self.s.stop.vk))));
            card(LINE).show(ui, show_logs);
        });
    }
    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        engine::stop();
        for _ in 0..100 { if !engine::running() { break; } std::thread::sleep(Duration::from_millis(10)); }
    }
}
