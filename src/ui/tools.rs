//! Onglet Outils : ping, traceroute, scan réseau, ports, capture, DNS, calculatrice, commandes système.

use std::net::Ipv4Addr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{self, Frame, Margin, Sense, Stroke, Ui};
use egui_extras::{Column, TableBuilder};

use super::app::{App, Bus};
use super::capture_view::CaptureView;
use super::*;
use crate::ipv4::Net;
use crate::{exec, nettools as nt, tr};

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Section {
    #[default]
    Ping,
    Trace,
    Scan,
    Ports,
    Capture,
    Dns,
    Calc,
    System,
}

fn sections() -> Vec<(Section, String)> {
    vec![
        (Section::Ping, tr!("Ping")),
        (Section::Trace, tr!("Traceroute")),
        (Section::Scan, tr!("Scan réseau")),
        (Section::Ports, tr!("Ports")),
        (Section::Capture, tr!("Capture")),
        (Section::Dns, "DNS".into()),
        (Section::Calc, tr!("Calcul IP")),
        (Section::System, tr!("Système")),
    ]
}

#[derive(Clone)]
struct ScanRow {
    ip: Ipv4Addr,
    name: String,
    mac: String,
    vendor: String,
    rtt: Option<u32>,
    via: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Out {
    Dns,
    Sys,
}

#[derive(Clone, Copy)]
enum ScanAction {
    Ping,
    Ports,
    Trace,
    Http,
    Https,
    Rdp,
    Smb,
    CopyIp,
    CopyMac,
    CopyAll,
}

pub struct ToolsView {
    section: Section,
    // ping
    ping_host: String,
    ping_count: String,
    ping_cont: bool,
    ping_size: String,
    ping_running: bool,
    ping_gen: u64,
    ping_stop: Arc<AtomicBool>,
    ping_out: Console,
    ping_sent: usize,
    ping_recv: usize,
    ping_rtts: Vec<u32>,
    // traceroute
    tr_host: String,
    tr_resolve: bool,
    tr_max: String,
    tr_running: bool,
    tr_gen: u64,
    tr_stop: Arc<AtomicBool>,
    tr_out: Console,
    // scan
    scan_net: String,
    scan_names: bool,
    scan_arp: bool,
    scan_running: bool,
    scan_gen: u64,
    scan_stop: Arc<AtomicBool>,
    scan_done: Arc<AtomicUsize>,
    scan_total: usize,
    scan_rows: Vec<ScanRow>,
    scan_sort: (usize, bool),
    scan_sel: Option<Ipv4Addr>,
    scan_info: String,
    scan_t0: Instant,
    // ports
    port_host: String,
    port_spec: String,
    port_running: bool,
    port_gen: u64,
    port_stop: Arc<AtomicBool>,
    port_done: Arc<AtomicUsize>,
    port_total: usize,
    port_found: usize,
    port_info: String,
    port_out: Console,
    // dns
    dns_name: String,
    dns_server: String,
    dns_out: Console,
    // calc
    calc_ip: String,
    calc_mask: String,
    // système
    sys_out: Console,
    out_gen: [u64; 2],
    pub capture: CaptureView,
}

impl Default for ToolsView {
    fn default() -> Self {
        ToolsView {
            section: Section::Ping,
            ping_host: String::new(),
            ping_count: "4".into(),
            ping_cont: false,
            ping_size: "32".into(),
            ping_running: false,
            ping_gen: 0,
            ping_stop: Arc::default(),
            ping_out: Console::default(),
            ping_sent: 0,
            ping_recv: 0,
            ping_rtts: Vec::new(),
            tr_host: "8.8.8.8".into(),
            tr_resolve: false,
            tr_max: "30".into(),
            tr_running: false,
            tr_gen: 0,
            tr_stop: Arc::default(),
            tr_out: Console::default(),
            scan_net: String::new(),
            scan_names: true,
            scan_arp: true,
            scan_running: false,
            scan_gen: 0,
            scan_stop: Arc::default(),
            scan_done: Arc::default(),
            scan_total: 0,
            scan_rows: Vec::new(),
            scan_sort: (0, false),
            scan_sel: None,
            scan_info: String::new(),
            scan_t0: Instant::now(),
            port_host: String::new(),
            port_spec: "21,22,23,80,443,445,3389,8080".into(),
            port_running: false,
            port_gen: 0,
            port_stop: Arc::default(),
            port_done: Arc::default(),
            port_total: 0,
            port_found: 0,
            port_info: String::new(),
            port_out: Console::default(),
            dns_name: String::new(),
            dns_server: String::new(),
            dns_out: Console::default(),
            calc_ip: "192.168.1.0/24".into(),
            calc_mask: String::new(),
            sys_out: Console::default(),
            out_gen: [0, 0],
            capture: CaptureView::default(),
        }
    }
}

fn enter_pressed(ui: &Ui, r: &egui::Response) -> bool {
    r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))
}

fn header(ui: &mut Ui, title: impl Into<String>, subtitle: impl Into<String>) {
    let p = pal(ui);
    label(ui, title, f_h2(), p.text);
    label_wrap(ui, subtitle, f_small(), p.muted);
    ui.add_space(8.0);
}

fn small(ui: &mut Ui, s: impl Into<String>) {
    let c = pal(ui).muted;
    label(ui, s, f_small(), c);
}

fn chip(ui: &mut Ui, s: impl Into<String>) -> bool {
    Btn::ghost(s).small().height(26.0).show(ui).clicked()
}

fn progress(ui: &mut Ui, frac: f32, info: &str) {
    let p = pal(ui);
    ui.horizontal(|ui| {
        let w = (ui.available_width() - 250.0).max(100.0);
        ui.add(egui::ProgressBar::new(frac.clamp(0.0, 1.0)).desired_width(w).desired_height(8.0).fill(p.accent).corner_radius(4));
        ui.add_space(10.0);
        label(ui, info, f_small(), p.muted);
    });
    ui.add_space(6.0);
}

