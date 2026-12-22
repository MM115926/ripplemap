//! The drawing as an egui widget. It looks at the disk on its own thread and moves with what changes,
//! so any egui program can show a live map: make a `Panel` and call `ui`.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, Sense, Stroke, Vec2};

use crate::live::Live;
use crate::map::{Join, Map, Notes};
use crate::view::{Node, View};

const LOOK: Duration = Duration::from_millis(600);
const GLOW: Duration = Duration::from_secs(6);

#[derive(Clone, Copy)]
pub struct Colors {
    pub back: Color32,
    pub card: Color32,
    pub line: Color32,
    pub text: Color32,
    pub dim: Color32,
    pub accent: Color32,
}

impl Default for Colors {
    fn default() -> Self {
        Colors { back: Color32::from_rgb(0x0b, 0x0c, 0x10), card: Color32::from_rgb(0x1a, 0x1d, 0x26),
                 line: Color32::from_rgb(0x34, 0x3a, 0x48), text: Color32::from_rgb(0xe8, 0xea, 0xf0),
                 dim: Color32::from_rgb(0x8d, 0x94, 0xa5), accent: Color32::from_rgb(0xe5, 0xb0, 0x5c) }
    }
}

/// What the thread that looks at the disk leaves for the drawing.
#[derive(Default)]
struct Found {
    map: Option<Arc<Map>>,
    version: u64,
    error: String,
    changed: Vec<(String, Instant)>,
    /// What the user answered about the compiler, for the thread to write down
    choice: Option<bool>,
}

pub struct Panel {
    pub colors: Colors,
    roots: Vec<PathBuf>,
    notes: Notes,
    found: Arc<Mutex<Found>>,
    /// Lowered when the panel goes away or looks at other folders; raised each time it is drawn
    alive: Arc<AtomicBool>,
    seen: Arc<Mutex<Instant>>,
    started: bool,
    map: Option<Arc<Map>>,
    version: u64,
    focus: Option<String>,
    view: Option<View>,
    /// The drawing of the whole project, to come back to it as it was
    whole: Option<View>,
    camera: Option<(f32, Vec2)>,
    /// Where the user has dragged each file, in the drawing of the whole project or around one
    placed: HashMap<(Option<String>, String), Pos2>,
    held: Option<String>,
    search: String,
    details: String,
}

impl Panel {
    pub fn new(roots: Vec<PathBuf>, notes: Notes) -> Panel {
        Panel { colors: Colors::default(), roots, notes, found: Arc::default(), alive: Arc::new(AtomicBool::new(true)),
                seen: Arc::new(Mutex::new(Instant::now())), started: false, map: None, version: 0, focus: None, view: None,
                whole: None, camera: None, placed: HashMap::new(), held: None, search: String::new(), details: String::new() }
    }

    pub fn roots(&self) -> &[PathBuf] {
        &self.roots
    }

    pub fn map(&self) -> Option<&Arc<Map>> {
        self.map.as_ref()
    }

    /// The file in the middle, if there is one.
    pub fn focus(&self) -> Option<&str> {
        self.focus.as_deref()
    }

    pub fn show(&mut self, file: Option<&str>) {
        self.focus = file.map(str::to_owned);
        self.view = None;
        self.camera = None;
        self.search.clear();
    }

    /// Looks at the disk while the panel is on screen.
    fn start(&mut self, ctx: &egui::Context) {
        self.started = true;
        let (roots, notes, found) = (self.roots.clone(), self.notes.clone(), self.found.clone());
        let (alive, seen, ctx) = (self.alive.clone(), self.seen.clone(), ctx.clone());
        std::thread::spawn(move || {
            let mut live = Live::of(&roots, notes, true);
            while alive.load(Ordering::Relaxed) {
                if seen.lock().unwrap().elapsed() < LOOK * 4 {
                    let choice = found.lock().unwrap().choice.take();
                    if let Some(Err(error)) = choice.map(|on| live.check(on)) {
                        found.lock().unwrap().error = error;
                    }
                    match live.refresh() {
                        Ok(true) => {
                            live.changed.retain(|_, at| at.elapsed() < GLOW);
                            let mut found = found.lock().unwrap();
                            found.map = Some(live.map());
                            found.version += 1;
                            found.error.clear();
                            found.changed = live.changed.iter().map(|(p, at)| (p.clone(), *at)).collect();
                            ctx.request_repaint();
                        }
                        Ok(false) => {}
                        Err(error) => {
                            found.lock().unwrap().error = error;
                            ctx.request_repaint();
                        }
                    }
                }
                std::thread::sleep(LOOK);
            }
        });
    }

