//! Section « Capture » de l'onglet Outils : mini-analyseur de paquets + passerelle vers Wireshark.

use std::collections::{HashMap, VecDeque};
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use eframe::egui::{self, Color32, Frame, Margin, Sense, Stroke, Ui};
use egui_extras::{Column, TableBuilder};

use super::app::App;
use super::*;
use crate::capture::{self as cap, Filter, Packet, RawCapture};
use crate::{exec, tr};

const MAX_PACKETS: usize = 50_000; // gardés en mémoire (affichage et export)

pub struct CaptureView {
    iface: String,
    packets: Vec<Packet>,
    shown: Vec<usize>,
    incoming: Arc<Mutex<VecDeque<Packet>>>,
    capture: Option<RawCapture>,
    counter: Arc<AtomicU64>,
    t0: Option<f64>,
    bytes: usize,
    proto_count: HashMap<String, usize>,
    filter: Filter,
    filter_text: String,
    filter_applied: String,
    filter_edit: Option<Instant>,
    filter_bad: bool,
    autoscroll: bool,
    rate_hist: VecDeque<(Instant, u64)>,
    selected: Option<u64>,
    detail_out: Console,
    hex_out: Console,
}

impl Default for CaptureView {
    fn default() -> Self {
        let mut detail_out = Console::wrapped();
        detail_out.write(tr!("Sélectionne un paquet pour voir son détail."), Tag::Muted);
        CaptureView {
            iface: String::new(),
            packets: Vec::new(),
            shown: Vec::new(),
            incoming: Arc::default(),
            capture: None,
            counter: Arc::default(),
            t0: None,
            bytes: 0,
            proto_count: HashMap::new(),
            filter: Filter::default(),
            filter_text: String::new(),
            filter_applied: String::new(),
            filter_edit: None,
            filter_bad: false,
            autoscroll: true,
            rate_hist: VecDeque::new(),
            selected: None,
            detail_out,
            hex_out: Console::default(),
        }
    }
}

fn now_epoch() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

fn color_of(p: &Packet, pl: &Pal) -> Color32 {
    if p.flags.contains(&"RST") {
        pl.red
    } else if matches!(p.proto.as_str(), "DNS" | "mDNS" | "LLMNR") {
        pl.teal
    } else if p.transport == "ICMP" {
        pl.purple
    } else if p.transport == "UDP" {
        pl.accent
    } else if p.flags.contains(&"SYN") || p.flags.contains(&"FIN") {
        pl.muted
    } else {
        pl.text
    }
}

enum RowAction {
    Filter(String),
    CopyLine(usize),
    CopyHex(usize),
}

impl CaptureView {
    pub fn needs_tick(&self) -> bool {
        self.capture.is_some() || self.filter_edit.is_some()
    }

    pub fn shutdown(&mut self) {
        if let Some(mut c) = self.capture.take() {
            c.stop();
        }
    }

    fn candidates(app: &App) -> Vec<(String, String, Ipv4Addr)> {
        app.adapters
            .iter()
            .filter(|a| !a.disabled())
            .filter_map(|a| {
                let ip = a.primary_ip()?.ip.parse::<Ipv4Addr>().ok()?;
                Some((format!("{} — {}", a.name, ip), a.guid.clone(), ip))
            })
            .collect()
    }

    fn current(&self, app: &App) -> Option<(String, String, Ipv4Addr)> {
        Self::candidates(app).into_iter().find(|c| c.0 == self.iface)
    }

    // ---------------------------------------------------------------- capture
    fn start(&mut self, app: &mut App) {
        if !app.admin {
            app.toast(tr!("La capture nécessite les droits administrateur"), Tag::Err);
            return;
        }
        let Some((_, guid, ip)) = self.current(app) else {
            app.toast(tr!("Choisis une carte qui a une adresse IPv4"), Tag::Err);
            return;
        };
        let (incoming, counter) = (self.incoming.clone(), self.counter.clone());
        let ctx = app.ctx.clone();
        let res = RawCapture::start(ip, move |raw, ts| {
            let no = counter.fetch_add(1, Ordering::Relaxed) + 1;
            let p = cap::decode(raw, no, Some(ts));
            if let Ok(mut q) = incoming.lock() {
                q.push_back(p);
                if q.len() > MAX_PACKETS {
                    q.pop_front();
                }
            }
            let _ = &ctx;
        });
        match res {
            Ok(c) => {
                self.capture = Some(c);
                if self.t0.is_none() {
                    self.t0 = Some(now_epoch());
                }
                let name = app.adapters.iter().find(|a| a.guid == guid).map(|a| a.name.clone()).unwrap_or_default();
                app.log(tr!("Capture démarrée sur {0} ({1})", name, ip.to_string()), Tag::Accent);
            }
            Err(e) => {
                app.toast(tr!("Capture impossible : {0}", &e), Tag::Err);
                app.log(tr!("Capture impossible sur {0} : {1}", ip.to_string(), e), Tag::Err);
            }
        }
    }

