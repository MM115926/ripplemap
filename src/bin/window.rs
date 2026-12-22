// No console window behind it
#![windows_subsystem = "windows"]

use eframe::egui;
use ripplemap::panel::Panel;

struct Window(Panel);

impl eframe::App for Window {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        let frame = egui::Frame::new().fill(egui::Color32::from_rgb(0x10, 0x12, 0x18)).inner_margin(12);
        egui::CentralPanel::default().frame(frame).show(ctx, |ui| self.0.ui(ui));
    }
}

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (roots, notes, file) = match ripplemap::asked(&args) {
        Ok(asked) => (asked.roots, asked.notes, asked.words.first().cloned()),
        Err(_) => (vec![".".into()], Vec::new(), None),
    };
    let name = roots.first().and_then(|r| r.file_name()).map_or("project".into(), |n| n.to_string_lossy().into_owned());
    let viewport = egui::ViewportBuilder::default().with_inner_size([1200.0, 820.0]).with_title(format!("{name} — ripplemap"));
    eframe::run_native("ripplemap", eframe::NativeOptions { viewport, ..Default::default() }, Box::new(move |cc| {
        cc.egui_ctx.set_visuals(egui::Visuals::dark());
        let mut panel = Panel::new(roots, notes);
        panel.show(file.as_deref());
        Ok(Box::new(Window(panel)))
    }))
}