impl ToolsView {
    pub fn needs_tick(&self) -> bool {
        self.scan_running || self.port_running || self.capture.needs_tick()
    }

    pub fn shutdown(&mut self) {
        for s in [&self.ping_stop, &self.tr_stop, &self.scan_stop, &self.port_stop] {
            s.store(true, Ordering::Relaxed);
        }
        self.capture.shutdown();
    }

    pub fn show(&mut self, app: &mut App, ui: &mut Ui) {
        let secs = sections();
        let names: Vec<String> = secs.iter().map(|s| s.1.clone()).collect();
        let cur = secs.iter().find(|s| s.0 == self.section).map(|s| s.1.clone()).unwrap_or_default();
        if let Some(n) = segmented(ui, &cur, &names, f_body(), 32.0) {
            if let Some(s) = secs.iter().find(|s| s.1 == n) {
                self.section = s.0;
            }
        }
        ui.add_space(10.0);
        let dark = ui.visuals().dark_mode;
        card_frame(dark).inner_margin(Margin { left: 18, right: 18, top: 16, bottom: 18 }).show(ui, |ui| {
            ui.set_min_size(ui.available_size());
            match self.section {
                Section::Ping => self.ping_ui(app, ui),
                Section::Trace => self.trace_ui(app, ui),
                Section::Scan => self.scan_ui(app, ui),
                Section::Ports => self.ports_ui(app, ui),
                Section::Capture => self.capture.show(app, ui),
                Section::Dns => self.dns_ui(app, ui),
                Section::Calc => self.calc_ui(app, ui),
                Section::System => self.system_ui(app, ui),
            }
        });
    }

    // ------------------------------------------------------------------ utils
    fn default_target(app: &App) -> String {
        app.selected().and_then(|a| a.gateways.first().cloned()).unwrap_or_else(|| "8.8.8.8".into())
    }

    fn default_network(app: &App) -> String {
        if let Some(p) = app.selected().and_then(|a| a.primary_ip().cloned()) {
            if !p.ip.starts_with("169.254.") {
                if let Ok(ip) = p.ip.parse::<Ipv4Addr>() {
                    let n = Net::new(ip, p.prefix.max(20));
                    return format!("{}/{}", n.network(), n.prefix);
                }
            }
        }
        "192.168.1.0/24".into()
    }