    fn stop(&mut self, app: &mut App) {
        if let Some(mut c) = self.capture.take() {
            c.stop();
            let err = c.error();
            let mut msg = tr!("Capture arrêtée — {0} paquet(s)", self.counter.load(Ordering::Relaxed));
            if !err.is_empty() {
                msg += &format!(" ({err})");
            }
            app.log(msg, Tag::None);
        }
    }

    fn clear(&mut self) {
        self.packets.clear();
        self.shown.clear();
        if let Ok(mut q) = self.incoming.lock() {
            q.clear();
        }
        self.counter.store(0, Ordering::Relaxed);
        self.bytes = 0;
        self.proto_count.clear();
        self.rate_hist.clear();
        self.t0 = if self.capture.is_some() { Some(now_epoch()) } else { None };
        self.selected = None;
        self.detail_out.clear();
        self.hex_out.clear();
    }

    fn drain(&mut self, app: &mut App) {
        let batch: Vec<Packet> = match self.incoming.lock() {
            Ok(mut q) => q.drain(..).collect(),
            Err(_) => Vec::new(),
        };
        if !batch.is_empty() {
            for p in batch {
                self.bytes += p.length;
                *self.proto_count.entry(p.proto.clone()).or_default() += 1;
                let matches = self.filter.matches(&p);
                self.packets.push(p);
                if matches {
                    self.shown.push(self.packets.len() - 1);
                }
            }
            if self.packets.len() > MAX_PACKETS {
                let k = self.packets.len() - MAX_PACKETS;
                self.packets.drain(..k);
                self.shown.retain(|i| *i >= k);
                for i in &mut self.shown {
                    *i -= k;
                }
            }
        }
        let err = self.capture.as_ref().map(|c| c.error()).unwrap_or_default();
        if !err.is_empty() {
            app.toast(tr!("Capture interrompue : {0}", &err), Tag::Err);
            self.stop(app);
        }
    }

    fn stats_line(&mut self) -> String {
        let n = self.packets.len();
        if n == 0 {
            return tr!("Prêt");
        }
        let now = Instant::now();
        let count = self.counter.load(Ordering::Relaxed);
        if self.rate_hist.back().map(|b| now.duration_since(b.0).as_millis() >= 200).unwrap_or(true) {
            self.rate_hist.push_back((now, count));
            while self.rate_hist.len() > 10 {
                self.rate_hist.pop_front();
            }
        }
        let (t_old, c_old) = self.rate_hist.front().copied().unwrap_or((now, count));
        let dt = now.duration_since(t_old).as_secs_f64();
        let rate = if dt > 0.0 && self.capture.is_some() { count.saturating_sub(c_old) as f64 / dt } else { 0.0 };
        let mut top: Vec<(&String, &usize)> = self.proto_count.iter().collect();
        top.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
        let top = top.iter().take(4).map(|(k, v)| format!("{k} {}%", *v * 100 / n)).collect::<Vec<_>>().join(" · ");
        let size = if self.bytes > 1_000_000 { tr!("{0:.1f} Mo", self.bytes as f64 / 1e6) } else { tr!("{0:.0f} ko", self.bytes as f64 / 1e3) };
        let state = if self.capture.is_some() { tr!("● capture") } else { tr!("arrêtée") };
        tr!("{0} · {1} paquet(s), {2} affiché(s) · {3} · {4:.0f} pkt/s · {5}", state, n, self.shown.len(), size, rate, top)
    }