    /// Leaves each file where the user dragged it.
    fn keep(&self, mut view: View) -> View {
        if !self.placed.is_empty() {
            for node in &mut view.nodes {
                if let Some(at) = self.placed.get(&(self.focus.clone(), node.path.clone())) {
                    (node.x, node.y) = (at.x, at.y);
                }
            }
        }
        view
    }

    fn make(&mut self) {
        let Some(map) = self.map.clone() else { return };
        let file = self.focus.as_deref().and_then(|f| map.find(f).ok());
        if file.is_none() {
            self.focus = None; // it was deleted or renamed
        }
        match file {
            Some(file) => {
                self.details = map.card(file);
                self.view = Some(self.keep(map.around(file)));
            }
            None => {
                self.details = map.summary("");
                self.view = Some(self.keep(map.whole(self.whole.as_ref())));
                self.whole = Some(self.keep(map.whole(self.view.as_ref())));
            }
        }
    }

    pub fn ui(&mut self, ui: &mut egui::Ui) {
        *self.seen.lock().unwrap() = Instant::now();
        // The thread stops looking soon after the last drawing, so there has to be a next one
        ui.ctx().request_repaint_after(LOOK * 2);
        if !self.started {
            self.start(ui.ctx());
        }
        let (error, changed) = {
            let found = self.found.lock().unwrap();
            if found.version != self.version {
                self.version = found.version;
                self.map = found.map.clone();
                self.view = None;
            }
            (found.error.clone(), found.changed.clone())
        };
        if self.view.is_none() {
            self.make();
        }
        let colors = self.colors;
        self.bar(ui);
        if !error.is_empty() {
            ui.colored_label(colors.accent, error);
        }
        self.compiler(ui);
        let height = (ui.available_height() * 0.3).clamp(90.0, 260.0);
        egui::TopBottomPanel::bottom(ui.id().with("details")).resizable(true).default_height(height).height_range(60.0..=600.0)
            .frame(egui::Frame::new().inner_margin(egui::Margin { left: 2, right: 2, top: 10, bottom: 2 }))
            .show_inside(ui, |ui| {
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    ui.add(egui::Label::new(egui::RichText::new(&self.details).monospace().size(11.5).color(colors.dim)).wrap());
                });
            });
        egui::CentralPanel::default().frame(egui::Frame::NONE).show_inside(ui, |ui| self.canvas(ui, &changed));
    }

    /// Asks once per project whether its compiler checks the links, and says how that goes.
    fn compiler(&mut self, ui: &mut egui::Ui) {
        let Some(state) = self.map.as_ref().map(|m| m.compiler.clone()) else { return };
        let colors = self.colors;
        let small = |text: &str| egui::RichText::new(text).size(11.5).color(colors.dim);
        let mut choice = None;
        if !state.offer.is_empty() {
            egui::Frame::new().fill(colors.card).stroke(Stroke::new(1.0, colors.line)).corner_radius(10.0).inner_margin(10.0).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(egui::RichText::new(format!("Check the links with a compiler too ({})?", state.offer.join(", "))).color(colors.text));
                ui.add(egui::Label::new(small("It proves them, and runs again by itself only when the code changes. It runs this project's build \
                    files, so turn it on only if you trust the project.")).wrap());
                ui.horizontal(|ui| {
                    if ui.button("Turn on").clicked() {
                        choice = Some(true);
                    }
                    if ui.button("No").clicked() {
                        choice = Some(false);
                    }
                });
            });
            ui.add_space(6.0);
        } else if state.on || self.map.as_ref().is_some_and(|m| m.files.iter().any(|f| f.code)) {
            ui.horizontal(|ui| {
                let mut on = state.on;
                if ui.checkbox(&mut on, small("Compiler check")).on_hover_text("Runs this project's build files when its code changes").changed() {
                    choice = Some(on);
                }
                if state.running {
                    ui.add(egui::Spinner::new().size(11.0));
                }
                ui.add(egui::Label::new(small(&state.note)).truncate()).on_hover_text(&state.note);
            });
            ui.add_space(6.0);
        }
        if choice.is_some() {
            self.found.lock().unwrap().choice = choice;
        }
    }

    fn bar(&mut self, ui: &mut egui::Ui) {
        let mut go: Option<Option<String>> = None;
        ui.horizontal(|ui| {
            if ui.add_enabled(self.focus.is_some(), egui::Button::new("Whole project")).clicked() {
                go = Some(None);
            }
            if ui.button("Fit").on_hover_text("Show it all").clicked() {
                self.camera = None;
            }
            let field = ui.add(egui::TextEdit::singleline(&mut self.search).hint_text("Find a file or a function")
                .desired_width((ui.available_width() - 120.0).max(80.0)));
            let popup = field.id.with("found");
            if let Some(map) = self.map.clone() {
                ui.label(egui::RichText::new(format!("{} files", map.files.len())).size(11.5).color(self.colors.dim));
                if !self.search.trim().is_empty() {
                    let found = map.matches(&self.search);
                    if field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        go = found.first().map(|f| Some(map.files[f.0].path.clone()));
                    }
                    egui::Area::new(popup).order(egui::Order::Foreground).fixed_pos(field.rect.left_bottom() + Vec2::new(0.0, 4.0))
                        .show(ui.ctx(), |ui| {
                            egui::Frame::popup(ui.style()).show(ui, |ui| {
                                ui.set_width(field.rect.width().max(260.0));
                                for (file, def) in found.iter().take(10) {
                                    let path = &map.files[*file].path;
                                    let label = def.as_ref().map_or(path.clone(), |(name, line, _)| format!("{name}   {path}:{line}"));
                                    if ui.add(egui::Button::new(label).frame(false).truncate()).clicked() {
                                        go = Some(Some(path.clone()));
                                    }
                                }
                                if found.is_empty() {
                                    ui.label("Nothing is called like that");
                                }
                            });
                        });
                }
            }
        });
        if let Some(file) = go {
            self.show(file.as_deref());
            self.make();
        }
        ui.add_space(6.0);
    }

    fn canvas(&mut self, ui: &mut egui::Ui, changed: &[(String, Instant)]) {
        let colors = self.colors;
        let (area, response) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        ui.painter().rect(area, 10.0, colors.back, Stroke::new(1.0, colors.line), egui::StrokeKind::Inside);
        let Some(view) = self.view.as_ref().filter(|v| !v.nodes.is_empty()) else {
            let note = if self.map.is_none() { "Reading the project…" } else { "Nothing to draw here" };
            ui.painter().text(area.center(), Align2::CENTER_CENTER, note, FontId::proportional(13.0), colors.dim);
            return;
        };
        let focused = view.focus.is_some();
        let mut all = Rect::NOTHING;
        for node in &view.nodes {
            all = all.union(boxed(node, focused));
        }
        let all = all.expand(30.0);
        let (mut zoom, mut offset) = self.camera.unwrap_or_else(|| {
            let zoom = (area.width() / all.width()).min(area.height() / all.height()).min(1.3);
            (zoom, area.size() / 2.0 - all.center().to_vec2() * zoom)
        });
        if response.drag_started() {
            let start = ui.input(|i| i.pointer.press_origin()).map(|p| Pos2::ZERO + (p - area.min - offset) / zoom);
            self.held = start.and_then(|p| view.nodes.iter().find(|n| boxed(n, focused).expand(3.0 / zoom).contains(p))).map(|n| n.path.clone());
        }
        if response.dragged() {
            if self.held.is_none() {
                offset += response.drag_delta();
            }
            self.camera = Some((zoom, offset));
        }
        if let (Some(path), true) = (&self.held, response.dragged()) {
            if let Some(node) = self.view.as_mut().and_then(|v| v.nodes.iter_mut().find(|n| n.path == *path)) {
                node.x += response.drag_delta().x / zoom;
                node.y += response.drag_delta().y / zoom;
                self.placed.insert((self.focus.clone(), path.clone()), Pos2::new(node.x, node.y));
            }
        }
        if response.drag_stopped() {
            self.held = None;
        }
        let Some(view) = &self.view else { return };
        if let Some(pointer) = response.hover_pos() {
            let (scroll, pinch) = ui.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta()));
            let wanted = (zoom * pinch * (scroll / 400.0).exp()).clamp(0.05, 4.0);
            if scroll != 0.0 || pinch != 1.0 {
                let at = pointer - area.min;
                offset = at - (at - offset) * (wanted / zoom);
                zoom = wanted;
                self.camera = Some((zoom, offset));
            }
        }
        let place = |p: Pos2| area.min + offset + p.to_vec2() * zoom;
        let rects: Vec<Rect> = view.nodes.iter().map(|n| {
            let b = boxed(n, focused);
            Rect::from_min_max(place(b.min), place(b.max))
        }).collect();
        let pointer = response.interact_pointer_pos().or(response.hover_pos());
        let under = pointer.and_then(|p| rects.iter().position(|r| r.expand(3.0).contains(p)));
        let near: Vec<bool> = match under.filter(|_| !focused) {
            Some(u) => {
                let mut near = vec![false; view.nodes.len()];
                near[u] = true;
                for line in &view.lines {
                    if line.from == u { near[line.to] = true }
                    if line.to == u { near[line.from] = true }
                }
                near
            }
            None => vec![true; view.nodes.len()],
        };
        let painter = ui.painter_at(area.shrink(1.0));
        for line in &view.lines {
            let lit = under.is_some_and(|u| line.from == u || line.to == u);
            let faded = !focused && under.is_some() && !lit;
            let color = if faded { colors.line.gamma_multiply(0.25) } else if lit { colors.accent }
                        else { colors.line.gamma_multiply(if focused { 1.0 } else { 0.75 }) };
            let stroke = Stroke::new(if lit { 1.8 } else { 1.2 }, color);
            let (a, b) = (rects[line.from], rects[line.to]);
            if focused {
                // The one that uses is to the right of what it uses
                let (from, to) = if view.nodes[line.from].side == 3 { (a.center_top(), b.center_bottom()) }
                                 else { (a.left_center(), b.right_center()) };
                let bend = if view.nodes[line.from].side == 3 { Vec2::ZERO } else { Vec2::new((from.x - to.x).abs() / 2.0, 0.0) };
                let curve = egui::epaint::CubicBezierShape::from_points_stroke([from, from - bend, to + bend, to], false,
                                                                               Color32::TRANSPARENT, stroke);
                if line.join == Join::Code {
                    painter.add(curve);
                } else {
                    painter.extend(egui::Shape::dashed_line(&curve.flatten(Some(0.5)), stroke, 5.0, 4.0));
                }
            } else {
                painter.line_segment([a.center(), b.center()], stroke);
            }
        }
        let mut glowing = false;
        for (n, node) in view.nodes.iter().enumerate() {
            let rect = rects[n];
            let glow = changed.iter().find(|c| c.0 == node.path)
                .map_or(0.0, |c| 1.0 - (c.1.elapsed().as_secs_f32() / GLOW.as_secs_f32()).min(1.0));
            glowing |= glow > 0.0;
            let tone = tint(node.group);
            let strength = if near[n] { 1.0 } else { 0.2 };
            if focused {
                let middle = node.side == 0;
                painter.rect(rect, 8.0 * zoom, blend(colors.card, colors.accent, glow * 0.5),
                             Stroke::new(if middle || under == Some(n) { 2.0 } else { 1.2 }, if middle { colors.accent } else { tone }),
                             egui::StrokeKind::Inside);
                let detail = if node.detail.is_empty() { node.path.rsplit_once('/').map_or("", |p| p.0) } else { &node.detail };
                painter.text(rect.min + Vec2::new(10.0, 6.0) * zoom, Align2::LEFT_TOP, cut(&node.label, 28), FontId::proportional(13.0 * zoom), colors.text);
                painter.text(rect.min + Vec2::new(10.0, 23.0) * zoom, Align2::LEFT_TOP, cut(detail, 36), FontId::proportional(9.5 * zoom), colors.dim);
            } else {
                let radius = rect.width() / 2.0;
                if glow > 0.0 {
                    painter.circle_filled(rect.center(), radius + 10.0 * glow, colors.accent.gamma_multiply(0.45 * glow));
                }
                painter.circle_filled(rect.center(), radius, tone.gamma_multiply(strength));
                // Names appear as there is room for them, the most used first
                if (node.size * zoom > 9.0 || (under.is_some() && near[n])) && near[n] {
                    painter.text(rect.center_bottom() + Vec2::new(0.0, 2.0), Align2::CENTER_TOP, &node.label,
                                 FontId::proportional((10.0 * zoom).clamp(9.5, 15.0)), colors.text.gamma_multiply(strength));
                }
            }
        }
        if focused {
            for (side, title) in [(-1, "It uses"), (1, "Use it"), (2, "Reached through them"), (3, "Written about in")] {
                let mut spot = Rect::NOTHING;
                for (n, _) in view.nodes.iter().enumerate().filter(|(_, n)| n.side == side) {
                    spot = spot.union(rects[n]);
                }
                if spot.is_positive() {
                    painter.text(spot.center_top() - Vec2::new(0.0, 8.0), Align2::CENTER_BOTTOM, title, FontId::proportional((12.0 * zoom).max(9.0)), colors.dim);
                }
            }
        }
        if view.hidden > 0 {
            painter.text(area.left_bottom() + Vec2::new(12.0, -10.0), Align2::LEFT_BOTTOM,
                         format!("{} more files without links or less used", view.hidden), FontId::proportional(11.0), colors.dim);
        }
        if glowing {
            ui.ctx().request_repaint_after(Duration::from_millis(60));
        }
        let picked = under.map(|u| view.nodes[u].path.clone());
        let about = under.and_then(|u| self.map.as_ref()?.files.get(view.nodes[u].file)).map(|f| {
            format!("{}\n{} lines{}", f.path, f.lines, if f.about.is_empty() { String::new() } else { format!("\n{}", f.about) })
        });
        if response.clicked() {
            if let Some(path) = &picked {
                self.show(Some(path));
                self.make();
            }
        }
        if self.held.is_some() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        } else if let Some(about) = about {
            response.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text_at_pointer(about);
        }
    }
}

