mod adb;
mod config;
mod models;

use crate::adb::AdbClient;
use crate::config::{load_config, save_config};
use crate::models::*;
use anyhow::Result;
use chrono::{DateTime, Utc};
use eframe::egui;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::mpsc;

#[tokio::main]
async fn main() -> Result<()> {
    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1280.0, 840.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Munin ADB File Transfer",
        native_options,
        Box::new(|cc| {
            let mut visuals = egui::Visuals::dark();
            visuals.window_rounding = egui::Rounding::same(6.0);
            visuals.widgets.noninteractive.rounding = egui::Rounding::same(4.0);
            visuals.widgets.inactive.rounding = egui::Rounding::same(4.0);
            visuals.widgets.hovered.rounding = egui::Rounding::same(4.0);
            visuals.widgets.active.rounding = egui::Rounding::same(4.0);
            cc.egui_ctx.set_visuals(visuals);
            Ok(Box::new(MuninApp::new(cc)))
        }),
    )
    .map_err(|e| anyhow::anyhow!(e.to_string()))?;
    Ok(())
}

enum AppEvent {
    DevicesUpdated(Vec<AndroidDevice>),
    StorageUpdated(Vec<StorageVolume>),
    RemoteFilesUpdated(String, Vec<RemoteFile>),
    TaskUpdated(u64, TransferStatus),
    Log(String),
}

struct MuninApp {
    config: Config,
    adb: Arc<AdbClient>,
    devices: Vec<AndroidDevice>,
    selected_device: Option<String>,
    volumes: Vec<StorageVolume>,
    selected_volume: Option<String>,
    host_current_dir: PathBuf,
    host_path_input: String,
    host_files: Vec<LocalFile>,
    host_selected_files: HashSet<PathBuf>,
    host_search_query: String,
    host_ext_filter: String,
    remote_current_dir: String,
    remote_path_input: String,
    remote_files: Vec<RemoteFile>,
    remote_selected_files: HashSet<String>,
    new_folder_name: String,
    skip_existing: bool,
    ctx: egui::Context,
    transfer_queue: Vec<TransferTask>,
    next_task_id: u64,
    is_transferring: bool,
    console_log: Vec<String>,
    is_console_open: bool,
    event_rx: mpsc::UnboundedReceiver<AppEvent>,
    event_tx: mpsc::UnboundedSender<AppEvent>,
}