    // ----------------------------------------------------------------- filtre
    fn apply_filter(&mut self, app: &mut App) {
        self.filter_edit = None;
        self.filter_applied = self.filter_text.clone();
        match cap::compile_filter(&self.filter_text) {
            Ok(f) => {
                self.filter = f;
                self.filter_bad = false;
            }
            Err(e) => {
                self.filter_bad = true;
                app.toast(e, Tag::Warn);
                return;
            }
        }
        self.shown = self.packets.iter().enumerate().filter(|(_, p)| self.filter.matches(p)).map(|(i, _)| i).collect();
    }

    fn set_filter(&mut self, app: &mut App, expr: &str) {
        self.filter_text = expr.to_string();
        self.apply_filter(app);
    }

    // ---------------------------------------------------------------- détails
    fn select(&mut self, idx: usize) {
        let Some(p) = self.packets.get(idx) else { return };
        self.selected = Some(p.no);
        self.detail_out.clear();
        let secs = p.ts.floor();
        let ms = ((p.ts - secs) * 1000.0) as i64;
        let hms = chrono::DateTime::from_timestamp(secs as i64, 0)
            .map(|d| d.with_timezone(&chrono::Local).format("%H:%M:%S").to_string())
            .unwrap_or_default();
        self.detail_out.write(tr!("Paquet n°{0} · {1}.{2:03d} · {3} octets", p.no, hms, ms, p.length), Tag::Accent);
        for (k, v) in &p.details {
            self.detail_out.write(format!("{k:<16} {v}"), Tag::None);
        }
        self.hex_out.clear();
        let n = p.raw.len().min(2048);
        let mut h = cap::hexdump(&p.raw[..n]);
        if p.raw.len() > 2048 {
            h += "\n…";
        }
        self.hex_out.write(h, Tag::None);
        self.detail_out.scroll_to_top();
        self.hex_out.scroll_to_top();
    }

    fn row_text(&self, idx: usize) -> String {
        let p = &self.packets[idx];
        let rel = p.ts - self.t0.unwrap_or(p.ts);
        format!("{}\t{rel:.3}\t{}\t{}\t{}\t{}\t{}", p.no, p.src, p.dst, p.proto, p.length, p.info)
    }

    // ------------------------------------------------------------------ vue
    pub fn show(&mut self, app: &mut App, ui: &mut Ui) {
        self.drain(app);
        if let Some(t) = self.filter_edit {
            if t.elapsed().as_millis() >= 300 {
                self.apply_filter(app);
            }
        }
        let p = pal(ui);
        label(ui, tr!("Capture de paquets"), f_h2(), p.text);
        label_wrap(
            ui,
            tr!("Trafic IPv4 de la carte (droits administrateur requis) · ouverture de fichiers .pcap/.pcapng · export pour Wireshark"),
            f_small(),
            p.muted,
        );
        ui.add_space(8.0);

        // ------------------------------------------------ barre d'outils
        let cands = Self::candidates(app);
        let names: Vec<String> = if cands.is_empty() { vec![tr!("Aucune carte avec IP")] } else { cands.iter().map(|c| c.0.clone()).collect() };
        if self.capture.is_none() && !names.contains(&self.iface) {
            let sel = app.selected().map(|a| a.guid.clone());
            self.iface = cands.iter().find(|c| Some(&c.1) == sel.as_ref()).map(|c| c.0.clone()).unwrap_or_else(|| names[0].clone());
        }
        let mut todo: Vec<Box<dyn FnOnce(&mut CaptureView, &mut App)>> = Vec::new();
        ui.horizontal(|ui| {
            label(ui, tr!("Carte"), f_small(), p.muted);
            ui.add_enabled_ui(self.capture.is_none(), |ui| {
                if let Some(v) = combo(ui, "cap-iface", &self.iface.clone(), &names, 260.0) {
                    self.iface = v;
                }
            });
            ui.add_space(4.0);
            let running = self.capture.is_some();
            if Btn::primary(tr!("▶ Capturer")).width(110.0).enabled(!running).show(ui).clicked() {
                todo.push(Box::new(|s, a| s.start(a)));
            }
            if Btn::danger(tr!("■ Arrêter")).width(90.0).enabled(running).show(ui).clicked() {
                todo.push(Box::new(|s, a| s.stop(a)));
            }
            if Btn::ghost(tr!("Effacer")).show(ui).clicked() {
                todo.push(Box::new(|s, _| s.clear()));
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if Btn::new(tr!("Wireshark")).show(ui).clicked() {
                    todo.push(Box::new(|s, a| s.open_wireshark(a)));
                }
                if Btn::new(tr!("Exporter")).show(ui).clicked() {
                    todo.push(Box::new(|s, a| s.export(a)));
                }
                if Btn::new(tr!("Ouvrir…")).show(ui).clicked() {
                    todo.push(Box::new(|s, a| s.open_file(a)));
                }
                if Btn::new(tr!("Statistiques")).show(ui).clicked() {
                    todo.push(Box::new(|s, a| s.show_stats(a)));
                }
            });
        });
        ui.add_space(6.0);