impl Drop for Panel {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::Relaxed);
    }
}

fn boxed(node: &Node, focused: bool) -> Rect {
    let size = if focused { Vec2::new(210.0, 40.0) } else { Vec2::splat(node.size * 2.0) };
    Rect::from_center_size(Pos2::new(node.x, node.y), size)
}

/// One colour for each folder, as far apart as they can be.
fn tint(group: usize) -> Color32 {
    egui::ecolor::Hsva::new((0.58 + group as f32 * 0.618_034).fract(), 0.5, 0.88, 1.0).into()
}

fn blend(a: Color32, b: Color32, t: f32) -> Color32 {
    let mix = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t) as u8;
    Color32::from_rgb(mix(a.r(), b.r()), mix(a.g(), b.g()), mix(a.b(), b.b()))
}

fn cut(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit { text.to_owned() } else { text.chars().take(limit - 1).chain(['…']).collect() }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A mouse of its own: presses at the first place, goes through the rest and lets go.
    fn drag(ctx: &egui::Context, path: &[Pos2], mut draw: impl FnMut(&mut egui::Ui)) {
        let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        let (first, last) = (path[0], *path.last().unwrap());
        let mut frames = vec![vec![], vec![egui::Event::PointerMoved(first)], vec![button(first, true)]];
        frames.extend(path[1..].iter().map(|p| vec![egui::Event::PointerMoved(*p)]));
        frames.extend([vec![button(last, false)], vec![]]);
        for events in frames {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1200.0, 900.0))), events, ..Default::default() };
            let _ = ctx.run(input, |ctx| {
                egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| draw(ui));
            });
        }
    }

    #[test]
    fn a_dragged_file_stays_where_it_is_left_and_the_background_moves_the_drawing() {
        let folder = std::env::temp_dir().join(format!("ripplemap-drag-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("a.py"), "import b\n").unwrap();
        std::fs::write(folder.join("b.py"), "x = 1\n").unwrap();
        let mut live = Live::new(&folder, Vec::new(), false);
        live.refresh().unwrap();
        let mut panel = Panel::new(vec![folder.clone()], Vec::new());
        panel.map = Some(live.map());
        std::fs::remove_dir_all(&folder).unwrap();
        for focus in [None, Some("a.py")] {
            panel.show(focus);
            panel.make();
            let start = Vec2::new(600.0, 450.0);
            panel.camera = Some((2.0, start));
            let spot = |panel: &Panel, name: &str| panel.view.as_ref().unwrap().nodes.iter().find(|n| n.path == name).map(|n| Pos2::new(n.x, n.y)).unwrap();
            let (a, b) = (spot(&panel, "a.py"), spot(&panel, "b.py"));
            let from = Pos2::ZERO + start + b.to_vec2() * 2.0;
            let ctx = egui::Context::default();
            drag(&ctx, &[from, from + Vec2::new(20.0, 10.0), from + Vec2::new(100.0, 60.0)], |ui| panel.canvas(ui, &[]));
            assert!((spot(&panel, "b.py") - b - Vec2::new(50.0, 30.0)).length() < 0.1, "{focus:?} {:?}", spot(&panel, "b.py") - b);
            assert_eq!((spot(&panel, "a.py"), panel.camera, panel.focus()), (a, Some((2.0, start)), focus));
            panel.make(); // the project has changed: it is drawn again
            assert!((spot(&panel, "b.py") - b - Vec2::new(50.0, 30.0)).length() < 0.1);
            let empty = Pos2::new(5.0, 5.0);
            drag(&ctx, &[empty, empty + Vec2::new(30.0, 0.0), empty + Vec2::new(40.0, 0.0)], |ui| panel.canvas(ui, &[]));
            assert_eq!(panel.camera, Some((2.0, start + Vec2::new(40.0, 0.0))));
        }
    }
}