impl MuninApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let (tx, rx) = mpsc::unbounded_channel();
        let config = load_config();
        let adb = Arc::new(AdbClient::new(config.adb_path.clone()).unwrap_or_else(|_| {
            AdbClient::new(Some("adb".to_string())).unwrap()
        }));
        let ctx = cc.egui_ctx.clone();

        let (tx_poll, ctx_poll, adb_poll) = (tx.clone(), ctx.clone(), adb.clone());
        tokio::spawn(async move {
            loop {
                if let Ok(devs) = adb_poll.get_devices().await {
                    let _ = tx_poll.send(AppEvent::DevicesUpdated(devs));
                    ctx_poll.request_repaint();
                }
                tokio::time::sleep(std::time::Duration::from_secs(4)).await;
            }
        });

        let start_dir = dirs::home_dir().unwrap_or_else(|| PathBuf::from("/"));
        let start_dir_str = start_dir.to_string_lossy().to_string();

        let mut app = Self {
            config, adb, devices: Vec::new(), selected_device: None,
            volumes: Vec::new(), selected_volume: None,
            host_current_dir: start_dir, host_path_input: start_dir_str,
            host_files: Vec::new(), host_selected_files: HashSet::new(),
            host_search_query: String::new(), host_ext_filter: "All".to_string(),
            remote_current_dir: "/sdcard".to_string(), remote_path_input: "/sdcard".to_string(),
            remote_files: Vec::new(), remote_selected_files: HashSet::new(),
            new_folder_name: String::new(), skip_existing: true, ctx,
            transfer_queue: Vec::new(), next_task_id: 1, is_transferring: false,
            console_log: vec!["Munin ADB File Transfer ready.".to_string()],
            is_console_open: true, event_rx: rx, event_tx: tx,
        };
        app.refresh_host_files();
        app
    }

    fn log(&mut self, msg: impl Into<String>) {
        self.console_log.push(msg.into());
        if self.console_log.len() > 200 { self.console_log.remove(0); }
    }

    fn refresh_host_files(&mut self) {
        self.host_path_input = self.host_current_dir.to_string_lossy().to_string();
        self.host_files.clear();
        self.host_selected_files.clear();
        if let Ok(entries) = std::fs::read_dir(&self.host_current_dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                let name = entry.file_name().to_string_lossy().to_string();
                if name.starts_with('.') { continue; }
                if let Ok(meta) = entry.metadata() {
                    let is_dir = meta.is_dir();
                    let size = if is_dir { 0 } else { meta.len() };
                    let modified = meta.modified().map(DateTime::<Utc>::from).unwrap_or_else(|_| Utc::now());
                    let extension = if is_dir { None } else { path.extension().map(|e| e.to_string_lossy().to_lowercase()) };
                    self.host_files.push(LocalFile { path, name, is_dir, size, modified, extension });
                }
            }
        }
        self.host_files.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    }

    fn trigger_volume_refresh(&self, serial: String) {
        let (adb, tx, ctx) = (self.adb.clone(), self.event_tx.clone(), self.ctx.clone());
        tokio::spawn(async move {
            match adb.get_storage_volumes(&serial).await {
                Ok(vols) => { let _ = tx.send(AppEvent::StorageUpdated(vols)); ctx.request_repaint(); }
                Err(e) => { let _ = tx.send(AppEvent::Log(format!("Storage error: {}", e))); }
            }
        });
    }

    fn trigger_remote_refresh(&self, serial: String, path: String) {
        let (adb, tx, ctx) = (self.adb.clone(), self.event_tx.clone(), self.ctx.clone());
        tokio::spawn(async move {
            match adb.list_remote_dir(&serial, &path).await {
                Ok(files) => { let _ = tx.send(AppEvent::RemoteFilesUpdated(path, files)); ctx.request_repaint(); }
                Err(e) => { let _ = tx.send(AppEvent::Log(format!("Remote ls error ({}): {}", path, e))); }
            }
        });
    }

    fn enqueue_selected_transfers(&mut self) {
        let Some(serial) = self.selected_device.clone() else { self.log("No Android device selected."); return; };
        let existing_names: HashSet<String> = self.remote_files.iter().map(|f| f.name.clone()).collect();
        let mut added = 0;
        for file in &self.host_files {
            if !self.host_selected_files.contains(&file.path) { continue; }
            if self.skip_existing && existing_names.contains(&file.name) {
                self.console_log.push(format!("Skipped existing: {}", file.name));
                continue;
            }
            self.transfer_queue.push(TransferTask {
                id: self.next_task_id, source_path: file.path.clone(),
                target_path: self.remote_current_dir.clone(), status: TransferStatus::Pending,
            });
            self.next_task_id += 1;
            added += 1;
        }
        if added > 0 {
            self.host_selected_files.clear();
            if !self.is_transferring { self.start_next_transfer(serial); }
        }
    }

    fn start_next_transfer(&mut self, serial: String) {
        let Some(idx) = self.transfer_queue.iter().position(|t| matches!(t.status, TransferStatus::Pending)) else {
            self.is_transferring = false;
            self.trigger_remote_refresh(serial.clone(), self.remote_current_dir.clone());
            self.trigger_volume_refresh(serial);
            return;
        };
        self.is_transferring = true;
        let task_id = self.transfer_queue[idx].id;
        let src = self.transfer_queue[idx].source_path.clone();
        let dst = self.transfer_queue[idx].target_path.clone();
        let fname = src.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        self.transfer_queue[idx].status = TransferStatus::Transferring { current_file: fname.clone(), progress: 0.0, speed_mbps: 0.0, eta_secs: 0 };

        let (adb, tx, ctx) = (self.adb.clone(), self.event_tx.clone(), self.ctx.clone());
        tokio::spawn(async move {
            let _ = tx.send(AppEvent::Log(format!("Pushing {} -> {}...", fname, dst)));
            match adb.push(&serial, &src, &dst).await {
                Ok(out) => {
                    let remote_file = format!("{}/{}", dst.trim_end_matches('/'), fname);
                    let _ = adb.trigger_media_scan(&serial, &remote_file).await;
                    let _ = tx.send(AppEvent::Log(format!("Done: {} ({})", fname, out.trim())));
                    let _ = tx.send(AppEvent::TaskUpdated(task_id, TransferStatus::Completed));
                }
                Err(e) => {
                    let _ = tx.send(AppEvent::Log(format!("Failed {}: {}", fname, e)));
                    let _ = tx.send(AppEvent::TaskUpdated(task_id, TransferStatus::Failed(e.to_string())));
                }
            }
            ctx.request_repaint();
        });
    }

    fn process_events(&mut self) {
        while let Ok(ev) = self.event_rx.try_recv() {
            match ev {
                AppEvent::DevicesUpdated(devs) => {
                    if let Some(ref sel) = self.selected_device {
                        if !devs.iter().any(|d| &d.serial == sel) {
                            self.selected_device = None;
                            self.volumes.clear();
                            self.remote_files.clear();
                        }
                    }
                    self.devices = devs;
                    if self.selected_device.is_none() {
                        if let Some(first) = self.devices.iter().find(|d| d.state == DeviceState::Device) {
                            self.selected_device = Some(first.serial.clone());
                            self.trigger_volume_refresh(first.serial.clone());
                        }
                    }
                }
                AppEvent::StorageUpdated(vols) => {
                    self.volumes = vols;
                    if self.selected_volume.is_none() {
                        let preferred = self.volumes.iter().find(|v| v.id != "emulated").or_else(|| self.volumes.first()).cloned();
                        if let Some(vol) = preferred {
                            self.selected_volume = Some(vol.id.clone());
                            let path = if vol.id == "emulated" { "/storage/emulated/0".to_string() } else { format!("/storage/{}", vol.id) };
                            if let Some(serial) = self.selected_device.clone() { self.trigger_remote_refresh(serial, path); }
                        }
                    }
                }
                AppEvent::RemoteFilesUpdated(path, files) => {
                    self.remote_current_dir = path.clone();
                    self.remote_path_input = path;
                    self.remote_files = files;
                    self.remote_selected_files.clear();
                }
                AppEvent::TaskUpdated(id, status) => {
                    let is_done = matches!(status, TransferStatus::Completed | TransferStatus::Failed(_));
                    if let Some(task) = self.transfer_queue.iter_mut().find(|t| t.id == id) { task.status = status; }
                    if is_done {
                        if let Some(serial) = self.selected_device.clone() { self.start_next_transfer(serial); }
                    }
                }
                AppEvent::Log(msg) => self.log(msg),
            }
        }
    }
}