        // ------------------------------------------------ filtre
        let filter_id = egui::Id::new("cap-filter");
        if ui.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::F)) {
            ui.memory_mut(|m| m.request_focus(filter_id));
        }
        ui.horizontal(|ui| {
            label(ui, tr!("Filtre"), f_small(), p.muted);
            let w = (ui.available_width() - 200.0).max(200.0);
            let r = ui.add(
                egui::TextEdit::singleline(&mut self.filter_text)
                    .id(filter_id)
                    .hint_text(tr!("ex. tcp port 443 · dns or icmp · host 192.168.1.1 · not arp · texte libre   (Ctrl+F)"))
                    .desired_width(w)
                    .margin(Margin::symmetric(8, 7))
                    .font(f_body()),
            );
            mark_invalid(ui, &r, self.filter_bad);
            if r.changed() {
                self.filter_edit = Some(Instant::now());
            }
            if r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                todo.push(Box::new(|s, a| s.set_filter(a, "")));
            }
            if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                todo.push(Box::new(|s, a| s.apply_filter(a)));
            }
            if Btn::ghost("?").width(32.0).show(ui).clicked() {
                app.text_window = Some(TextWindow {
                    title: tr!("Syntaxe du filtre"),
                    text: crate::i18n::t(cap::FILTER_HELP),
                    size: egui::vec2(640.0, 460.0),
                });
            }
            switch(ui, &mut self.autoscroll, tr!("Défilement auto"), true);
        });
        ui.horizontal(|ui| {
            ui.add_space(40.0);
            ui.spacing_mut().item_spacing.x = 2.0;
            for (t, expr) in [
                (tr!("Tout"), ""),
                ("TCP".to_string(), "tcp"),
                ("UDP".to_string(), "udp"),
                ("DNS".to_string(), "dns or mdns or llmnr"),
                ("ICMP".to_string(), "icmp"),
                (tr!("Web"), "port 80 or port 443 or port 8080"),
                ("ARP".to_string(), "arp"),
                (tr!("Erreurs"), "rst or unreachable or nxdomain"),
            ] {
                if Btn::ghost(t).small().height(24.0).show(ui).clicked() {
                    let e = expr.to_string();
                    todo.push(Box::new(move |s, a| s.set_filter(a, &e)));
                }
            }
            let stats = self.stats_line();
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                label(ui, stats, f_small(), if self.capture.is_some() { p.green } else { p.muted });
            });
        });
        ui.add_space(6.0);

        // ------------------------------------------------ détails (bas)
        let details_h = (ui.available_height() * 0.38).max(150.0);
        egui::TopBottomPanel::bottom("cap-details").exact_height(details_h).resizable(false).show_separator_line(false).frame(Frame::new()).show_inside(
            ui,
            |ui| {
                ui.add_space(8.0);
                let h = ui.available_height();
                let w = ui.available_width();
                ui.horizontal_top(|ui| {
                    ui.allocate_ui(egui::vec2(w * 0.4 - 4.0, h), |ui| self.detail_out.show(ui, "cap-detail", Some(h), f_mono_small()));
                    ui.allocate_ui(egui::vec2(ui.available_width(), h), |ui| self.hex_out.show(ui, "cap-hex", Some(h), f_mono_small()));
                });
            },
        );

        // ------------------------------------------------ tableau
        let mut action: Option<RowAction> = None;
        let mut clicked: Option<usize> = None;
        egui::CentralPanel::default().frame(Frame::new()).show_inside(ui, |ui| {
            Frame::new().fill(p.surface2).stroke(Stroke::new(1.0_f32, p.border)).corner_radius(10).inner_margin(Margin::same(6)).show(ui, |ui| {
                ui.set_min_size(ui.available_size());
                let h = ui.available_height();
                let cols = ["N°".to_string(), tr!("Temps"), tr!("Source"), tr!("Destination"), tr!("Proto"), tr!("Long."), tr!("Info")];
                TableBuilder::new(ui)
                    .id_salt("cap-table")
                    .striped(true)
                    .sense(Sense::click())
                    .auto_shrink([false, false])
                    .max_scroll_height(h)
                    .stick_to_bottom(self.autoscroll)
                    .column(Column::initial(60.0).resizable(true))
                    .column(Column::initial(80.0).resizable(true))
                    .column(Column::initial(130.0).resizable(true))
                    .column(Column::initial(130.0).resizable(true))
                    .column(Column::initial(70.0).resizable(true))
                    .column(Column::initial(60.0).resizable(true))
                    .column(Column::remainder().at_least(200.0))
                    .header(24.0, |mut hdr| {
                        for c in cols {
                            hdr.col(|ui| {
                                label(ui, c, f_small_bold(), p.muted);
                            });
                        }
                    })
                    .body(|body| {
                        body.rows(21.0, self.shown.len(), |mut row| {
                            let idx = self.shown[row.index()];
                            let pk = &self.packets[idx];
                            row.set_selected(self.selected == Some(pk.no));
                            let color = color_of(pk, p);
                            let rel = pk.ts - self.t0.unwrap_or(pk.ts);
                            let cells = [
                                pk.no.to_string(),
                                format!("{rel:.3}"),
                                pk.src.clone(),
                                pk.dst.clone(),
                                pk.proto.clone(),
                                pk.length.to_string(),
                                pk.info.clone(),
                            ];
                            for (c, v) in cells.into_iter().enumerate() {
                                row.col(|ui| {
                                    let layout = match c {
                                        0 | 1 => egui::Layout::right_to_left(egui::Align::Center),
                                        4 | 5 => egui::Layout::centered_and_justified(egui::Direction::LeftToRight),
                                        _ => egui::Layout::left_to_right(egui::Align::Center),
                                    };
                                    ui.with_layout(layout, |ui| {
                                        let font = if c == 6 { f_small() } else { f_mono_small() };
                                        ui.add(egui::Label::new(txt(v, font, color)).truncate().selectable(false));
                                    });
                                });
                            }
                            let resp = row.response();
                            if resp.clicked() || resp.secondary_clicked() {
                                clicked = Some(idx);
                            }
                            resp.context_menu(|ui| {
                                let mut items = vec![
                                    (tr!("Filtrer sur {0}", &pk.src), Some(RowAction::Filter(format!("host {}", pk.src)))),
                                    (tr!("Filtrer sur {0}", &pk.dst), Some(RowAction::Filter(format!("host {}", pk.dst)))),
                                ];
                                if let (Some(sp), Some(dp)) = (pk.sport, pk.dport) {
                                    items.push((
                                        tr!("Filtrer cette conversation ({0} ↔ {1})", sp, dp),
                                        Some(RowAction::Filter(format!("host {} host {} port {sp} port {dp}", pk.src, pk.dst))),
                                    ));
                                }
                                items.push((String::new(), None));
                                items.push((tr!("Copier la ligne"), Some(RowAction::CopyLine(idx))));
                                items.push((tr!("Copier le hexdump"), Some(RowAction::CopyHex(idx))));
                                for (t, a) in items {
                                    match a {
                                        None => {
                                            ui.separator();
                                        }
                                        Some(a) => {
                                            if ui.button(t).clicked() {
                                                action = Some(a);
                                                ui.close_menu();
                                            }
                                        }
                                    }
                                }
                            });
                        });
                    });
            });
        });

        if let Some(i) = clicked {
            self.select(i);
        }
        match action {
            Some(RowAction::Filter(e)) => self.set_filter(app, &e),
            Some(RowAction::CopyLine(i)) => {
                let t = self.row_text(i);
                app.copy(&t, false);
            }
            Some(RowAction::CopyHex(i)) => {
                let h = cap::hexdump(&self.packets[i].raw);
                app.copy(&h, true);
                app.toast(tr!("Copié"), Tag::Ok);
            }
            None => {}
        }
        for f in todo {
            f(self, app);
        }
    }

    // ---------------------------------------------------------------- fichiers
    fn open_file(&mut self, app: &mut App) {
        let Some(path) = rfd::FileDialog::new()
            .set_title(tr!("Ouvrir une capture"))
            .add_filter(tr!("Captures"), &["pcap", "pcapng", "cap"])
            .add_filter(tr!("Tous les fichiers"), &["*"])
            .pick_file()
        else {
            return;
        };
        if self.packets.is_empty() {
            self.load_file(app, path);
        } else {
            let n = self.packets.len();
            app.confirm(
                tr!("Remplacer les paquets affichés ?"),
                tr!("{0} paquet(s) en mémoire seront remplacés.", n),
                tr!("Ouvrir"),
                Kind::Primary,
                "",
                move |a| {
                    let mut c = std::mem::take(&mut a.tools.capture);
                    c.load_file(a, path);
                    a.tools.capture = c;
                },
            );
        }
    }

    fn load_file(&mut self, app: &mut App, path: PathBuf) {
        self.stop(app);
        let fname = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let p2 = path.clone();
        app.bg(
            Some(tr!("Lecture de {0}…", &fname)),
            move || -> Result<(Vec<Packet>, usize), String> {
                let rows = cap::read_capture_file(&p2)?;
                let truncated = rows.len().saturating_sub(MAX_PACKETS);
                let pkts = rows
                    .into_iter()
                    .take(MAX_PACKETS)
                    .enumerate()
                    .map(|(i, (ts, lt, fr))| cap::decode_frame(&fr, lt, i as u64 + 1, Some(ts)))
                    .collect();
                Ok((pkts, truncated))
            },
            move |a, res| match res {
                Err(e) => a.toast(tr!("Lecture impossible : {0}", e), Tag::Err),
                Ok((pkts, truncated)) => {
                    let c = &mut a.tools.capture;
                    c.clear();
                    if pkts.is_empty() {
                        a.toast(tr!("Fichier vide"), Tag::Warn);
                        return;
                    }
                    let n = pkts.len();
                    c.load_packets(pkts);
                    let mut c = std::mem::take(&mut a.tools.capture);
                    c.apply_filter(a);
                    a.tools.capture = c;
                    let mut msg = tr!("{0} paquet(s) chargé(s) depuis {1}", n, &fname);
                    if truncated > 0 {
                        msg += &tr!(" ({0} ignoré(s) au-delà de {1})", truncated, MAX_PACKETS);
                    }
                    a.toast(msg.clone(), if truncated > 0 { Tag::Warn } else { Tag::Ok });
                    a.log(msg, Tag::None);
                }
            },
        );
    }

    /// Affiche une liste de paquets déjà décodés (fichier ouvert).
    fn load_packets(&mut self, pkts: Vec<Packet>) {
        self.t0 = pkts.first().map(|p| p.ts);
        self.counter.store(pkts.len() as u64, Ordering::Relaxed);
        for p in &pkts {
            self.bytes += p.length;
            *self.proto_count.entry(p.proto.clone()).or_default() += 1;
        }
        self.packets = pkts;
    }

    fn show_stats(&mut self, app: &mut App) {
        if self.shown.is_empty() {
            app.toast(tr!("Aucun paquet à analyser"), Tag::Warn);
            return;
        }
        let st = cap::statistics(self.shown.iter().map(|i| &self.packets[*i]));
        let hb = |b: usize| cap::human_bytes(b as f64);
        let flt = self.filter_applied.trim();
        let mut head = tr!("{0} paquet(s) affiché(s) · {1}", st.packets, hb(st.bytes));
        if !flt.is_empty() {
            head += &tr!(" · filtre : {0}", flt);
        }
        let mut lines = vec![head, String::new(), "PROTOCOLES".to_string(), format!("  {:<14}{:>9}{:>12}{:>8}", "Protocole", "Paquets", "Octets", "Part")];
        for (name, n, b) in st.protocols.iter().take(15) {
            lines.push(format!("  {name:<14}{n:>9}{:>12}{:>7.0}%", hb(*b), *b as f64 * 100.0 / st.bytes.max(1) as f64));
        }
        lines.extend([String::new(), tr!("CONVERSATIONS (top 20)"), format!("  {:<28}{:<28}{:>9}{:>12}", "Adresse A", "Adresse B", "Paquets", "Octets")]);
        for ((a, b), n, by) in st.conversations.iter().take(20) {
            lines.push(format!("  {a:<28}{b:<28}{n:>9}{:>12}", hb(*by)));
        }
        lines.extend([String::new(), tr!("MACHINES (top 20)"), format!("  {:<40}{:>9}{:>12}", "Adresse", "Paquets", "Octets")]);
        for (h, n, by) in st.hosts.iter().take(20) {
            lines.push(format!("  {h:<40}{n:>9}{:>12}", hb(*by)));
        }
        app.text_window = Some(TextWindow { title: tr!("Statistiques de capture"), text: lines.join("\n"), size: egui::vec2(820.0, 560.0) });
    }

    // ------------------------------------------------------------ Wireshark
    fn export(&mut self, app: &mut App) {
        if self.shown.is_empty() {
            app.toast(tr!("Aucun paquet à exporter"), Tag::Warn);
            return;
        }
        let Some(path) = rfd::FileDialog::new()
            .set_title(tr!("Exporter la capture"))
            .set_file_name(format!("capture-{}.pcap", chrono::Local::now().format("%Y%m%d-%H%M%S")))
            .add_filter(tr!("Capture pcap"), &["pcap"])
            .save_file()
        else {
            return;
        };
        let rows = self.shown.iter().map(|i| &self.packets[*i]);
        match cap::write_pcap(&path, rows) {
            Err(e) => app.toast(tr!("Erreur : {0}", e.to_string()), Tag::Err),
            Ok(n) => {
                let skipped = self.shown.len() - n;
                let note = if skipped > 0 { tr!(" — {0} trame(s) non IPv4 ignorée(s)", skipped) } else { String::new() };
                let fname = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                app.toast(tr!("{0} paquet(s) exporté(s) vers {1}{2}", n, fname, &note), if skipped > 0 { Tag::Warn } else { Tag::Ok });
                app.log(tr!("Capture exportée : {0} ({1} paquets){2}", path.display(), n, note), Tag::None);
                if let Some(exe) = cap::find_wireshark() {
                    app.confirm(
                        tr!("Ouvrir dans Wireshark ?"),
                        tr!("{0} paquet(s) exporté(s). Ouvrir le fichier dans Wireshark ?", n),
                        tr!("Ouvrir"),
                        Kind::Primary,
                        "",
                        move |_| {
                            let _ = cap::launch_wireshark(&exe, None, Some(&path));
                        },
                    );
                }
            }
        }
    }

    fn open_wireshark(&mut self, app: &mut App) {
        let Some(exe) = cap::find_wireshark() else {
            app.confirm(
                tr!("Wireshark n'est pas installé"),
                tr!("Wireshark (avec Npcap) permet une capture complète : Ethernet, ARP, VLAN, Wi-Fi… Ouvrir la page de téléchargement ?"),
                tr!("Télécharger"),
                Kind::Primary,
                "",
                |_| {
                    exec::shell_open("https://www.wireshark.org/download.html");
                },
            );
            return;
        };
        let target = self
            .current(app)
            .and_then(|c| app.adapters.iter().find(|a| a.guid == c.1).cloned())
            .or_else(|| app.selected().cloned());
        match target {
            None => {
                let _ = cap::launch_wireshark(&exe, None, None);
            }
            Some(a) => match cap::launch_wireshark(&exe, Some(&a.guid), None) {
                Ok(()) => {
                    app.toast(tr!("Wireshark lancé en capture sur {0}", &a.name), Tag::Ok);
                    app.log(tr!("Wireshark lancé sur {0} ({1})", &a.name, cap::npcap_interface(&a.guid)), Tag::None);
                }
                Err(e) => app.toast(tr!("Erreur : {0}", e.to_string()), Tag::Err),
            },
        }
    }
}