    // =================================================================== PING
    fn ping_ui(&mut self, app: &mut App, ui: &mut Ui) {
        let p = pal(ui);
        header(ui, tr!("Ping"), tr!("Test de joignabilité ICMP (natif, sans console)"));
        let mut start = false;
        ui.horizontal(|ui| {
            let r = entry(ui, &mut self.ping_host, &tr!("hôte ou IP"), 220.0);
            start |= enter_pressed(ui, &r);
            small(ui, tr!("  Nombre"));
            ui.add_enabled_ui(!self.ping_cont, |ui| entry(ui, &mut self.ping_count, "", 56.0));
            ui.add_space(6.0);
            switch(ui, &mut self.ping_cont, tr!("Continu"), true);
            small(ui, tr!("  Taille"));
            entry(ui, &mut self.ping_size, "", 60.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if Btn::danger(tr!("■ Stop")).width(80.0).enabled(self.ping_running).show(ui).clicked() {
                    self.ping_stop.store(true, Ordering::Relaxed);
                }
                if Btn::primary(tr!("▶ Lancer")).width(100.0).enabled(!self.ping_running).show(ui).clicked() {
                    start = true;
                }
            });
        });
        ui.add_space(4.0);
        let mut quick: Option<Option<String>> = None;
        ui.horizontal(|ui| {
            small(ui, tr!("Raccourcis :"));
            let sel = app.selected();
            let gw = sel.and_then(|a| a.gateways.first().cloned());
            let dns = sel.and_then(|a| a.dns.first().cloned());
            if chip(ui, tr!("Passerelle")) {
                quick = Some(gw);
            }
            if chip(ui, "DNS") {
                quick = Some(dns);
            }
            for (t, h) in [("1.1.1.1", "1.1.1.1"), ("8.8.8.8", "8.8.8.8"), ("localhost", "127.0.0.1")] {
                if chip(ui, t) {
                    quick = Some(Some(h.to_string()));
                }
            }
        });
        if let Some(q) = quick {
            match q {
                Some(h) => {
                    self.ping_host = h;
                    start = true;
                }
                None => app.toast(tr!("Aucune adresse correspondante sur la carte sélectionnée"), Tag::Warn),
            }
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let loss = if self.ping_sent > 0 { 100.0 * (self.ping_sent - self.ping_recv) as f64 / self.ping_sent as f64 } else { 0.0 };
            let rtt = if self.ping_rtts.is_empty() {
                "—".to_string()
            } else {
                let (mn, mx) = (self.ping_rtts.iter().min().unwrap(), self.ping_rtts.iter().max().unwrap());
                let avg = self.ping_rtts.iter().map(|v| *v as f64).sum::<f64>() / self.ping_rtts.len() as f64;
                tr!("{0} / {1:.0f} / {2} ms", *mn, avg, *mx)
            };
            let some = self.ping_sent > 0;
            let boxes = [
                (tr!("Envoyés"), if some { self.ping_sent.to_string() } else { "—".into() }, p.text),
                (tr!("Reçus"), if some { self.ping_recv.to_string() } else { "—".into() }, p.text),
                (tr!("Perte"), if some { tr!("{0:.0f} %", loss) } else { "—".into() }, if !some { p.text } else if loss == 0.0 { p.green } else { p.red }),
                (tr!("Min / Moy / Max"), rtt, p.text),
            ];
            for (k, v, c) in boxes {
                Frame::new().fill(p.surface2).corner_radius(8).inner_margin(Margin::symmetric(12, 6)).show(ui, |ui| {
                    ui.set_min_width(90.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        label(ui, k, f_small(), p.muted);
                        label(ui, v, f_h3(), c);
                    });
                });
            }
        });
        ui.add_space(8.0);
        self.ping_out.show(ui, "ping-out", None, f_mono());
        if start {
            self.ping_start(app);
        }
    }

    pub fn ping_target(&mut self, app: &mut App, host: &str) {
        self.section = Section::Ping;
        self.ping_host = host.to_string();
        self.ping_start(app);
    }

    fn ping_start(&mut self, app: &mut App) {
        let host = {
            let h = self.ping_host.trim().to_string();
            if h.is_empty() { Self::default_target(app) } else { h }
        };
        self.ping_host = host.clone();
        let count = if self.ping_cont {
            Some(0)
        } else {
            let c = self.ping_count.trim();
            if c.is_empty() { Some(4) } else { c.parse::<u64>().ok().map(|v| v.max(1)) }
        };
        let size = {
            let s = self.ping_size.trim();
            if s.is_empty() { Some(32) } else { s.parse::<usize>().ok().map(|v| v.min(65500)) }
        };
        let (Some(count), Some(size)) = (count, size) else {
            app.toast(tr!("Nombre ou taille invalide"), Tag::Err);
            return;
        };
        self.ping_stop.store(true, Ordering::Relaxed);
        self.ping_gen += 1;
        let gen = self.ping_gen;
        let stop = Arc::new(AtomicBool::new(false));
        self.ping_stop = stop.clone();
        self.ping_running = true;
        self.ping_out.clear();
        self.ping_sent = 0;
        self.ping_recv = 0;
        self.ping_rtts.clear();
        let bus = app.bus.clone();
        std::thread::spawn(move || {
            let out = |text: String, tag: Tag| {
                bus.ui(move |a| {
                    if a.tools.ping_gen == gen {
                        a.tools.ping_out.write(text, tag)
                    }
                })
            };
            let finish = || {
                bus.ui(move |a| {
                    if a.tools.ping_gen == gen {
                        a.tools.ping_running = false
                    }
                })
            };
            let Some(ip) = nt::resolve_v4(&host) else {
                out(tr!("Hôte introuvable : {0}", &host), Tag::Err);
                finish();
                return;
            };
            out(tr!("Ping {0} [{1}] avec {2} octets :", &host, ip.to_string(), size), Tag::Accent);
            let (mut sent, mut recv, mut rtts) = (0usize, 0usize, Vec::<u32>::new());
            let mut i = 0u64;
            while !stop.load(Ordering::Relaxed) && (count == 0 || i < count) {
                i += 1;
                let t0 = Instant::now();
                let r = nt::ping_ip(ip, 1000, size, 128);
                sent += 1;
                if r.ok {
                    recv += 1;
                    rtts.push(r.rtt.unwrap_or(0));
                    out(
                        tr!("  #{0:<4} Réponse de {1} : temps={2} ms  TTL={3}", i, &r.reply_from, r.rtt.unwrap_or(0), r.ttl.unwrap_or(0)),
                        Tag::Ok,
                    );
                } else {
                    let src = if !r.reply_from.is_empty() && r.reply_from != ip.to_string() { tr!(" (de {0})", &r.reply_from) } else { String::new() };
                    out(format!("  #{i:<4} {}{src}", r.error), Tag::Err);
                }
                let snapshot = rtts.clone();
                bus.ui(move |a| {
                    if a.tools.ping_gen == gen {
                        a.tools.ping_sent = sent;
                        a.tools.ping_recv = recv;
                        a.tools.ping_rtts = snapshot;
                    }
                });
                if count == 0 || i < count {
                    while t0.elapsed() < Duration::from_secs(1) && !stop.load(Ordering::Relaxed) {
                        std::thread::sleep(Duration::from_millis(25));
                    }
                }
            }
            let loss = if sent > 0 { 100.0 * (sent - recv) as f64 / sent as f64 } else { 0.0 };
            let mut summary = tr!("Terminé : {0} envoyés, {1} reçus, {2:.0f}% de perte", sent, recv, loss);
            if !rtts.is_empty() {
                let avg = rtts.iter().map(|v| *v as f64).sum::<f64>() / rtts.len() as f64;
                summary += &tr!(" · min {0} / moy {1:.0f} / max {2} ms", *rtts.iter().min().unwrap(), avg, *rtts.iter().max().unwrap());
            }
            out(summary, Tag::Muted);
            finish();
        });
    }

    // ============================================================= TRACEROUTE
    fn trace_ui(&mut self, app: &mut App, ui: &mut Ui) {
        header(ui, tr!("Traceroute"), tr!("Chemin réseau saut par saut (3 sondes ICMP par saut)"));
        let mut start = false;
        ui.horizontal(|ui| {
            let r = entry(ui, &mut self.tr_host, &tr!("hôte ou IP"), 240.0);
            start |= enter_pressed(ui, &r);
            ui.add_space(6.0);
            switch(ui, &mut self.tr_resolve, tr!("Résoudre les noms"), true);
            small(ui, tr!("  Sauts max"));
            entry(ui, &mut self.tr_max, "", 50.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if Btn::danger(tr!("■ Stop")).width(80.0).enabled(self.tr_running).show(ui).clicked() {
                    self.tr_stop.store(true, Ordering::Relaxed);
                }
                if Btn::primary(tr!("▶ Lancer")).width(100.0).enabled(!self.tr_running).show(ui).clicked() {
                    start = true;
                }
            });
        });
        ui.add_space(8.0);
        self.tr_out.show(ui, "trace-out", None, f_mono());
        if start && !self.tr_running {
            self.trace_start(app);
        }
    }

    fn trace_start(&mut self, app: &mut App) {
        let host = self.tr_host.trim().to_string();
        if host.is_empty() {
            return;
        }
        let max_hops: u8 = self.tr_max.trim().parse::<u32>().map(|v| v.clamp(1, 64) as u8).unwrap_or(30);
        self.tr_gen += 1;
        let gen = self.tr_gen;
        let stop = Arc::new(AtomicBool::new(false));
        self.tr_stop = stop.clone();
        self.tr_running = true;
        self.tr_out.clear();
        let resolve = self.tr_resolve;
        let bus = app.bus.clone();
        std::thread::spawn(move || {
            let out = |text: String, tag: Tag| {
                bus.ui(move |a| {
                    if a.tools.tr_gen == gen {
                        a.tools.tr_out.write(text, tag)
                    }
                })
            };
            let finish = || {
                bus.ui(move |a| {
                    if a.tools.tr_gen == gen {
                        a.tools.tr_running = false
                    }
                })
            };
            let Some(ip) = nt::resolve_v4(&host) else {
                out(tr!("Hôte introuvable : {0}", &host), Tag::Err);
                finish();
                return;
            };
            out(tr!("Itinéraire vers {0} [{1}], {2} sauts max :\n", &host, ip.to_string(), max_hops), Tag::Accent);
            out(tr!("{0:>4}  {1:>8} {2:>8} {3:>8}   Adresse", "Saut", "Sonde 1", "Sonde 2", "Sonde 3"), Tag::Muted);
            for ttl in 1..=max_hops {
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                let (mut times, mut hop, mut reached) = (Vec::new(), String::new(), false);
                for _ in 0..3 {
                    let r = nt::ping_ip(ip, 1500, 32, ttl);
                    if !r.reply_from.is_empty() {
                        hop = r.reply_from.clone();
                    }
                    if r.ok {
                        reached = true;
                        times.push(tr!("{0} ms", r.rtt.unwrap_or(0)));
                    } else if !r.reply_from.is_empty() {
                        times.push(match r.rtt {
                            Some(v) => tr!("{0} ms", v),
                            None => "<TTL>".into(),
                        });
                    } else {
                        times.push("*".into());
                    }
                }
                let name = if !hop.is_empty() && resolve { nt::reverse_dns(&hop) } else { String::new() };
                let addr = if !name.is_empty() {
                    format!("{name} [{hop}]")
                } else if !hop.is_empty() {
                    hop.clone()
                } else {
                    tr!("Délai d'attente dépassé")
                };
                let tag = if reached { Tag::Ok } else if hop.is_empty() { Tag::Err } else { Tag::None };
                out(format!("{ttl:>4}  {:>8} {:>8} {:>8}   {addr}", times[0], times[1], times[2]), tag);
                if reached {
                    break;
                }
            }
            out(if stop.load(Ordering::Relaxed) { tr!("\nInterrompu.") } else { tr!("\nTerminé.") }, Tag::Muted);
            finish();
        });
    }

    // ============================================================ SCAN RESEAU
    fn scan_ui(&mut self, app: &mut App, ui: &mut Ui) {
        let p = pal(ui);
        header(
            ui,
            tr!("Scan réseau"),
            tr!("Découverte des équipements (ICMP + ARP — détecte aussi les hôtes qui bloquent le ping sur le réseau local)"),
        );
        let mut start = false;
        ui.horizontal(|ui| {
            let r = entry(ui, &mut self.scan_net, &tr!("ex. 192.168.1.0/24"), 200.0);
            start |= enter_pressed(ui, &r);
            if chip(ui, tr!("Réseau de la carte")) {
                self.scan_net = Self::default_network(app);
            }
            ui.add_space(6.0);
            switch(ui, &mut self.scan_names, tr!("Noms"), true);
            switch(ui, &mut self.scan_arp, "ARP", true);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if Btn::danger(tr!("■ Stop")).width(80.0).enabled(self.scan_running).show(ui).clicked() {
                    self.scan_stop.store(true, Ordering::Relaxed);
                }
                if Btn::primary(tr!("▶ Scanner")).width(110.0).enabled(!self.scan_running).show(ui).clicked() {
                    start = true;
                }
            });
        });
        ui.add_space(6.0);
        let (frac, info) = if self.scan_running {
            let d = self.scan_done.load(Ordering::Relaxed);
            let t = self.scan_total.max(1);
            (d as f32 / t as f32, tr!("{0}/{1} testées · {2} trouvé(s)", d, self.scan_total, self.scan_rows.len()))
        } else if self.scan_info.is_empty() {
            (0.0, tr!("Prêt"))
        } else {
            (1.0, self.scan_info.clone())
        };
        progress(ui, frac, &info);

        let mut action: Option<(ScanAction, usize)> = None;
        let mut sort_click: Option<usize> = None;
        Frame::new().fill(p.surface2).stroke(Stroke::new(1.0_f32, p.border)).corner_radius(10).inner_margin(Margin::same(6)).show(ui, |ui| {
            ui.set_min_size(ui.available_size());
            let cols = [
                tr!("Adresse IP"),
                tr!("Nom d'hôte"),
                tr!("Adresse MAC"),
                tr!("Fabricant"),
                tr!("Latence"),
                tr!("Détecté par"),
            ];
            let h = ui.available_height();
            TableBuilder::new(ui)
                .id_salt("scan-table")
                .striped(true)
                .sense(Sense::click())
                .auto_shrink([false, false])
                .max_scroll_height(h)
                .column(Column::initial(130.0).resizable(true))
                .column(Column::remainder().at_least(160.0).resizable(true))
                .column(Column::initial(150.0).resizable(true))
                .column(Column::initial(190.0).resizable(true))
                .column(Column::initial(75.0).resizable(true))
                .column(Column::initial(100.0))
                .header(26.0, |mut hdr| {
                    for (i, c) in cols.iter().enumerate() {
                        hdr.col(|ui| {
                            let arrow = if self.scan_sort.0 == i { if self.scan_sort.1 { " ▼" } else { " ▲" } } else { "" };
                            let r = ui.add(egui::Label::new(txt(format!("{c}{arrow}"), f_small_bold(), p.muted)).sense(Sense::click()));
                            if r.clicked() {
                                sort_click = Some(i);
                            }
                        });
                    }
                })
                .body(|body| {
                    body.rows(24.0, self.scan_rows.len(), |mut row| {
                        let i = row.index();
                        let r = &self.scan_rows[i];
                        row.set_selected(self.scan_sel == Some(r.ip));
                        let rtt = r.rtt.map(|v| tr!("{0} ms", v)).unwrap_or("—".into());
                        let cells = [r.ip.to_string(), r.name.clone(), r.mac.clone(), r.vendor.clone(), rtt, r.via.clone()];
                        for (c, v) in cells.into_iter().enumerate() {
                            row.col(|ui| {
                                let font = if c == 0 || c == 2 { f_mono_small() } else { f_body() };
                                let layout = match c {
                                    4 => egui::Layout::right_to_left(egui::Align::Center),
                                    5 => egui::Layout::centered_and_justified(egui::Direction::LeftToRight),
                                    _ => egui::Layout::left_to_right(egui::Align::Center),
                                };
                                ui.with_layout(layout, |ui| {
                                    ui.add(egui::Label::new(txt(v, font, p.text)).truncate().selectable(false));
                                });
                            });
                        }
                        let resp = row.response();
                        if resp.clicked() || resp.secondary_clicked() {
                            self.scan_sel = Some(r.ip);
                        }
                        if resp.double_clicked() {
                            action = Some((ScanAction::Ping, i));
                        }
                        resp.context_menu(|ui| {
                            let items = [
                                (tr!("Ping"), ScanAction::Ping),
                                (tr!("Scanner les ports"), ScanAction::Ports),
                                (tr!("Traceroute"), ScanAction::Trace),
                                (String::new(), ScanAction::CopyAll),
                                (tr!("Ouvrir http://"), ScanAction::Http),
                                (tr!("Ouvrir https://"), ScanAction::Https),
                                (tr!("Bureau à distance (RDP)"), ScanAction::Rdp),
                                ("Explorer les partages (\\\\ip)".to_string(), ScanAction::Smb),
                                (String::new(), ScanAction::CopyAll),
                                (tr!("Copier l'IP"), ScanAction::CopyIp),
                                (tr!("Copier la MAC"), ScanAction::CopyMac),
                                (tr!("Copier tout le tableau"), ScanAction::CopyAll),
                            ];
                            for (t, a) in items {
                                if t.is_empty() {
                                    ui.separator();
                                } else if ui.button(t).clicked() {
                                    action = Some((a, i));
                                    ui.close_menu();
                                }
                            }
                        });
                    });
                });
        });
        if let Some(c) = sort_click {
            self.scan_sort = if self.scan_sort.0 == c { (c, !self.scan_sort.1) } else { (c, false) };
            self.sort_scan();
        }
        if let Some((a, i)) = action {
            self.scan_action(app, a, i);
        }
        if start && !self.scan_running {
            self.scan_start(app);
        }
    }

    fn sort_scan(&mut self) {
        let (col, rev) = self.scan_sort;
        self.scan_rows.sort_by(|a, b| {
            let o = match col {
                0 => a.ip.cmp(&b.ip),
                1 => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
                2 => a.mac.to_lowercase().cmp(&b.mac.to_lowercase()),
                3 => a.vendor.to_lowercase().cmp(&b.vendor.to_lowercase()),
                4 => (a.rtt.is_none(), a.rtt).cmp(&(b.rtt.is_none(), b.rtt)),
                _ => a.via.cmp(&b.via),
            };
            if rev { o.reverse() } else { o }
        });
    }

    fn scan_start(&mut self, app: &mut App) {
        let net = {
            let n = self.scan_net.trim().to_string();
            if n.is_empty() { Self::default_network(app) } else { n }
        };
        self.scan_net = net.clone();
        let Some(n) = Net::parse(&net) else {
            app.toast(tr!("Plage réseau invalide (format attendu : 192.168.1.0/24)"), Tag::Err);
            return;
        };
        if n.num_addresses() > 4096 {
            app.toast(tr!("Plage trop grande : maximum /20 (4096 adresses)"), Tag::Err);
            return;
        }
        let net_s = format!("{}/{}", n.network(), n.prefix);
        self.scan_rows.clear();
        self.scan_sel = None;
        self.scan_gen += 1;
        let gen = self.scan_gen;
        let stop = Arc::new(AtomicBool::new(false));
        self.scan_stop = stop.clone();
        let done = Arc::new(AtomicUsize::new(0));
        self.scan_done = done.clone();
        self.scan_total = n.hosts().len();
        self.scan_running = true;
        self.scan_info.clear();
        self.scan_t0 = Instant::now();
        let (resolve, use_arp) = (self.scan_names, self.scan_arp);
        let own: Vec<String> = app.adapters.iter().flat_map(|a| a.ips.iter().map(|i| i.ip.clone())).collect();
        let bus: Bus = app.bus.clone();
        app.log(tr!("Scan réseau de {0} lancé", &net_s), Tag::None);
        std::thread::spawn(move || {
            let b2 = bus.clone();
            let res = nt::scan_hosts(
                &net_s,
                move |r: nt::HostResult| {
                    let mut name = r.hostname.clone();
                    if own.contains(&r.ip.to_string()) {
                        name += &tr!("  (cet ordinateur)");
                    }
                    let row = ScanRow { ip: r.ip, name, vendor: nt::mac_vendor(&r.mac), mac: r.mac, rtt: r.rtt, via: r.via };
                    b2.ui(move |a| {
                        if a.tools.scan_gen == gen {
                            a.tools.scan_rows.push(row);
                            a.tools.sort_scan();
                        }
                    });
                },
                move |d, _| {
                    done.store(d, Ordering::Relaxed);
                },
                stop.clone(),
                resolve,
                use_arp,
            );
            let stopped = stop.load(Ordering::Relaxed);
            bus.ui(move |a| {
                if a.tools.scan_gen != gen {
                    return;
                }
                if let Err(e) = res {
                    a.toast(tr!("Erreur de scan : {0}", e), Tag::Err);
                }
                let t = &mut a.tools;
                t.scan_running = false;
                let elapsed = t.scan_t0.elapsed().as_secs_f64();
                let state = if stopped { tr!("interrompu") } else { tr!("terminé") };
                let n = t.scan_rows.len();
                t.scan_info = tr!("Scan {0} · {1} équipement(s) · {2:.1f} s", &state, n, elapsed);
                a.log(tr!("Scan {0} : {1} équipement(s) en {2:.1f} s", state, n, elapsed), Tag::None);
            });
        });
    }

    fn scan_action(&mut self, app: &mut App, action: ScanAction, i: usize) {
        let Some(row) = self.scan_rows.get(i).cloned() else { return };
        let ip = row.ip.to_string();
        match action {
            ScanAction::Ping => self.ping_target(app, &ip),
            ScanAction::Ports => {
                self.port_host = ip;
                self.section = Section::Ports;
            }
            ScanAction::Trace => {
                self.tr_host = ip;
                self.section = Section::Trace;
                if !self.tr_running {
                    self.trace_start(app);
                }
            }
            ScanAction::Http => {
                exec::shell_open(&format!("http://{ip}"));
            }
            ScanAction::Https => {
                exec::shell_open(&format!("https://{ip}"));
            }
            ScanAction::Rdp => {
                let _ = exec::spawn_detached(&["mstsc.exe".to_string(), format!("/v:{ip}")]);
            }
            ScanAction::Smb => {
                exec::shell_open(&format!("\\\\{ip}"));
            }
            ScanAction::CopyIp => app.copy(&ip, false),
            ScanAction::CopyMac => app.copy(&row.mac, false),
            ScanAction::CopyAll => {
                let rows: Vec<String> = self
                    .scan_rows
                    .iter()
                    .map(|r| {
                        let rtt = r.rtt.map(|v| tr!("{0} ms", v)).unwrap_or("—".into());
                        [r.ip.to_string(), r.name.clone(), r.mac.clone(), r.vendor.clone(), rtt, r.via.clone()].join("\t")
                    })
                    .collect();
                let t = tr!("IP\tNom\tMAC\tFabricant\tLatence\tDétection\n") + &rows.join("\n");
                app.copy(&t, false);
            }
        }
    }

    // ================================================================== PORTS
    fn ports_ui(&mut self, app: &mut App, ui: &mut Ui) {
        header(ui, tr!("Test de ports TCP"), tr!("Vérifie quels ports TCP répondent sur un hôte"));
        let mut start = false;
        ui.horizontal(|ui| {
            entry(ui, &mut self.port_host, &tr!("hôte ou IP"), 220.0);
            let r = entry(ui, &mut self.port_spec, &tr!("ports : 22,80,443 ou 1-1024"), 260.0);
            start |= enter_pressed(ui, &r);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if Btn::danger(tr!("■ Stop")).width(80.0).enabled(self.port_running).show(ui).clicked() {
                    self.port_stop.store(true, Ordering::Relaxed);
                }
                if Btn::primary(tr!("▶ Tester")).width(100.0).enabled(!self.port_running).show(ui).clicked() {
                    start = true;
                }
            });
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            small(ui, tr!("Listes :"));
            let common = nt::common_ports().keys().map(|p| p.to_string()).collect::<Vec<_>>().join(",");
            for (t, spec) in [
                (tr!("Web"), "80,443,8080,8443".to_string()),
                (tr!("Windows"), "135,139,445,3389,5985".to_string()),
                (tr!("Courants"), common),
                ("1-1024".to_string(), "1-1024".to_string()),
                (tr!("Tous"), "1-65535".to_string()),
            ] {
                if chip(ui, t) {
                    self.port_spec = spec;
                }
            }
        });
        ui.add_space(6.0);
        let (frac, info) = if self.port_running {
            let d = self.port_done.load(Ordering::Relaxed);
            (d as f32 / self.port_total.max(1) as f32, tr!("{0}/{1} · {2} ouvert(s)", d, self.port_total, self.port_found))
        } else if self.port_info.is_empty() {
            (0.0, tr!("Prêt"))
        } else {
            (1.0, self.port_info.clone())
        };
        progress(ui, frac, &info);
        self.port_out.show(ui, "port-out", None, f_mono());
        if start && !self.port_running {
            self.ports_start(app);
        }
    }

    fn ports_start(&mut self, app: &mut App) {
        let host = {
            let h = self.port_host.trim().to_string();
            if h.is_empty() { Self::default_target(app) } else { h }
        };
        self.port_host = host.clone();
        let ports = match nt::parse_ports(&self.port_spec) {
            Ok(p) => p,
            Err(e) => {
                app.toast(e, Tag::Err);
                return;
            }
        };
        self.port_gen += 1;
        let gen = self.port_gen;
        let stop = Arc::new(AtomicBool::new(false));
        self.port_stop = stop.clone();
        let done = Arc::new(AtomicUsize::new(0));
        self.port_done = done.clone();
        self.port_total = ports.len();
        self.port_found = 0;
        self.port_info.clear();
        self.port_running = true;
        self.port_out.clear();
        let bus = app.bus.clone();
        std::thread::spawn(move || {
            let t0 = Instant::now();
            let out = |text: String, tag: Tag| {
                bus.ui(move |a| {
                    if a.tools.port_gen == gen {
                        a.tools.port_out.write(text, tag)
                    }
                })
            };
            out(tr!("Test de {0} port(s) sur {1}…", ports.len(), &host), Tag::Accent);
            let found = Arc::new(AtomicUsize::new(0));
            let common = nt::common_ports();
            let (f2, b2) = (found.clone(), bus.clone());
            let res = nt::scan_ports(
                &host,
                &ports,
                move |port| {
                    f2.fetch_add(1, Ordering::Relaxed);
                    let svc = common.get(&port).cloned().unwrap_or_default();
                    let line = tr!("  ● {0:>5}/tcp  ouvert   {1}", port, svc);
                    b2.ui(move |a| {
                        if a.tools.port_gen == gen {
                            a.tools.port_found += 1;
                            a.tools.port_out.write(line, Tag::Ok);
                        }
                    });
                },
                move |d, _| done.store(d, Ordering::Relaxed),
                stop.clone(),
            );
            let n = found.load(Ordering::Relaxed);
            let elapsed = t0.elapsed().as_secs_f64();
            match res {
                Ok(()) => out(tr!("\n{0} ouvert(s), {1} fermé(s)/filtré(s) en {2:.1f} s", n, ports.len() - n, elapsed), Tag::Muted),
                Err(e) => out(tr!("Erreur : {0}", e), Tag::Err),
            }
            let total = ports.len();
            bus.ui(move |a| {
                if a.tools.port_gen == gen {
                    a.tools.port_running = false;
                    a.tools.port_info = tr!("{0}/{1} · {2} ouvert(s)", total, total, n);
                }
            });
        });
    }

    // ==================================================================== DNS
    fn dns_ui(&mut self, app: &mut App, ui: &mut Ui) {
        header(ui, "DNS", tr!("Résolution de noms, recherche inverse et nslookup"));
        let (mut resolve, mut lookup, mut flush) = (false, false, false);
        ui.horizontal(|ui| {
            let r = entry(ui, &mut self.dns_name, &tr!("nom ou IP (ex. google.com)"), 280.0);
            resolve |= enter_pressed(ui, &r);
            resolve |= Btn::primary(tr!("Résoudre")).width(100.0).show(ui).clicked();
            lookup |= Btn::new("nslookup").width(100.0).show(ui).clicked();
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            small(ui, tr!("Serveur pour nslookup (optionnel) :"));
            entry(ui, &mut self.dns_server, &tr!("défaut du système"), 160.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                flush |= Btn::new(tr!("Vider le cache DNS")).show(ui).clicked();
            });
        });
        ui.add_space(8.0);
        self.dns_out.show(ui, "dns-out", None, f_mono());
        let name = self.dns_name.trim().to_string();
        if resolve && !name.is_empty() {
            self.dns_resolve(app, name.clone());
        }
        if lookup && !name.is_empty() {
            let mut cmd = vec!["nslookup".to_string(), name];
            if !self.dns_server.trim().is_empty() {
                cmd.push(self.dns_server.trim().to_string());
            }
            self.sys_cmd(app, cmd, Out::Dns);
        }
        if flush {
            self.sys_cmd(app, vec!["ipconfig".into(), "/flushdns".into()], Out::Dns);
        }
    }

    fn dns_resolve(&mut self, app: &mut App, name: String) {
        let bus = app.bus.clone();
        std::thread::spawn(move || {
            let t0 = Instant::now();
            let mut lines: Vec<(String, Tag)> = Vec::new();
            if name.parse::<std::net::IpAddr>().is_ok() {
                let host = nt::reverse_dns(&name);
                if host.is_empty() {
                    lines.push((tr!("{0}  →  aucune entrée inverse ({1})", &name, tr!("aucune réponse")), Tag::Err));
                } else {
                    lines.push((format!("{name}  →  {host}"), Tag::Ok));
                }
            } else {
                match nt::resolve(&name) {
                    Ok(v) if !v.is_empty() => lines.extend(v.into_iter().map(|l| (format!("{name}  →  {l}"), Tag::Ok))),
                    Ok(_) => lines.push((tr!("{0}  →  échec : {1}", &name, tr!("aucune adresse")), Tag::Err)),
                    Err(e) => lines.push((tr!("{0}  →  échec : {1}", &name, e), Tag::Err)),
                }
            }
            lines.push((tr!("    ({0:.0f} ms)", t0.elapsed().as_secs_f64() * 1000.0), Tag::Muted));
            bus.ui(move |a| {
                for (l, t) in lines {
                    a.tools.dns_out.write(l, t);
                }
            });
        });
    }

    // ============================================================== CALCUL IP
    fn calc_ui(&mut self, app: &mut App, ui: &mut Ui) {
        let p = pal(ui);
        header(ui, tr!("Calculatrice de sous-réseau"), tr!("Saisis une adresse avec préfixe (10.1.2.3/22) ou une adresse et un masque"));
        let mut public = false;
        let r = ui
            .horizontal(|ui| {
                let r = entry(ui, &mut self.calc_ip, &tr!("ex. 192.168.10.37/26"), 220.0);
                entry(ui, &mut self.calc_mask, &tr!("masque (optionnel)"), 160.0);
                if chip(ui, tr!("IP de la carte")) {
                    if let Some(ip) = app.selected().and_then(|a| a.primary_ip().cloned()) {
                        self.calc_ip = format!("{}/{}", ip.ip, ip.prefix);
                        self.calc_mask.clear();
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    public = Btn::new(tr!("Mon IP publique")).show(ui).clicked();
                });
                r
            })
            .inner;
        let mask = self.calc_mask.trim();
        let res = nt::subnet_info(&self.calc_ip, if mask.is_empty() { None } else { Some(mask) });
        mark_invalid(ui, &r, res.is_err());
        ui.add_space(6.0);
        let rows = match res {
            Ok(rows) => {
                ui.memory_mut(|m| m.data.insert_temp(egui::Id::new("calc-last"), rows.clone()));
                rows
            }
            Err(_) => ui.memory(|m| m.data.get_temp::<Vec<(String, String)>>(egui::Id::new("calc-last"))).unwrap_or_default(),
        };
        let mut copy = None;
        Frame::new().fill(p.surface2).corner_radius(10).inner_margin(Margin::symmetric(16, 10)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            egui::Grid::new("calc-grid").num_columns(2).min_col_width(150.0).spacing([8.0, 6.0]).show(ui, |ui| {
                for (k, v) in rows {
                    label(ui, k, f_small(), p.muted);
                    let r = ui.add(egui::Label::new(txt(v.clone(), f_mono(), p.text)).sense(Sense::click()));
                    if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        copy = Some(v.split("  (").next().unwrap_or("").to_string());
                    }
                    ui.end_row();
                }
            });
        });
        ui.add_space(6.0);
        small(ui, tr!("Astuce : clic sur une valeur pour la copier."));
        if let Some(c) = copy {
            app.copy(&c, false);
        }
        if public {
            app.bg(Some(tr!("Recherche de l'IP publique…")), nt::public_ip, |a, r| match r {
                Ok(ip) => {
                    a.copy(&ip, true);
                    a.toast(tr!("IP publique : {0} (copiée)", &ip), Tag::Ok);
                    a.log(tr!("IP publique : {0}", ip), Tag::None);
                }
                Err(e) => a.toast(e, Tag::Err),
            });
        }
    }

    // ================================================================ SYSTEME
    fn system_ui(&mut self, app: &mut App, ui: &mut Ui) {
        header(ui, tr!("Commandes système"), tr!("Raccourcis vers les commandes réseau Windows courantes"));
        let cmds: Vec<(String, Vec<&str>)> = vec![
            ("ipconfig /all".into(), vec!["ipconfig", "/all"]),
            (tr!("Vider le cache DNS"), vec!["ipconfig", "/flushdns"]),
            (tr!("Renouveler tous les DHCP"), vec!["ipconfig", "/renew"]),
            (tr!("Afficher le cache DNS"), vec!["ipconfig", "/displaydns"]),
            (tr!("Table ARP"), vec!["arp", "-a"]),
            (tr!("Vider le cache ARP"), vec!["netsh", "interface", "ip", "delete", "arpcache"]),
            (tr!("Table de routage"), vec!["route", "print", "-4"]),
            (tr!("Connexions actives"), vec!["netstat", "-ano", "-p", "TCP"]),
            (tr!("Profils Wi-Fi"), vec!["netsh", "wlan", "show", "profiles"]),
            ("Interfaces (netsh)".into(), vec!["netsh", "interface", "ipv4", "show", "config"]),
        ];
        let mut run: Option<Vec<String>> = None;
        for chunk in cmds.chunks(5) {
            ui.columns(5, |c| {
                for (i, (t, cmd)) in chunk.iter().enumerate() {
                    let w = c[i].available_width();
                    if Btn::new(t.clone()).width(w).show(&mut c[i]).clicked() {
                        run = Some(cmd.iter().map(|s| s.to_string()).collect());
                    }
                }
            });
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            small(ui, tr!("Ouvrir :"));
            for (t, target) in [
                (tr!("Connexions réseau"), "ncpa.cpl"),
                (tr!("Paramètres réseau"), "ms-settings:network"),
                (tr!("Pare-feu"), "firewall.cpl"),
                (tr!("Gestionnaire de périphériques"), "devmgmt.msc"),
            ] {
                if chip(ui, t) {
                    exec::shell_open(target);
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if chip(ui, tr!("Copier la sortie")) {
                    let t = self.sys_out.text();
                    app.copy(&t, false);
                }
            });
        });
        ui.add_space(8.0);
        self.sys_out.show(ui, "sys-out", None, f_mono());
        if let Some(cmd) = run {
            self.sys_cmd(app, cmd, Out::Sys);
        }
    }

    fn out_mut(&mut self, o: Out) -> &mut Console {
        match o {
            Out::Dns => &mut self.dns_out,
            Out::Sys => &mut self.sys_out,
        }
    }

    fn sys_cmd(&mut self, app: &mut App, cmd: Vec<String>, target: Out) {
        let slot = target as usize;
        self.out_gen[slot] += 1;
        let gen = self.out_gen[slot];
        let c = self.out_mut(target);
        c.clear();
        c.write(format!("$ {}", cmd.join(" ")), Tag::Accent);
        app.log(tr!("Commande : ") + &cmd.join(" "), Tag::None);
        let bus = app.bus.clone();
        std::thread::spawn(move || {
            let write = |text: String, tag: Tag| {
                bus.ui(move |a| {
                    if a.tools.out_gen[slot] == gen {
                        a.tools.out_mut(target).write(text, tag)
                    }
                })
            };
            match exec::stream(&cmd, |line| write(line, Tag::None)) {
                Ok(code) => write(tr!("\n[code de sortie {0}]", code), if code == 0 { Tag::Ok } else { Tag::Err }),
                Err(e) => write(e.to_string(), Tag::Err),
            }
        });
    }
}