fn format_bytes(bytes: u64) -> String {
    let b = bytes as f64;
    if b >= 1_073_741_824.0 { format!("{:.2} GB", b / 1_073_741_824.0) }
    else if b >= 1_048_576.0 { format!("{:.1} MB", b / 1_048_576.0) }
    else if b >= 1024.0 { format!("{:.1} KB", b / 1024.0) }
    else { format!("{} B", bytes) }
}

impl eframe::App for MuninApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.process_events();

        egui::TopBottomPanel::top("top_bar").show(ctx, |ui| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.heading(egui::RichText::new("Munin ADB File Transfer").strong());
                ui.separator();

                let is_connected = self.selected_device.is_some();
                let status_color = if is_connected { egui::Color32::from_rgb(80, 200, 120) } else { egui::Color32::from_rgb(220, 90, 90) };
                let (rect, _) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover()); ui.painter().circle_filled(rect.center(), 4.5, status_color);

                let dev_label = self.selected_device.as_ref().and_then(|s| self.devices.iter().find(|d| &d.serial == s))
                    .map(|d| format!("{} ({}){}", d.model, d.serial, d.battery_percent.map(|b| format!(" [{}%]", b)).unwrap_or_default()))
                    .unwrap_or_else(|| "No device connected".to_string());
                let mut new_dev = None;
                egui::ComboBox::from_label("Device").selected_text(dev_label).show_ui(ui, |ui| {
                    for dev in &self.devices {
                        if ui.selectable_label(self.selected_device.as_ref() == Some(&dev.serial), format!("{} ({}) - {:?}", dev.model, dev.serial, dev.state)).clicked() {
                            new_dev = Some(dev.serial.clone());
                        }
                    }
                });
                if let Some(s) = new_dev { self.selected_device = Some(s.clone()); self.selected_volume = None; self.trigger_volume_refresh(s); }

                ui.separator();
                let vol_label = self.selected_volume.as_ref().and_then(|id| self.volumes.iter().find(|v| &v.id == id))
                    .map(|v| if v.total_bytes > 0 { format!("{} ({} free / {})", v.name, format_bytes(v.free_bytes), format_bytes(v.total_bytes)) } else { v.name.clone() })
                    .unwrap_or_else(|| "Select Storage".to_string());
                let mut new_vol = None;
                egui::ComboBox::from_label("Storage").selected_text(vol_label).show_ui(ui, |ui| {
                    for vol in &self.volumes {
                        if ui.selectable_label(self.selected_volume.as_ref() == Some(&vol.id), &vol.name).clicked() { new_vol = Some(vol.id.clone()); }
                    }
                });
                if let Some(vid) = new_vol {
                    self.selected_volume = Some(vid.clone());
                    let p = if vid == "emulated" { "/storage/emulated/0".to_string() } else { format!("/storage/{}", vid) };
                    if let Some(s) = self.selected_device.clone() { self.trigger_remote_refresh(s, p); }
                }
            });
            ui.add_space(6.0);
        });

        egui::TopBottomPanel::bottom("bottom_panel").resizable(true).min_height(175.0).show(ctx, |ui| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let cnt = self.host_selected_files.len();
                let bytes: u64 = self.host_files.iter().filter(|f| self.host_selected_files.contains(&f.path)).map(|f| f.size).sum();
                let ready = cnt > 0 && self.selected_device.is_some();
                let mut push_btn = egui::Button::new(egui::RichText::new(format!("  Push Selected ({}, {}) -> Device  ", cnt, format_bytes(bytes))).strong());
                if ready { push_btn = push_btn.fill(egui::Color32::from_rgb(38, 115, 77)); }
                if ui.add_enabled(ready, push_btn).clicked() { self.enqueue_selected_transfers(); }

                let apk = if cnt == 1 { self.host_files.iter().find(|f| self.host_selected_files.contains(&f.path) && f.extension.as_deref() == Some("apk")) } else { None };
                if let (Some(a), Some(s)) = (apk, self.selected_device.clone()) {
                    if ui.add(egui::Button::new("Install APK (-r -g)").fill(egui::Color32::from_rgb(45, 95, 165))).clicked() {
                        let (p, n, adb, tx, ctx) = (a.path.clone(), a.name.clone(), self.adb.clone(), self.event_tx.clone(), self.ctx.clone());
                        tokio::spawn(async move {
                            let _ = tx.send(AppEvent::Log(format!("Installing {}...", n)));
                            match adb.install_apk(&s, &p).await {
                                Ok(o) => { let _ = tx.send(AppEvent::Log(format!("Installed: {}", o.trim()))); }
                                Err(e) => { let _ = tx.send(AppEvent::Log(format!("Install failed: {}", e))); }
                            }
                            ctx.request_repaint();
                        });
                    }
                }
                ui.checkbox(&mut self.skip_existing, "Skip existing");
                if ui.button("Clear Done").clicked() { self.transfer_queue.retain(|t| !matches!(t.status, TransferStatus::Completed)); }
                ui.checkbox(&mut self.is_console_open, "Console");
                ui.separator();

                let active = self.transfer_queue.iter().find_map(|t| {
                    if let TransferStatus::Transferring { current_file, progress, speed_mbps, eta_secs } = &t.status {
                        Some((current_file.clone(), *progress, *speed_mbps, *eta_secs))
                    } else {
                        None
                    }
                });

                let (prog, label) = if let Some((fname, pct, mbps, eta)) = active {
                    let txt = if mbps > 0.0 {
                        format!("{} — {:.0}% ({:.1} MB/s, ~{}s)", fname, pct * 100.0, mbps, eta)
                    } else {
                        format!("{} — {:.0}%", fname, pct * 100.0)
                    };
                    (pct, txt)
                } else {
                    (0.0, "Idle".to_string())
                };

                ui.add(
                    egui::ProgressBar::new(prog)
                        .text(label)
                        .desired_width(ui.available_width())
                        .animate(prog > 0.0),
                );
            });
            ui.add_space(4.0);
            ui.columns(2, |cols| {
                egui::Frame::group(cols[0].style()).show(&mut cols[0], |ui| {
                    ui.set_min_height(115.0);
                    ui.label(egui::RichText::new("Transfer Queue").strong());
                    ui.separator();
                    egui::ScrollArea::vertical().id_salt("q_scr").max_height(95.0).show(ui, |ui| {
                        if self.transfer_queue.is_empty() {
                            ui.weak("No active transfers. Select files above and click Push Selected.");
                        }
                        for t in &self.transfer_queue {
                            let n = t.source_path.file_name().map(|x| x.to_string_lossy().to_string()).unwrap_or_default();
                            let (st, col) = match &t.status {
                                TransferStatus::Pending => ("Pending", egui::Color32::GRAY),
                                TransferStatus::Transferring { .. } => ("Pushing...", egui::Color32::from_rgb(240, 190, 60)),
                                TransferStatus::Verifying => ("Verifying", egui::Color32::LIGHT_BLUE),
                                TransferStatus::Completed => ("Done", egui::Color32::from_rgb(80, 200, 120)),
                                TransferStatus::Failed(_) => ("Failed", egui::Color32::from_rgb(220, 90, 90)),
                            };
                            ui.horizontal(|ui| {
                                ui.colored_label(col, format!("[{}]", st));
                                ui.add(egui::Label::new(format!("{} -> {}", n, t.target_path)).truncate());
                            });
                        }
                    });
                });
                if self.is_console_open {
                    egui::Frame::group(cols[1].style()).show(&mut cols[1], |ui| {
                        ui.set_min_height(115.0);
                        ui.label(egui::RichText::new("ADB Output Log").strong());
                        ui.separator();
                        egui::ScrollArea::vertical().id_salt("c_scr").max_height(95.0).stick_to_bottom(true).show(ui, |ui| {
                            for l in &self.console_log { ui.monospace(l); }
                        });
                    });
                }
            });
        });

        egui::SidePanel::left("host_panel")
            .resizable(true)
            .default_width(600.0)
            .min_width(340.0)
            .show(ctx, |ui| {
                ui.add_space(4.0);
                ui.heading("Host Source");
                ui.horizontal_wrapped(|ui| {
                    let mut nav: Option<PathBuf> = None;
                    for bm in &self.config.bookmarks {
                        if ui.button(&bm.name).clicked() { nav = Some(bm.path.clone()); }
                    }
                    if ui.button("Browse...").clicked() {
                        if let Some(f) = rfd::FileDialog::new().pick_folder() {
                            nav = Some(f);
                            ui.ctx().memory_mut(|m| m.stop_text_input());
                        }
                    }
                    if ui.button("+ Bookmark").clicked() {
                        let n = self.host_current_dir.file_name().map(|x| x.to_string_lossy().to_string()).unwrap_or_else(|| "Dir".to_string());
                        self.config.bookmarks.push(Bookmark { name: n, path: self.host_current_dir.clone() });
                        let _ = save_config(&self.config);
                    }
                    if let Some(t) = nav { self.host_current_dir = t; self.refresh_host_files(); }
                });
                ui.horizontal(|ui| {
                    if ui.button("Up").clicked() {
                        if let Some(p) = self.host_current_dir.parent() { self.host_current_dir = p.to_path_buf(); self.refresh_host_files(); }
                    }
                    if ui.button("Refresh").clicked() { self.refresh_host_files(); }
                    let r = ui.add(egui::TextEdit::singleline(&mut self.host_path_input).desired_width(f32::INFINITY));
                    if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        let p = PathBuf::from(&self.host_path_input);
                        if p.is_dir() { self.host_current_dir = p; self.refresh_host_files(); }
                    }
                });
                ui.horizontal(|ui| {
                    ui.label("Filter:");
                    ui.add(egui::TextEdit::singleline(&mut self.host_search_query).desired_width(130.0));
                    for ext in ["All", "chd", "iso", "zip", "apk"] {
                        if ui.selectable_label(self.host_ext_filter == ext, ext).clicked() { self.host_ext_filter = ext.to_string(); }
                    }
                    ui.separator();
                    if ui.button("All").clicked() { for f in &self.host_files { self.host_selected_files.insert(f.path.clone()); } }
                    if ui.button("None").clicked() { self.host_selected_files.clear(); }
                });
                ui.separator();

                let mut open_h: Option<PathBuf> = None;
                let r_names: HashSet<String> = self.remote_files.iter().map(|f| f.name.clone()).collect();
                let q = self.host_search_query.to_lowercase();
                let filtered: Vec<LocalFile> = self.host_files.iter()
                    .filter(|f| (q.is_empty() || f.name.to_lowercase().contains(&q)) && (self.host_ext_filter == "All" || f.is_dir || f.extension.as_deref() == Some(self.host_ext_filter.as_str())))
                    .cloned().collect();

                egui::ScrollArea::vertical().id_salt("host_scroll").auto_shrink([false, false]).show(ui, |ui| {
                    for f in filtered {
                        ui.horizontal(|ui| {
                            let mut chk = self.host_selected_files.contains(&f.path);
                            if ui.checkbox(&mut chk, "").changed() {
                                if chk { self.host_selected_files.insert(f.path.clone()); } else { self.host_selected_files.remove(&f.path); }
                            }
                            if f.is_dir {
                                if ui.add(egui::Button::new(egui::RichText::new(format!("[DIR] {}", f.name)).color(egui::Color32::from_rgb(130, 190, 255))).frame(false)).clicked() {
                                    open_h = Some(f.path.clone());
                                }
                            } else if r_names.contains(&f.name) {
                                ui.add(egui::Label::new(egui::RichText::new(format!("{} [On Device]", f.name)).color(egui::Color32::from_rgb(120, 200, 140))).truncate());
                            } else {
                                ui.add(egui::Label::new(&f.name).truncate());
                            }
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.weak(if f.is_dir { "DIR".to_string() } else { format_bytes(f.size) });
                            });
                        });
                    }
                });
                if let Some(d) = open_h { self.host_current_dir = d; self.refresh_host_files(); }
            });

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.add_space(4.0);
            ui.heading("Android Target");
            ui.horizontal_wrapped(|ui| {
                let mut r_nav: Option<String> = None;
                for pr in &self.config.target_presets {
                    if ui.button(&pr.name).clicked() { r_nav = Some(pr.path.clone()); }
                }
                if ui.button("+ Preset").clicked() {
                    let n = self.remote_current_dir.split('/').last().filter(|s| !s.is_empty()).unwrap_or("Dir").to_string();
                    self.config.target_presets.push(TargetPreset { name: n, path: self.remote_current_dir.clone() });
                    let _ = save_config(&self.config);
                }
                if let (Some(t), Some(s)) = (r_nav, self.selected_device.clone()) { self.trigger_remote_refresh(s, t); }
            });
            ui.horizontal(|ui| {
                if ui.button("Up").clicked() {
                    if let Some(s) = self.selected_device.clone() {
                        let tr = self.remote_current_dir.trim_end_matches('/');
                        if let Some(i) = tr.rfind('/') { self.trigger_remote_refresh(s, if i == 0 { "/".to_string() } else { tr[..i].to_string() }); }
                    }
                }
                if ui.button("Refresh").clicked() {
                    if let Some(s) = self.selected_device.clone() { self.trigger_remote_refresh(s, self.remote_current_dir.clone()); }
                }
                let r = ui.add(egui::TextEdit::singleline(&mut self.remote_path_input).desired_width(f32::INFINITY));
                if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    if let Some(s) = self.selected_device.clone() { self.trigger_remote_refresh(s, self.remote_path_input.clone()); }
                }
            });
            ui.horizontal(|ui| {
                ui.label("New Dir:");
                ui.add(egui::TextEdit::singleline(&mut self.new_folder_name).desired_width(130.0));
                if ui.button("Create").clicked() && !self.new_folder_name.trim().is_empty() {
                    if let Some(s) = self.selected_device.clone() {
                        let np = format!("{}/{}", self.remote_current_dir.trim_end_matches('/'), self.new_folder_name.trim());
                        self.new_folder_name.clear();
                        let (adb, tx, ctx, cur) = (self.adb.clone(), self.event_tx.clone(), self.ctx.clone(), self.remote_current_dir.clone());
                        tokio::spawn(async move {
                            if adb.mkdir(&s, &np).await.is_ok() {
                                let _ = tx.send(AppEvent::Log(format!("Created: {}", np)));
                                if let Ok(fs) = adb.list_remote_dir(&s, &cur).await { let _ = tx.send(AppEvent::RemoteFilesUpdated(cur, fs)); }
                            }
                            ctx.request_repaint();
                        });
                    }
                }
                if !self.remote_selected_files.is_empty() && ui.add(egui::Button::new("Delete").fill(egui::Color32::from_rgb(165, 50, 50))).clicked() {
                    if let Some(s) = self.selected_device.clone() {
                        let del: Vec<String> = self.remote_selected_files.drain().collect();
                        let (adb, tx, ctx, cur) = (self.adb.clone(), self.event_tx.clone(), self.ctx.clone(), self.remote_current_dir.clone());
                        tokio::spawn(async move {
                            for p in del { let _ = adb.rm_rf(&s, &p).await; let _ = tx.send(AppEvent::Log(format!("Deleted: {}", p))); }
                            if let Ok(fs) = adb.list_remote_dir(&s, &cur).await { let _ = tx.send(AppEvent::RemoteFilesUpdated(cur, fs)); }
                            ctx.request_repaint();
                        });
                    }
                }
            });
            ui.separator();

            if self.selected_device.is_none() {
                ui.centered_and_justified(|ui| { ui.weak("Connect an Android device with USB Debugging enabled."); });
            } else {
                let mut open_r: Option<String> = None;
                let remote_list = self.remote_files.clone();
                egui::ScrollArea::vertical().id_salt("remote_scroll").auto_shrink([false, false]).show(ui, |ui| {
                    for f in remote_list {
                        ui.horizontal(|ui| {
                            let mut chk = self.remote_selected_files.contains(&f.path);
                            if ui.checkbox(&mut chk, "").changed() {
                                if chk { self.remote_selected_files.insert(f.path.clone()); } else { self.remote_selected_files.remove(&f.path); }
                            }
                            if f.is_dir {
                                if ui.add(egui::Button::new(egui::RichText::new(format!("[DIR] {}", f.name)).color(egui::Color32::from_rgb(130, 190, 255))).frame(false)).clicked() {
                                    open_r = Some(f.path.clone());
                                }
                            } else {
                                ui.add(egui::Label::new(&f.name).truncate());
                            }
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.weak(if f.is_dir { "DIR".to_string() } else { format_bytes(f.size) });
                            });
                        });
                    }
                });
                if let Some(d) = open_r { if let Some(s) = self.selected_device.clone() { self.trigger_remote_refresh(s, d); } }
            }
        });
    }
}
