use eframe::egui;
use std::time::{Duration, Instant};
mod net;
struct NetWatchApp { auto_refresh: bool, ping_target: String, active: bool, selected_iface: Option<String>, collector: net::NetCollector, last_update: Instant, last_ping: Instant }
impl NetWatchApp {
    fn new() -> Self {
        Self { auto_refresh: true, ping_target: "1.1.1.1".into(), active: true, selected_iface: None, collector: net::NetCollector::new(), last_update: Instant::now() - Duration::from_secs(2), last_ping: Instant::now() - Duration::from_secs(125) }
    }
    fn draw_graph(&self, ui: &mut egui::Ui) {
        let (rx_series, tx_series, scope) = match &self.selected_iface {
            Some(name) => self.collector.iface_hist.get(name).map(|(r, t)| (r, t, name.as_str())).unwrap_or((&self.collector.rx_hist, &self.collector.tx_hist, "All Interfaces")),
            None => (&self.collector.rx_hist, &self.collector.tx_hist, "All Interfaces"),
        };
        let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), ui.available_height().max(180.0)), egui::Sense::hover());
        let p = ui.painter_at(rect);
        p.rect_filled(rect, 4.0, egui::Color32::from_rgb(26, 26, 26));
        p.rect_stroke(rect, 4.0, egui::Stroke::new(1.0, egui::Color32::from_gray(55)));
        let (pl, pr, pt, pb) = (65.0, 16.0, 28.0, 18.0);
        let (gw, gh) = ((rect.width() - pl - pr).max(10.0), (rect.height() - pt - pb).max(10.0));
        let peak = rx_series.iter().chain(tx_series.iter()).copied().fold(0.0f32, f32::max).max(10.0) * 1.15;
        for i in 0..=4 {
            let f = i as f32 / 4.0;
            let y = rect.top() + pt + gh * f;
            let v = peak * (1.0 - f);
            p.line_segment([egui::pos2(rect.left() + pl, y), egui::pos2(rect.right() - pr, y)], egui::Stroke::new(1.0, egui::Color32::from_gray(40)));
            let lbl = if v >= 1024.0 { format!("{:.1} MB/s", v / 1024.0) } else { format!("{:.0} KB/s", v) };
            p.text(egui::pos2(rect.left() + pl - 8.0, y), egui::Align2::RIGHT_CENTER, lbl, egui::FontId::proportional(11.0), egui::Color32::GRAY);
        }
        let r1 = p.text(egui::pos2(rect.left() + pl, rect.top() + 8.0), egui::Align2::LEFT_TOP, format!("60s Throughput [{}]", scope), egui::FontId::proportional(12.0), egui::Color32::LIGHT_GRAY);
        p.circle_filled(egui::pos2(r1.right() + 14.0, r1.center().y), 4.0, egui::Color32::from_rgb(0, 229, 255));
        let r2 = p.text(egui::pos2(r1.right() + 23.0, rect.top() + 8.0), egui::Align2::LEFT_TOP, "RX (Download)", egui::FontId::proportional(12.0), egui::Color32::LIGHT_GRAY);
        p.circle_filled(egui::pos2(r2.right() + 14.0, r2.center().y), 4.0, egui::Color32::from_rgb(255, 145, 0));
        p.text(egui::pos2(r2.right() + 23.0, rect.top() + 8.0), egui::Align2::LEFT_TOP, "TX (Upload)", egui::FontId::proportional(12.0), egui::Color32::LIGHT_GRAY);
        for (s, c) in [(rx_series, egui::Color32::from_rgb(0, 229, 255)), (tx_series, egui::Color32::from_rgb(255, 145, 0))] {
            let pts: Vec<_> = s.iter().enumerate().map(|(i, &v)| egui::pos2(rect.left() + pl + gw * (i as f32 / 59.0), rect.top() + pt + gh - (v.min(peak) / peak) * gh)).collect();
            p.add(egui::Shape::line(pts, egui::Stroke::new(2.0, c)));
        }
    }
}
impl eframe::App for NetWatchApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        ctx.set_visuals(egui::Visuals::dark());
        if self.auto_refresh && self.last_update.elapsed() >= Duration::from_secs(1) {
            self.collector.refresh_all();
            if self.last_ping.elapsed() >= Duration::from_secs(120) {
                self.collector.spawn_ping(self.ping_target.clone(), self.active);
                self.last_ping = Instant::now();
            }
            self.last_update = Instant::now();
        }
        ctx.request_repaint_after(Duration::from_millis(250));
        egui::TopBottomPanel::top("top").show(ctx, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if ui.button("Refresh Now").clicked() { self.collector.refresh_all(); }
                ui.checkbox(&mut self.auto_refresh, "Auto-Refresh (1s)");
                if ui.button("Reset Counters").clicked() { self.collector.reset_counters(); }
                if self.selected_iface.is_some() && ui.button("All Interfaces").clicked() {
                    self.selected_iface = None;
                }
            });
            ui.add_space(4.0);
        });
        egui::TopBottomPanel::bottom("bot").show(ctx, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label("Ping:");
                ui.add(egui::TextEdit::singleline(&mut self.ping_target).desired_width(130.0));
                ui.checkbox(&mut self.active, "Active");
                let st = self.collector.ping_state.lock().unwrap().status.clone();
                ui.colored_label(egui::Color32::from_rgb(0, 229, 255), st);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let msg = format!("ESTABLISHED: {}  |  LISTEN: {}", self.collector.established, self.collector.listen);
                    ui.label(msg);
                });
            });
            ui.add_space(4.0);
        });
        egui::CentralPanel::default().show(ctx, |ui| {
            let mut toggled: Option<String> = None;
            egui::Grid::new("g").striped(true).min_col_width(115.0).show(ui, |ui| {
                for h in ["Interface", "Status", "IPv4", "RX Speed", "TX Speed", "Session RX", "Session TX"] {
                    ui.colored_label(egui::Color32::from_rgb(0, 229, 255), egui::RichText::new(h).strong());
                }
                ui.end_row();
                for r in &self.collector.rows {
                    let is_sel = self.selected_iface.as_deref() == Some(r.iface.as_str());
                    if ui.selectable_label(is_sel, &r.iface).clicked() { toggled = Some(r.iface.clone()); }
                    for val in [&r.status, &r.ipv4, &r.rx_spd, &r.tx_spd, &r.sess_rx, &r.sess_tx] {
                        let resp = if is_sel { ui.colored_label(egui::Color32::from_rgb(0, 229, 255), val) } else { ui.label(val) };
                        if resp.interact(egui::Sense::click()).clicked() { toggled = Some(r.iface.clone()); }
                    }
                    ui.end_row();
                }
            });
            if let Some(name) = toggled {
                self.selected_iface = if self.selected_iface.as_deref() == Some(name.as_str()) { None } else { Some(name) };
            }
            ui.add_space(10.0);
            self.draw_graph(ui);
        });
    }
}
fn main() -> eframe::Result<()> {
    if std::env::args().any(|a| a == "--self-test") {
        let c = net::NetCollector::new();
        assert!(!c.rows.is_empty());
        println!("SELF-TEST PASSED");
        return Ok(());
    }
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size(egui::vec2(920.0, 620.0)),
        ..Default::default()
    };
    eframe::run_native("Munin Network Monitor (Rust)", opts, Box::new(|_cc| Ok(Box::new(NetWatchApp::new()))))
}
