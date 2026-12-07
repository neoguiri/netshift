//! Fenêtre principale de NetShift.

use std::collections::VecDeque;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, Frame, Margin, Sense, Stroke, Ui};

use super::config_form::ConfigForm;
use super::tools::ToolsView;
use super::vpn_view::VpnView;
use super::*;
use crate::exec;
use crate::netbackend::{self as nb, Adapter};
use crate::nettools;
use crate::store::{self, AdapterRef, Config, History, PresetStore, Settings};
use crate::tr;
use crate::tray::{self, Tray, TrayMenu, TrayPreset};

pub const APP_NAME: &str = "NetShift";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub type Job = Box<dyn FnOnce(&mut App) + Send>;
pub type LocalJob = Box<dyn FnOnce(&mut App)>;

/// Canal vers le thread de l'interface (appelable depuis n'importe quel thread).
#[derive(Clone)]
pub struct Bus {
    tx: Sender<Job>,
    ctx: egui::Context,
}

impl Bus {
    pub fn ui(&self, f: impl FnOnce(&mut App) + Send + 'static) {
        let _ = self.tx.send(Box::new(f));
        self.ctx.request_repaint();
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Config,
    Presets,
    Vpn,
    Tools,
    History,
}

fn load_preset_label() -> String {
    tr!("Charger un preset…")
}
fn no_target() -> String {
    tr!("Aucune (carte sélectionnée)")
}

pub struct App {
    pub ctx: egui::Context,
    pub bus: Bus,
    rx: Receiver<Job>,
    timers: Vec<(Instant, LocalJob)>,
    pub settings: Settings,
    pub presets: PresetStore,
    pub history: History,
    pub admin: bool,
    pub hwnd: isize,

    pub adapters: Vec<Adapter>,
    pub selected_guid: Option<String>,
    busy: i32,
    status: (String, Tag),
    status_until: Option<Instant>,
    refreshing: bool,
    applying: bool,
    next_auto: Instant,
    tab: Tab,

    pub form: ConfigForm,
    selected_preset: Option<String>,
    preset_search: String,
    pe_name: String,
    pe_desc: String,
    pe_default: String,
    pe_form: ConfigForm,
    pe_target: String,

    pub journal: Console,
    pub tools: ToolsView,
    pub vpn: VpnView,
    vpn_loaded: bool,
    dialogs: VecDeque<Dialog>,
    pub text_window: Option<TextWindow>,
    tray: Option<Tray>,
    quitting: bool,
    tray_hint_shown: bool,
    tray_sig: String,
    logo: Option<egui::TextureHandle>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let ctx = cc.egui_ctx.clone();
        setup_fonts(&ctx);
        apply_style(&ctx);
        let data_dir = store::data_dir();
        let mut settings = Settings::new(&data_dir);
        ctx.set_theme(match settings.get_str("theme").as_deref() {
            Some("light") => egui::ThemePreference::Light,
            Some("dark") => egui::ThemePreference::Dark,
            _ => egui::ThemePreference::System,
        });
        if !settings.has("hidden_kinds") {
            // reprise de l'ancien réglage « cartes virtuelles »
            let v: Vec<String> = if settings.get_bool("show_virtual", true) { vec![] } else { vec!["virtual".into()] };
            settings.set("hidden_kinds", v);
        }
        let presets = PresetStore::new(&data_dir);
        let history = History::new(&data_dir);
        let admin = exec::is_admin();
        let (tx, rx) = channel();
        let bus = Bus { tx, ctx: ctx.clone() };
        let hwnd = {
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};
            match cc.window_handle().map(|h| h.as_raw()) {
                Ok(RawWindowHandle::Win32(h)) => h.hwnd.get(),
                _ => 0,
            }
        };
        let logo = image::load_from_memory(include_bytes!("../../assets/logo-76.png")).ok().map(|img| {
            let img = img.to_rgba8();
            let ci = egui::ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw());
            ctx.load_texture("logo", ci, egui::TextureOptions::LINEAR)
        });
        let tray = Tray::start(bus.clone(), hwnd);
        let selected_guid = settings.get_str("last_adapter");
        let mut app = App {
            ctx: ctx.clone(),
            bus,
            rx,
            timers: Vec::new(),
            settings,
            presets,
            history,
            admin,
            hwnd,
            adapters: Vec::new(),
            selected_guid,
            busy: 0,
            status: (tr!("Prêt"), Tag::Muted),
            status_until: None,
            refreshing: false,
            applying: false,
            next_auto: Instant::now() + Duration::from_secs(5),
            tab: Tab::Config,
            form: ConfigForm::new("editor"),
            selected_preset: None,
            preset_search: String::new(),
            pe_name: String::new(),
            pe_desc: String::new(),
            pe_default: no_target(),
            pe_form: ConfigForm::new("preset"),
            pe_target: "—".into(),
            journal: Console::wrapped(),
            tools: ToolsView::default(),
            vpn: VpnView::default(),
            vpn_loaded: false,
            dialogs: VecDeque::new(),
            text_window: None,
            tray,
            quitting: false,
            tray_hint_shown: false,
            tray_sig: String::new(),
            logo,
        };
        let mode = if admin { tr!("administrateur") } else { tr!("LECTURE SEULE (pas admin)") };
        app.log(tr!("{0} {1} démarré — {2} — données : {3}", APP_NAME, VERSION, mode, data_dir.display()), Tag::Muted);
        app.presets_changed(None);
        // développement : ouvrir directement un onglet (captures d'écran, vérifications)
        #[cfg(debug_assertions)]
        if let Ok(t) = std::env::var("NETSHIFT_TAB") {
            match t.as_str() {
                "presets" => app.tab = Tab::Presets,
                "vpn" => app.set_tab(Tab::Vpn),
                "tools" => app.tab = Tab::Tools,
                "history" => app.tab = Tab::History,
                _ => {}
            }
        }
        app.after(100, |a| a.refresh_adapters(false));
        app
    }

    // ------------------------------------------------------------------ infra
    /// Exécute `work` dans un thread, puis `done` dans le thread de l'interface.
    pub fn bg<T: Send + 'static>(
        &mut self,
        busy: Option<String>,
        work: impl FnOnce() -> T + Send + 'static,
        done: impl FnOnce(&mut App, T) + Send + 'static,
    ) {
        let has_busy = busy.is_some();
        if let Some(m) = busy {
            self.set_busy(1, Some(m));
        }
        let bus = self.bus.clone();
        std::thread::spawn(move || {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work));
            bus.ui(move |app| {
                match r {
                    Ok(v) => done(app, v),
                    Err(e) => {
                        let msg = e
                            .downcast_ref::<String>()
                            .cloned()
                            .or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()))
                            .unwrap_or_default();
                        app.toast(tr!("Erreur : {0}", &msg), Tag::Err);
                        app.log(tr!("Erreur : {0}", msg), Tag::Err);
                    }
                }
                if has_busy {
                    app.set_busy(-1, None);
                }
            });
        });
    }

    pub fn after(&mut self, ms: u64, f: impl FnOnce(&mut App) + 'static) {
        self.timers.push((Instant::now() + Duration::from_millis(ms), Box::new(f)));
    }

    fn set_busy(&mut self, delta: i32, msg: Option<String>) {
        self.busy = (self.busy + delta).max(0);
        if self.busy > 0 {
            if let Some(m) = msg {
                self.status = (m, Tag::Muted);
                self.status_until = None;
            }
        } else if self.status.0.ends_with('…') {
            self.status = (tr!("Prêt"), Tag::Muted);
        }
    }

    pub fn toast(&mut self, msg: impl Into<String>, kind: Tag) {
        let icon = match kind {
            Tag::Ok => "✓  ",
            Tag::Err => "✕  ",
            Tag::Warn => "⚠  ",
            _ => "",
        };
        self.status = (format!("{icon}{}", msg.into()), kind);
        self.status_until = Some(Instant::now() + Duration::from_secs(8));
    }

    pub fn log(&mut self, msg: impl Into<String>, tag: Tag) {
        let stamp = chrono::Local::now().format("%H:%M:%S");
        self.journal.write(format!("[{stamp}] {}", msg.into()), tag);
    }

    pub fn copy(&mut self, text: &str, quiet: bool) {
        self.ctx.copy_text(text.to_string());
        if !quiet {
            let shown = if text.chars().count() < 60 { text.to_string() } else { text.chars().take(57).collect::<String>() + "…" };
            self.toast(tr!("Copié : {0}", shown), Tag::Ok);
        }
    }

    pub fn dialog(&mut self, d: Dialog) {
        self.dialogs.push_back(d);
    }

    pub fn info(&mut self, title: impl Into<String>, message: impl Into<String>, detail: impl Into<String>) {
        self.dialog(Dialog::new(title, message).detail(detail).no_cancel());
    }

    pub fn confirm(
        &mut self,
        title: impl Into<String>,
        message: impl Into<String>,
        ok: impl Into<String>,
        kind: Kind,
        detail: impl Into<String>,
        f: impl FnOnce(&mut App) + 'static,
    ) {
        self.dialog(Dialog::new(title, message).ok(ok).kind(kind).detail(detail).on_ok(move |a, _| f(a)));
    }

    pub fn selected(&self) -> Option<&Adapter> {
        self.selected_guid.as_ref().and_then(|g| self.adapters.iter().find(|a| &a.guid == g))
    }

    pub fn window_visible(&self) -> bool {
        tray::window_visible(self.hwnd)
    }

    fn pump(&mut self) {
        while let Ok(job) = self.rx.try_recv() {
            job(self);
        }
        let now = Instant::now();
        let mut due = Vec::new();
        let mut i = 0;
        while i < self.timers.len() {
            if self.timers[i].0 <= now {
                due.push(self.timers.remove(i).1);
            } else {
                i += 1;
            }
        }
        for f in due {
            f(self);
        }
        if let Some(t) = self.status_until {
            if now >= t {
                self.status = (tr!("Prêt"), Tag::Muted);
                self.status_until = None;
            }
        }
        if now >= self.next_auto {
            self.next_auto = now + Duration::from_secs(5);
            if self.settings.get_bool("auto_refresh", true) && !self.applying && self.window_visible() {
                self.refresh_adapters(true);
            }
        }
    }

    // ================================================================ SIDEBAR
    fn sidebar(&mut self, ui: &mut Ui) {
        let p = pal(ui);
        egui::TopBottomPanel::bottom("sb-bottom").frame(Frame::new().inner_margin(Margin { left: 18, right: 18, top: 8, bottom: 16 })).show_inside(ui, |ui| {
            let mut v = self.settings.get_bool("show_disconnected", true);
            if switch(ui, &mut v, tr!("Cartes déconnectées"), true) {
                self.settings.set("show_disconnected", v);
            }
            let mut v = self.settings.get_bool("auto_refresh", true);
            if switch(ui, &mut v, tr!("Actualisation auto (5 s)"), true) {
                self.settings.set("auto_refresh", v);
            }
            let mut v = self.settings.get_bool("confirm", true);
            if switch(ui, &mut v, tr!("Confirmer avant d'appliquer"), true) {
                self.settings.set("confirm", v);
            }
            let mut v = self.settings.get_bool("close_to_tray", false);
            if switch(ui, &mut v, tr!("Fermer = réduire dans la zone de notif."), self.tray.is_some()) {
                self.settings.set("close_to_tray", v);
            }
            ui.add_space(10.0);
            let themes = [tr!("Clair"), tr!("Sombre"), tr!("Auto")];
            let cur = match self.settings.get_str("theme").as_deref() {
                Some("light") => themes[0].clone(),
                Some("dark") => themes[1].clone(),
                _ => themes[2].clone(),
            };
            if let Some(t) = segmented(ui, &cur, &themes, f_small(), 28.0) {
                let (mode, pref) = if t == themes[0] {
                    ("light", egui::ThemePreference::Light)
                } else if t == themes[1] {
                    ("dark", egui::ThemePreference::Dark)
                } else {
                    ("system", egui::ThemePreference::System)
                };
                self.settings.set("theme", mode);
                ui.ctx().set_theme(pref);
            }
            ui.add_space(4.0);
            let langs: Vec<String> = crate::i18n::LANGUAGES.iter().map(|l| l.1.to_string()).collect();
            let cur = crate::i18n::language_label(crate::i18n::language()).to_string();
            if let Some(l) = segmented(ui, &cur, &langs, f_small(), 26.0) {
                self.set_lang(&l);
            }
            ui.add_space(6.0);
            if Btn::ghost(tr!("Créer un raccourci sur le bureau")).small().width(ui.available_width()).show(ui).clicked() {
                self.create_shortcut();
            }
        });
        egui::CentralPanel::default().frame(Frame::new().inner_margin(Margin { left: 10, right: 4, top: 20, bottom: 0 })).show_inside(ui, |ui| {
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                match &self.logo {
                    Some(t) => {
                        ui.add(egui::Image::new(t).fit_to_exact_size(egui::vec2(38.0, 38.0)));
                    }
                    None => {
                        label(ui, "⇄", f_bold(20.0), p.accent);
                    }
                }
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    label(ui, APP_NAME, f_h2(), p.text);
                    label(ui, tr!("Configurations réseau"), f_small(), p.muted);
                });
            });
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                label(ui, tr!("CARTES RÉSEAU"), f_small_bold(), p.muted);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_space(8.0);
                    if Btn::ghost("⟳").width(30.0).height(26.0).font(egui::FontId::proportional(15.0)).enabled(!self.refreshing).show(ui).on_hover_text("F5").clicked() {
                        self.refresh_adapters(false);
                    }
                });
            });
            self.kind_chips(ui);
            ui.add_space(4.0);
            egui::ScrollArea::vertical().id_salt("cards").auto_shrink([false, false]).show(ui, |ui| {
                ui.set_width(ui.available_width() - 6.0);
                self.adapter_cards(ui);
            });
        });
    }

    fn kind_chips(&mut self, ui: &mut Ui) {
        let p = pal(ui);
        let hidden = self.settings.get_list("hidden_kinds");
        let mut toggle: Option<&'static str> = None;
        ui.horizontal_wrapped(|ui| {
            ui.add_space(8.0);
            ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
            for (k, lbl, _) in nb::kinds() {
                let n = self.adapters.iter().filter(|a| a.kind == k).count();
                if n == 0 {
                    continue;
                }
                let shown = !hidden.iter().any(|h| h == k);
                let b = egui::Button::new(txt(format!("{lbl} {n}"), f_small(), if shown { p.accent } else { p.muted }))
                    .fill(if shown { p.accent_soft } else { Color32::TRANSPARENT })
                    .stroke(Stroke::new(1.0_f32, if shown { p.accent } else { p.border }))
                    .corner_radius(11)
                    .min_size(egui::vec2(0.0, 22.0));
                if ui.add(b).clicked() {
                    toggle = Some(k);
                }
            }
        });
        if let Some(k) = toggle {
            let mut h = hidden;
            if let Some(i) = h.iter().position(|x| x == k) {
                h.remove(i);
            } else {
                h.push(k.to_string());
            }
            h.sort();
            self.settings.set("hidden_kinds", h);
        }
    }

    fn visible_adapters(&self) -> Vec<&Adapter> {
        let hidden = self.settings.get_list("hidden_kinds");
        let show_down = self.settings.get_bool("show_disconnected", true);
        self.adapters
            .iter()
            .filter(|a| {
                let sel = Some(&a.guid) == self.selected_guid.as_ref();
                (show_down || a.up() || sel) && (!hidden.contains(&a.kind) || sel)
            })
            .collect()
    }

    fn adapter_cards(&mut self, ui: &mut Ui) {
        let p = pal(ui);
        let mut clicked: Option<String> = None;
        let visible = self.visible_adapters();
        if self.adapters.is_empty() {
            ui.add_space(20.0);
            ui.vertical_centered(|ui| muted(ui, if self.refreshing { tr!("Lecture des cartes…") } else { tr!("Aucune carte à afficher") }));
        }
        for a in &visible {
            let sel = Some(&a.guid) == self.selected_guid.as_ref();
            let r = clickable_card(ui, egui::Id::new(("adapter", &a.guid)), sel, p.surface, |ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.horizontal(|ui| {
                    let dot = if a.up() { p.green } else if a.disabled() { p.red } else { p.muted };
                    label(ui, "●", egui::FontId::proportional(11.0), dot);
                    ui.add(egui::Label::new(txt(a.name.clone(), f_h3(), p.text)).truncate());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        Frame::new().fill(p.grey_soft).corner_radius(4).inner_margin(Margin::symmetric(4, 1)).show(ui, |ui| {
                            label(ui, nb::kind_label(&a.kind).1, f_bold(9.5), p.muted);
                        });
                    });
                });
                let pi = a.primary_ip();
                let (ip_txt, ip_col) = if a.disabled() {
                    (tr!("Désactivée"), p.red)
                } else if let Some(ip) = pi.filter(|i| !i.ip.starts_with("169.254.")) {
                    (format!("{}/{}", ip.ip, ip.prefix) + &if a.dhcp { tr!("  · DHCP") } else { String::new() }, p.text)
                } else if !a.up() {
                    (if a.kind == "ethernet" { tr!("Câble déconnecté") } else { tr!("Déconnectée") }, p.muted)
                } else {
                    (pi.map(|i| format!("APIPA {}", i.ip)).unwrap_or_else(|| tr!("Aucune IP")), p.orange)
                };
                ui.horizontal(|ui| {
                    ui.add_space(16.0);
                    label(ui, ip_txt, f_mono_small(), ip_col);
                });
                ui.horizontal(|ui| {
                    ui.add_space(16.0);
                    let d = &a.description;
                    let d = if d.chars().count() <= 36 { d.clone() } else { d.chars().take(34).collect::<String>() + "…" };
                    label(ui, d, f_small(), p.muted);
                });
            });
            if r.clicked() {
                clicked = Some(a.guid.clone());
            }
            ui.add_space(3.0);
        }
        let masked = self.adapters.len() - visible.len();
        if masked > 0 {
            ui.add_space(6.0);
            ui.vertical_centered(|ui| muted(ui, tr!("{0} carte(s) masquée(s) par les filtres", masked)));
        }
        if let Some(g) = clicked {
            self.select_adapter(&g);
        }
    }

    // =================================================================== MAIN
    fn main_area(&mut self, ui: &mut Ui) {
        let p = pal(ui);
        if !self.admin {
            Frame::new().fill(p.orange_soft).corner_radius(10).inner_margin(Margin::symmetric(14, 8)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    label(ui, tr!("⚠  Mode lecture seule — modifier une configuration IP nécessite les droits administrateur."), f_body(), p.orange);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if Btn::primary(tr!("Relancer en administrateur")).height(30.0).show(ui).clicked() && exec::relaunch_as_admin() {
                            self.quit_app();
                        }
                    });
                });
            });
            ui.add_space(12.0);
        }
        self.header(ui);
        ui.add_space(14.0);
        let tabs = [
            (Tab::Config, tr!("Configuration")),
            (Tab::Presets, tr!("Presets")),
            (Tab::Vpn, "VPN".to_string()),
            (Tab::Tools, tr!("Outils")),
            (Tab::History, tr!("Historique & journal")),
        ];
        let names: Vec<String> = tabs.iter().map(|t| t.1.clone()).collect();
        let cur = tabs.iter().find(|t| t.0 == self.tab).map(|t| t.1.clone()).unwrap_or_default();
        if let Some(n) = segmented(ui, &cur, &names, f_h3(), 38.0) {
            if let Some(t) = tabs.iter().find(|t| t.1 == n) {
                self.set_tab(t.0);
            }
        }
        ui.add_space(10.0);
        match self.tab {
            Tab::Config => self.config_tab(ui),
            Tab::Presets => self.presets_tab(ui),
            Tab::Vpn => {
                let mut v = std::mem::take(&mut self.vpn);
                v.show(self, ui);
                self.vpn = v;
            }
            Tab::Tools => {
                let mut t = std::mem::take(&mut self.tools);
                t.show(self, ui);
                self.tools = t;
            }
            Tab::History => self.history_tab(ui),
        }
    }

    pub fn set_tab(&mut self, t: Tab) {
        self.tab = t;
        if t == Tab::Vpn {
            let quiet = self.vpn_loaded;
            VpnView::refresh(self, quiet);
            self.vpn_loaded = true;
        }
    }

    // ----------------------------------------------------------------- header
    fn header(&mut self, ui: &mut Ui) {
        let p = pal(ui);
        let a = self.selected().cloned();
        let mut todo: Vec<LocalJob> = Vec::new();
        card(ui).inner_margin(Margin { left: 18, right: 18, top: 14, bottom: 14 }).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let Some(a) = &a else {
                    label(ui, if self.adapters.is_empty() { tr!("Chargement…") } else { tr!("Aucune carte sélectionnée") }, f_h1(), p.text);
                    return;
                };
                label(ui, a.name.clone(), f_h1(), p.text);
                ui.add_space(6.0);
                if a.up() {
                    pill(ui, tr!("Connectée"), p.green_soft, p.green);
                } else if a.disabled() {
                    pill(ui, tr!("Désactivée"), p.red_soft, p.red);
                } else {
                    pill(ui, tr!("Déconnectée"), p.grey_soft, p.muted);
                }
                if a.dhcp {
                    pill(ui, "DHCP", p.accent_soft, p.accent);
                } else {
                    pill(ui, tr!("IP fixe"), p.orange_soft, p.orange);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let admin = self.admin;
                    let has_undo = self.history.last_for(&a.description).is_some();
                    ui.menu_button(txt("  ⋯  ", f_body(), p.text), |ui| {
                        let items: Vec<(String, bool, LocalJob)> = vec![
                            (tr!("Renommer la carte…"), admin, Box::new(|s: &mut App| s.rename_adapter())),
                            (tr!("Modifier le MTU…"), admin, Box::new(|s: &mut App| s.change_mtu())),
                            (tr!("Libérer le bail DHCP"), admin, Box::new(|s: &mut App| s.release_dhcp())),
                        ];
                        for (t, en, f) in items {
                            if ui.add_enabled(en, egui::Button::new(t)).clicked() {
                                todo.push(f);
                                ui.close_menu();
                            }
                        }
                        ui.separator();
                        if ui.button(tr!("Copier le résumé de la carte")).clicked() {
                            todo.push(Box::new(|s: &mut App| s.copy_summary()));
                            ui.close_menu();
                        }
                        if ui.button(tr!("Enregistrer la config actuelle comme preset")).clicked() {
                            todo.push(Box::new(|s: &mut App| s.save_current_as_preset()));
                            ui.close_menu();
                        }
                        ui.separator();
                        if ui.button(tr!("Ouvrir les connexions réseau (ncpa.cpl)")).clicked() {
                            exec::shell_open("ncpa.cpl");
                            ui.close_menu();
                        }
                    });
                    let toggle_txt = if a.disabled() { tr!("⏻  Activer") } else { tr!("⏻  Désactiver") };
                    if Btn::new(toggle_txt).enabled(admin).show(ui).clicked() {
                        todo.push(Box::new(|s: &mut App| s.toggle_adapter()));
                    }
                    if Btn::new(tr!("⟳  Renouveler DHCP")).enabled(admin && a.dhcp && a.up()).show(ui).clicked() {
                        todo.push(Box::new(|s: &mut App| s.renew_dhcp()));
                    }
                    if Btn::new(tr!("↶  Annuler le dernier changement")).enabled(admin && has_undo).show(ui).clicked() {
                        todo.push(Box::new(|s: &mut App| s.undo_last()));
                    }
                });
            });
            if let Some(a) = &a {
                label(ui, a.description.clone(), f_small(), p.muted);
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    let mtu = a.mtu.map(|m| m.to_string()).unwrap_or("—".into());
                    let speed = if a.up() && !a.speed.is_empty() { a.speed.clone() } else { "—".into() };
                    let mac = if a.mac.is_empty() { "—".into() } else { a.mac.clone() };
                    for (k, v) in [("MAC".to_string(), mac), (tr!("Vitesse"), speed), ("MTU".to_string(), mtu), (tr!("Index"), a.index.to_string())] {
                        let r = Frame::new().fill(p.surface2).corner_radius(8).inner_margin(Margin::symmetric(10, 4)).show(ui, |ui| {
                            label(ui, k, f_small(), p.muted);
                            label(ui, v.clone(), f_mono_small(), p.text);
                        });
                        let r = ui.interact(r.response.rect, egui::Id::new(("chip", v.clone())), Sense::click());
                        if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                            todo.push(Box::new(move |s: &mut App| s.copy(&v, false)));
                        }
                    }
                });
            }
        });
        for f in todo {
            f(self);
        }
    }

    // ========================================================== CONFIG TAB
    fn config_tab(&mut self, ui: &mut Ui) {
        let p = pal(ui);
        let dark = ui.visuals().dark_mode;
        let mut todo: Vec<LocalJob> = Vec::new();
        egui::SidePanel::left("cur-panel")
            .exact_width(354.0)
            .resizable(false)
            .show_separator_line(false)
            .frame(card_frame(dark).outer_margin(Margin { left: 0, right: 14, top: 0, bottom: 0 }))
            .show_inside(ui, |ui| {
                label(ui, tr!("Configuration actuelle"), f_h2(), p.text);
                ui.add_space(6.0);
                egui::TopBottomPanel::bottom("cur-btns").frame(Frame::new()).show_inside(ui, |ui| {
                    ui.add_space(8.0);
                    let w = ui.available_width();
                    if Btn::new(tr!("Copier dans l'éditeur  →")).width(w).enabled(self.selected().is_some()).show(ui).clicked() {
                        todo.push(Box::new(|s: &mut App| s.copy_current_to_editor()));
                    }
                    if Btn::new(tr!("Enregistrer comme preset")).width(w).enabled(self.selected().is_some()).show(ui).clicked() {
                        todo.push(Box::new(|s: &mut App| s.save_current_as_preset()));
                    }
                    ui.vertical_centered(|ui| muted(ui, tr!("Clic sur une valeur pour la copier")));
                });
                egui::CentralPanel::default().frame(Frame::new()).show_inside(ui, |ui| {
                    egui::ScrollArea::vertical().id_salt("cur-scroll").auto_shrink([false, false]).show(ui, |ui| {
                        if let Some(text) = self.current_rows(ui) {
                            todo.push(Box::new(move |s: &mut App| s.copy(&text, false)));
                        }
                    });
                });
            });
        egui::CentralPanel::default().frame(card_frame(dark)).show_inside(ui, |ui| {
            ui.horizontal(|ui| {
                label(ui, tr!("Nouvelle configuration"), f_h2(), p.text);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let mut opts = vec![load_preset_label()];
                    opts.extend(self.presets.presets.iter().map(|p| p.name.clone()));
                    if let Some(name) = combo(ui, "cfg-loader", &opts[0], &opts, 230.0) {
                        if let Some(pr) = self.presets.by_name(&name) {
                            self.form.set_config(&pr.config.clone());
                            self.toast(tr!("Preset « {0} » chargé dans l'éditeur", &name), Tag::Ok);
                        }
                    }
                });
            });
            ui.add_space(6.0);
            egui::TopBottomPanel::bottom("ed-bar").frame(Frame::new()).show_inside(ui, |ui| {
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let name = self.selected().map(|a| a.name.clone()).unwrap_or("—".into());
                    let short = if name.chars().count() < 22 { name } else { name.chars().take(20).collect::<String>() + "…" };
                    let en = self.selected().is_some() && self.admin && !self.applying;
                    if Btn::primary(tr!("Appliquer à « {0} »", short)).height(40.0).width(260.0).font(f_h3()).enabled(en).show(ui).on_hover_text(tr!("Ctrl+Entrée")).clicked() {
                        todo.push(Box::new(|s: &mut App| s.apply_editor()));
                    }
                    if Btn::new(tr!("Enregistrer comme preset")).height(40.0).show(ui).clicked() {
                        todo.push(Box::new(|s: &mut App| s.save_editor_as_preset()));
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if Btn::ghost(tr!("Réinitialiser")).height(40.0).show(ui).clicked() {
                            todo.push(Box::new(|s: &mut App| s.form.set_config(&Config::default())));
                        }
                    });
                });
            });
            egui::CentralPanel::default().frame(Frame::new()).show_inside(ui, |ui| {
                egui::ScrollArea::vertical().id_salt("ed-scroll").auto_shrink([false, false]).show(ui, |ui| {
                    ui.set_width(ui.available_width() - 10.0);
                    self.form.show(ui);
                });
            });
        });
        for f in todo {
            f(self);
        }
    }

    /// Lignes de la configuration actuelle ; renvoie le texte à copier si une valeur est cliquée.
    fn current_rows(&self, ui: &mut Ui) -> Option<String> {
        let p = pal(ui);
        let a = self.selected()?;
        let mut rows: Vec<(String, String, Color32)> = Vec::new();
        rows.push((tr!("Mode"), if a.dhcp { tr!("DHCP (automatique)") } else { tr!("Statique (manuelle)") }, if a.dhcp { p.accent } else { p.orange }));
        if a.ips.is_empty() {
            rows.push((tr!("Adresse IP"), tr!("aucune"), p.muted));
        } else {
            for (i, ip) in a.ips.iter().enumerate() {
                let c = if ip.ip.starts_with("169.254.") { p.orange } else { p.text };
                rows.push((if i == 0 { tr!("Adresse IP") } else { String::new() }, format!("{}/{}", ip.ip, ip.prefix), c));
            }
            if let Some(pi) = a.primary_ip() {
                rows.push((tr!("Masque"), pi.mask(), p.text));
            }
        }
        if a.gateways.is_empty() {
            rows.push((tr!("Passerelle"), tr!("aucune"), p.muted));
        } else {
            for (i, g) in a.gateways.iter().enumerate() {
                rows.push((if i == 0 { tr!("Passerelle") } else { String::new() }, g.clone(), p.text));
            }
        }
        let src = if a.dns_static || !a.dhcp { tr!("manuels") } else { "DHCP".into() };
        if a.dns.is_empty() {
            rows.push(("DNS".into(), tr!("aucun"), p.muted));
        } else {
            for (i, d) in a.dns.iter().enumerate() {
                rows.push((if i == 0 { tr!("DNS ({0})", &src) } else { String::new() }, d.clone(), p.text));
            }
        }
        let mode6 = a.ipv6_mode();
        let v6l = match mode6 {
            "auto" => tr!("automatique"),
            "static" => tr!("statique"),
            _ => tr!("désactivé"),
        };
        rows.push(("IPv6".into(), v6l, if mode6 == "disabled" { p.muted } else { p.accent }));
        let g6 = a.global_ips6();
        let shown6: Vec<&nb::IpAddr> = if g6.is_empty() { a.ips6.iter().take(1).collect() } else { g6 };
        for (i, ip6) in shown6.iter().take(3).enumerate() {
            rows.push((if i == 0 { tr!("Adresse IPv6") } else { String::new() }, format!("{}/{}", ip6.ip, ip6.prefix), p.text));
        }
        if let Some(g) = a.gateways6.first() {
            rows.push((tr!("Passerelle v6"), g.clone(), p.text));
        }
        if !a.dns6.is_empty() {
            rows.push((tr!("DNS IPv6"), a.dns6.iter().take(2).cloned().collect::<Vec<_>>().join(", "), p.text));
        }
        let mut metric = if a.auto_metric { "auto".to_string() } else { a.metric.map(|m| m.to_string()).unwrap_or("—".into()) };
        if a.auto_metric {
            if let Some(m) = a.metric {
                metric += &format!(" ({m})");
            }
        }
        rows.push((tr!("Métrique"), metric, p.text));
        if !a.dns_suffix.is_empty() {
            rows.push((tr!("Suffixe DNS"), a.dns_suffix.clone(), p.text));
        }
        if a.primary_ip().map(|i| i.ip.starts_with("169.254.")).unwrap_or(false) {
            rows.push((String::new(), tr!("⚠ APIPA : aucun serveur DHCP n'a répondu"), p.orange));
        }
        let mut copy = None;
        egui::Grid::new("cur-grid").num_columns(2).spacing([12.0, 7.0]).min_col_width(90.0).show(ui, |ui| {
            for (r, (k, v, c)) in rows.into_iter().enumerate() {
                label(ui, k, f_small(), p.muted);
                let font = if r == 0 { f_body() } else { f_mono() };
                let resp = ui.add(egui::Label::new(txt(v.clone(), font, c)).wrap().sense(Sense::click()));
                if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    copy = Some(if v.contains('/') && v.contains('.') { v.split('/').next().unwrap_or("").to_string() } else { v });
                }
                ui.end_row();
            }
        });
        copy
    }

    fn copy_current_to_editor(&mut self) {
        if let Some(a) = self.selected() {
            let c = a.to_config();
            self.form.set_config(&c);
            self.toast(tr!("Configuration actuelle copiée dans l'éditeur"), Tag::Ok);
        }
    }

    pub fn apply_editor(&mut self) {
        if let Some(a) = self.selected().cloned() {
            let cfg = self.form.get_config();
            self.apply(a, cfg, tr!("Éditeur"));
        }
    }

    fn save_editor_as_preset(&mut self) {
        let cfg = self.form.get_config();
        let (errors, _) = nb::validate_config(&cfg);
        if !errors.is_empty() {
            self.info(tr!("Configuration invalide"), tr!("Corrige les erreurs avant d'enregistrer :"), errors.join("\n"));
            return;
        }
        self.save_preset_dialog(cfg, tr!("Nouveau preset"));
    }

    fn save_current_as_preset(&mut self) {
        if let Some(a) = self.selected() {
            let name = format!("{} — {}", a.name, chrono::Local::now().format("%d/%m %H:%M"));
            let cfg = a.to_config();
            self.save_preset_dialog(cfg, name);
        }
    }

    fn save_preset_dialog(&mut self, cfg: Config, default_name: String) {
        let msg = tr!("Donne un nom à ce preset ({0}) :", store::summarize(&cfg));
        self.dialog(
            Dialog::new(tr!("Enregistrer un preset"), msg).ok(tr!("Enregistrer")).field("", default_name, "", false).require_first().on_ok(
                move |s, vals| {
                    let name = vals[0].trim().to_string();
                    let p = s.presets.add(&name, cfg.clone(), "");
                    s.presets_changed(Some(p.id.clone()));
                    s.toast(tr!("Preset « {0} » enregistré", &p.name), Tag::Ok);
                    s.log(tr!("Preset enregistré : {0} ({1})", &p.name, store::summarize(&cfg)), Tag::None);
                },
            ),
        );
    }

    // ------------------------------------------------------------- appliquer
    pub fn apply(&mut self, adapter: Adapter, cfg: Config, label_txt: String) {
        if !self.admin {
            self.info(tr!("Droits insuffisants"), tr!("Relance NetShift en administrateur pour appliquer une configuration."), "");
            return;
        }
        if self.applying {
            self.toast(tr!("Une application est déjà en cours…"), Tag::Warn);
            return;
        }
        let cfg = cfg.normalized();
        let (errors, warns) = nb::validate_config(&cfg);
        if !errors.is_empty() {
            self.info(tr!("Configuration invalide"), tr!("Impossible d'appliquer :"), errors.join("\n"));
            return;
        }
        let mut detail = tr!("Carte      : {0}\n{1}", &adapter.name, store::describe(&cfg));
        if !warns.is_empty() {
            detail += &format!("\n\n⚠ {}", warns.join("\n⚠ "));
        }
        if self.settings.get_bool("confirm", true) || !warns.is_empty() {
            let msg = tr!(
                "La configuration IP de « {0} » va être modifiée. Les connexions en cours sur cette carte peuvent être coupées.",
                &adapter.name
            );
            self.confirm(tr!("Appliquer la configuration ?"), msg, tr!("Appliquer"), Kind::Primary, detail, move |s| {
                s.do_apply(adapter, cfg, label_txt)
            });
        } else {
            self.do_apply(adapter, cfg, label_txt);
        }
    }

    fn do_apply(&mut self, adapter: Adapter, cfg: Config, label_txt: String) {
        let before = adapter.to_config();
        self.applying = true;
        self.log(tr!("Application sur {0} ({1}) : {2}", &adapter.name, &label_txt, store::summarize(&cfg)), Tag::Accent);
        let (a2, c2) = (adapter.clone(), cfg.clone());
        let busy = tr!("Application de la configuration sur {0}…", &adapter.name);
        self.bg(
            Some(busy),
            move || {
                let mut logs = Vec::new();
                let ok = nb::apply_config(&a2, &c2, &mut |s| logs.push(s));
                (ok, logs)
            },
            move |s, (ok, logs)| {
                s.applying = false;
                for line in logs {
                    s.log(format!("   {}", line.replace('\n', "\n   ")), Tag::Muted);
                }
                s.history.add(&adapter.name, &adapter.description, before, cfg.clone(), &label_txt, ok);
                let background = !s.window_visible() || !s.ctx.input(|i| i.viewport().focused.unwrap_or(true));
                if ok {
                    s.toast(tr!("Configuration appliquée à {0}", &adapter.name), Tag::Ok);
                    if background {
                        s.notify(tr!("{0} appliqué à {1}", &label_txt, &adapter.name));
                    }
                    s.log(tr!("✓ Configuration appliquée à {0}", &adapter.name), Tag::Ok);
                } else {
                    s.toast(tr!("Échec partiel sur {0} — voir le journal", &adapter.name), Tag::Err);
                    if background {
                        s.notify(tr!("Échec sur {0} — voir le journal de NetShift", &adapter.name));
                    }
                    s.log(tr!("✕ Des erreurs sont survenues sur {0}", &adapter.name), Tag::Err);
                }
                s.refresh_adapters(true);
                for d in [2000, 5000, 10000] {
                    s.after(d, |s| s.refresh_adapters(true));
                }
                if ok && cfg.mode == "static" && !cfg.gateway.is_empty() {
                    let gw = cfg.gateway.clone();
                    s.after(2500, move |s| s.verify_gateway(gw));
                }
            },
        );
    }

    fn verify_gateway(&mut self, gw: String) {
        let g = gw.clone();
        self.bg(
            None,
            move || {
                let mut r = nettools::ping(&g, 1000, 32, 128);
                for _ in 0..2 {
                    if r.ok {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(800));
                    r = nettools::ping(&g, 1000, 32, 128);
                }
                r
            },
            move |s, r| {
                if r.ok {
                    s.log(tr!("   Vérification : passerelle {0} joignable ({1} ms)", &gw, r.rtt.unwrap_or(0)), Tag::Ok);
                } else {
                    s.log(tr!("   Vérification : passerelle {0} injoignable ({1})", &gw, &r.error), Tag::Warn);
                    s.toast(tr!("Appliqué, mais la passerelle {0} ne répond pas au ping", &gw), Tag::Warn);
                }
            },
        );
    }

    fn undo_last(&mut self) {
        let Some(a) = self.selected().cloned() else { return };
        if let Some(e) = self.history.last_for(&a.description).cloned() {
            self.apply(a, e.before, tr!("Annulation ({0})", &e.time));
        }
    }

    // ------------------------------------------------------- actions carte
    fn toggle_adapter(&mut self) {
        let Some(a) = self.selected().cloned() else { return };
        let enable = a.disabled();
        let go = move |s: &mut App| {
            let verb = if enable { tr!("Activation") } else { tr!("Désactivation") };
            s.log(tr!("{0} de {1}", &verb, &a.name), Tag::None);
            let a2 = a.clone();
            let busy = tr!("{0} de {1}…", &verb, &a.name);
            s.bg(Some(busy), move || nb::set_adapter_enabled(&a2, enable), move |s, (code, out)| {
                if code == 0 {
                    s.toast(format!("{} {}", a.name, if enable { tr!("activée") } else { tr!("désactivée") }), Tag::Ok);
                } else {
                    s.toast(tr!("{0} impossible — voir le journal", &verb), Tag::Err);
                    s.log(out, Tag::Err);
                }
                s.refresh_adapters(true);
                s.after(3000, |s| s.refresh_adapters(true));
            });
        };
        if enable {
            go(self);
        } else {
            let name = self.selected().map(|a| a.name.clone()).unwrap_or_default();
            self.confirm(
                tr!("Désactiver la carte ?"),
                tr!("« {0} » sera désactivée jusqu'à ce que tu la réactives.", name),
                tr!("Désactiver"),
                Kind::Danger,
                "",
                go,
            );
        }
    }

    fn renew_dhcp(&mut self) {
        if let Some(a) = self.selected().cloned() {
            self.ipconfig(a, true);
        }
    }

    fn release_dhcp(&mut self) {
        if let Some(a) = self.selected().cloned() {
            let msg = tr!("« {0} » perdra son adresse IP jusqu'au prochain renouvellement.", &a.name);
            self.confirm(tr!("Libérer le bail DHCP ?"), msg, tr!("Libérer"), Kind::Danger, "", move |s| s.ipconfig(a, false));
        }
    }

    fn ipconfig(&mut self, a: Adapter, renew: bool) {
        let what = if renew { tr!("Renouvellement DHCP") } else { tr!("Libération DHCP") };
        self.log(format!("{what} : {}", a.name), Tag::None);
        let busy = tr!("{0} de {1}…", &what, &a.name);
        self.bg(
            Some(busy),
            move || if renew { nb::dhcp_renew(&a) } else { nb::dhcp_release(&a) },
            move |s, (code, out)| {
                s.log(if out.is_empty() { tr!("(pas de sortie)") } else { out }, if code == 0 { Tag::Muted } else { Tag::Err });
                let res = if code == 0 { tr!("terminé") } else { tr!("en échec") };
                s.toast(format!("{what} {res}"), if code == 0 { Tag::Ok } else { Tag::Err });
                s.refresh_adapters(true);
            },
        );
    }

    fn rename_adapter(&mut self) {
        let Some(a) = self.selected().cloned() else { return };
        if !self.admin {
            return;
        }
        let msg = tr!("Nouveau nom pour « {0} » :", &a.name);
        self.dialog(Dialog::new(tr!("Renommer la carte"), msg).ok(tr!("Renommer")).field("", a.name.clone(), "", false).require_first().on_ok(
            move |s, v| {
                let new = v[0].trim().to_string();
                if new == a.name {
                    return;
                }
                let (a2, n2) = (a.clone(), new.clone());
                s.bg(Some(tr!("Renommage…")), move || nb::rename_adapter(&a2, &n2), move |s, (code, out)| {
                    if code == 0 {
                        s.toast(tr!("Carte renommée en « {0} »", &new), Tag::Ok);
                        s.log(tr!("Carte « {0} » renommée en « {1} »", &a.name, &new), Tag::None);
                    } else {
                        s.toast(tr!("Renommage impossible"), Tag::Err);
                        s.log(out, Tag::Err);
                    }
                    s.refresh_adapters(true);
                });
            },
        ));
    }

    fn change_mtu(&mut self) {
        let Some(a) = self.selected().cloned() else { return };
        if !self.admin {
            return;
        }
        let cur = a.mtu.unwrap_or(1500).to_string();
        let msg = tr!("Valeur entre 576 et 9000 (1500 par défaut, 9000 pour les jumbo frames si l'équipement le supporte).");
        self.dialog(Dialog::new(tr!("Modifier le MTU"), msg).ok(tr!("Appliquer")).field("", cur, "", false).require_first().on_ok(move |s, v| {
            let mtu = match v[0].trim().parse::<u32>() {
                Ok(m) if (576..=9216).contains(&m) => m,
                _ => {
                    s.toast(tr!("MTU invalide"), Tag::Err);
                    return;
                }
            };
            let a2 = a.clone();
            s.bg(Some(tr!("Changement du MTU…")), move || nb::set_mtu(&a2, mtu), move |s, (code, out)| {
                let o = if out.is_empty() { "OK".to_string() } else { out };
                s.log(tr!("MTU {0} sur {1} : {2}", mtu, &a.name, o), if code == 0 { Tag::None } else { Tag::Err });
                if code == 0 {
                    s.toast(tr!("MTU réglé à {0}", mtu), Tag::Ok);
                } else {
                    s.toast(tr!("Échec du changement de MTU"), Tag::Err);
                }
                s.refresh_adapters(true);
            });
        }));
    }

    fn copy_summary(&mut self) {
        let Some(a) = self.selected() else { return };
        let mut lines = vec![
            format!("{} — {}", a.name, a.description),
            tr!("État : {0}   MAC : {1}   Vitesse : {2}", &a.status, &a.mac, &a.speed),
            tr!("Mode : {0}", if a.dhcp { "DHCP".to_string() } else { tr!("Statique") }),
        ];
        lines.extend(a.ips.iter().map(|i| tr!("IP : {0}/{1} ({2})", &i.ip, i.prefix, i.mask())));
        lines.extend(a.gateways.iter().map(|g| tr!("Passerelle : {0}", g)));
        lines.push(tr!("DNS : ") + &if a.dns.is_empty() { tr!("aucun") } else { a.dns.join(", ") });
        let t = lines.join("\n");
        self.copy(&t, true);
        self.toast(tr!("Résumé de la carte copié"), Tag::Ok);
    }

    // ========================================================= PRESETS TAB
    fn presets_tab(&mut self, ui: &mut Ui) {
        let p = pal(ui);
        let dark = ui.visuals().dark_mode;
        let mut todo: Vec<LocalJob> = Vec::new();
        egui::SidePanel::left("presets-list")
            .exact_width(374.0)
            .resizable(false)
            .show_separator_line(false)
            .frame(card_frame(dark).outer_margin(Margin { left: 0, right: 14, top: 0, bottom: 0 }))
            .show_inside(ui, |ui| {
                ui.horizontal(|ui| {
                    label(ui, tr!("Mes presets"), f_h2(), p.text);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if Btn::primary(tr!("+ Nouveau")).height(30.0).show(ui).clicked() {
                            todo.push(Box::new(|s: &mut App| s.new_preset()));
                        }
                    });
                });
                ui.add_space(4.0);
                entry(ui, &mut self.preset_search, &tr!("Rechercher…"), 0.0);
                ui.add_space(4.0);
                egui::TopBottomPanel::bottom("presets-io").frame(Frame::new()).show_inside(ui, |ui| {
                    ui.add_space(6.0);
                    ui.columns(2, |c| {
                        let w = c[0].available_width();
                        if Btn::new(tr!("Importer…")).height(30.0).width(w).show(&mut c[0]).clicked() {
                            todo.push(Box::new(|s: &mut App| s.import_presets()));
                        }
                        if Btn::new(tr!("Exporter…")).height(30.0).width(w).show(&mut c[1]).clicked() {
                            todo.push(Box::new(|s: &mut App| s.export_presets()));
                        }
                    });
                    ui.vertical_centered(|ui| label_wrap(ui, tr!("Double-clic : appliquer (carte par défaut, sinon sélectionnée)"), f_small(), p.muted));
                });
                egui::CentralPanel::default().frame(Frame::new()).show_inside(ui, |ui| {
                    egui::ScrollArea::vertical().id_salt("presets-scroll").auto_shrink([false, false]).show(ui, |ui| {
                        ui.set_width(ui.available_width() - 6.0);
                        self.preset_cards(ui, &mut todo);
                    });
                });
            });
        egui::CentralPanel::default().frame(card_frame(dark)).show_inside(ui, |ui| {
            let sel = self.selected_preset.clone().and_then(|id| self.presets.get(&id).cloned());
            label(ui, sel.as_ref().map(|p| p.name.clone()).unwrap_or_else(|| tr!("Aucun preset")), f_h2(), p.text);
            ui.add_space(6.0);
            ui.columns(2, |c| {
                label(&mut c[0], tr!("Nom"), f_small(), p.muted);
                entry_enabled(&mut c[0], sel.is_some(), &mut self.pe_name, &tr!("Nom du preset"), 0.0);
                label(&mut c[1], tr!("Description"), f_small(), p.muted);
                entry_enabled(&mut c[1], sel.is_some(), &mut self.pe_desc, &tr!("Notes (lieu, équipement, VLAN…)"), 0.0);
            });
            ui.add_space(4.0);
            label(ui, tr!("Carte par défaut (appliquer, double-clic, zone de notification)"), f_small(), p.muted);
            let mut opts = vec![no_target()];
            if let Some(r) = sel.as_ref().and_then(|p| p.adapter.clone()) {
                if self.preset_adapter_of(&r).is_none() {
                    opts.push(tr!("{0} (absente)", &r.name));
                }
            }
            opts.extend(self.adapters.iter().map(|a| a.name.clone()));
            let w = (ui.available_width() / 2.0 - 8.0).max(200.0);
            if let Some(v) = combo(ui, "pe-default", &self.pe_default.clone(), &opts, w) {
                self.pe_default = v;
            }
            egui::TopBottomPanel::bottom("pe-actions").frame(Frame::new()).show_inside(ui, |ui| {
                ui.add_space(8.0);
                let en = sel.is_some();
                ui.horizontal(|ui| {
                    if Btn::success(tr!("Enregistrer")).width(120.0).enabled(en).show(ui).clicked() {
                        todo.push(Box::new(|s: &mut App| s.save_preset_edit()));
                    }
                    if Btn::new(tr!("Dupliquer")).enabled(en).show(ui).clicked() {
                        todo.push(Box::new(|s: &mut App| s.duplicate_preset()));
                    }
                    if Btn::new("↑").width(34.0).enabled(en).show(ui).clicked() {
                        todo.push(Box::new(|s: &mut App| s.move_preset(-1)));
                    }
                    if Btn::new("↓").width(34.0).enabled(en).show(ui).clicked() {
                        todo.push(Box::new(|s: &mut App| s.move_preset(1)));
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if Btn::danger(tr!("Supprimer")).enabled(en).show(ui).clicked() {
                            todo.push(Box::new(|s: &mut App| s.delete_preset()));
                        }
                    });
                });
                ui.add_space(10.0);
                separator(ui);
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    label(ui, tr!("Appliquer à"), f_body(), p.muted);
                    let names: Vec<String> = if self.adapters.is_empty() { vec!["—".into()] } else { self.adapters.iter().map(|a| a.name.clone()).collect() };
                    if let Some(v) = combo(ui, "pe-target", &self.pe_target.clone(), &names, 260.0) {
                        self.pe_target = v;
                    }
                    let can = self.admin && !self.adapters.is_empty() && en && !self.applying;
                    if Btn::primary(tr!("Appliquer")).width(120.0).height(36.0).enabled(can).show(ui).clicked() {
                        todo.push(Box::new(|s: &mut App| s.apply_preset_edit()));
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if Btn::ghost(tr!("Vers l'éditeur")).show(ui).clicked() {
                            todo.push(Box::new(|s: &mut App| s.preset_to_editor()));
                        }
                    });
                });
            });
            egui::CentralPanel::default().frame(Frame::new().inner_margin(Margin { left: 0, right: 0, top: 12, bottom: 0 })).show_inside(ui, |ui| {
                egui::ScrollArea::vertical().id_salt("pe-scroll").auto_shrink([false, false]).show(ui, |ui| {
                    ui.set_width(ui.available_width() - 10.0);
                    ui.add_enabled_ui(sel.is_some(), |ui| self.pe_form.show(ui));
                });
            });
        });
        for f in todo {
            f(self);
        }
    }

    fn preset_cards(&self, ui: &mut Ui, todo: &mut Vec<LocalJob>) {
        let p = pal(ui);
        let q = self.preset_search.trim().to_lowercase();
        let shown: Vec<&store::Preset> = self
            .presets
            .presets
            .iter()
            .filter(|pr| q.is_empty() || format!("{} {} {}", pr.name, pr.description, store::summarize(&pr.config)).to_lowercase().contains(&q))
            .collect();
        if shown.is_empty() {
            ui.add_space(20.0);
            ui.vertical_centered(|ui| muted(ui, if q.is_empty() { tr!("Aucun preset") } else { tr!("Aucun résultat") }));
        }
        for pr in shown {
            let sel = Some(&pr.id) == self.selected_preset.as_ref();
            let dhcp = pr.config.is_dhcp();
            let summ = store::summarize(&pr.config);
            let summ = if summ == "DHCP" { tr!("Adresse attribuée automatiquement") } else { summ };
            let target_txt = match &pr.adapter {
                Some(r) => match self.preset_adapter_of(r) {
                    Some(t) => format!("→ {}", t.name),
                    None => tr!("→ {0} (absente)", &r.name),
                },
                None => String::new(),
            };
            let details: Vec<String> = [target_txt, pr.description.clone()].into_iter().filter(|x| !x.is_empty()).collect();
            let r = clickable_card(ui, egui::Id::new(("preset", &pr.id)), sel, p.surface2, |ui| {
                ui.horizontal_top(|ui| {
                    let (bg, fg) = if dhcp { (p.accent_soft, p.accent) } else { (p.orange_soft, p.orange) };
                    // badge à largeur fixe : un layout centré prendrait toute la largeur de la carte
                    let (rect, _) = ui.allocate_exact_size(egui::vec2(44.0, 20.0), Sense::hover());
                    ui.painter().rect_filled(rect, 5.0, bg);
                    let badge = if dhcp { "DHCP".to_string() } else { tr!("FIXE") };
                    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, badge, f_bold(11.0), fg);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.add(egui::Label::new(txt(pr.name.clone(), f_h3(), p.text)).truncate());
                        ui.add(egui::Label::new(txt(summ, if dhcp { f_small() } else { f_mono_small() }, p.muted)).truncate());
                        if !details.is_empty() {
                            label_wrap(ui, details.join("  ·  "), f_small(), p.muted);
                        }
                    });
                });
            });
            if r.double_clicked() {
                let id = pr.id.clone();
                todo.push(Box::new(move |s: &mut App| s.apply_preset_quick(&id)));
            } else if r.clicked() {
                let id = pr.id.clone();
                todo.push(Box::new(move |s: &mut App| s.select_preset(&id)));
            }
            ui.add_space(3.0);
        }
    }

    fn preset_adapter_of(&self, r: &AdapterRef) -> Option<&Adapter> {
        self.adapters.iter().find(|a| !r.guid.is_empty() && a.guid == r.guid).or_else(|| self.adapters.iter().find(|a| a.name == r.name))
    }

    /// Carte par défaut d'un preset : par GUID, sinon par nom (presets importés d'un autre poste).
    pub fn preset_adapter(&self, pid: &str) -> Option<&Adapter> {
        let r = self.presets.get(pid)?.adapter.as_ref()?;
        self.preset_adapter_of(r)
    }

    fn presets_changed(&mut self, select: Option<String>) {
        if select.is_some() {
            self.selected_preset = select;
        }
        if let Some(id) = &self.selected_preset {
            if self.presets.get(id).is_none() {
                self.selected_preset = None;
            }
        }
        if self.selected_preset.is_none() {
            self.selected_preset = self.presets.presets.first().map(|p| p.id.clone());
        }
        self.load_preset_editor();
    }

    fn select_preset(&mut self, id: &str) {
        if Some(id) != self.selected_preset.as_deref() {
            self.selected_preset = Some(id.to_string());
            self.load_preset_editor();
        }
    }

    fn load_preset_editor(&mut self) {
        let pr = self.selected_preset.as_ref().and_then(|id| self.presets.get(id)).cloned();
        self.pe_name = pr.as_ref().map(|p| p.name.clone()).unwrap_or_default();
        self.pe_desc = pr.as_ref().map(|p| p.description.clone()).unwrap_or_default();
        if let Some(p) = &pr {
            self.pe_form.set_config(&p.config);
        }
        self.update_preset_target();
        let target = pr.as_ref().and_then(|p| p.adapter.as_ref()).and_then(|r| self.preset_adapter_of(r)).map(|a| a.name.clone());
        let r = pr.as_ref().and_then(|p| p.adapter.clone());
        self.pe_default = match (&target, &r) {
            (Some(t), _) => t.clone(),
            (None, Some(r)) => tr!("{0} (absente)", &r.name),
            _ => no_target(),
        };
        if let Some(t) = target {
            self.pe_target = t;
        }
    }

    fn update_preset_target(&mut self) {
        let names: Vec<String> = self.adapters.iter().map(|a| a.name.clone()).collect();
        if !names.contains(&self.pe_target) {
            self.pe_target = self.selected().map(|a| a.name.clone()).or_else(|| names.first().cloned()).unwrap_or("—".into());
        }
    }

    fn new_preset(&mut self) {
        let p = self.presets.add(&tr!("Nouveau preset"), Config::default(), "");
        self.presets_changed(Some(p.id));
    }

    fn save_preset_edit(&mut self) {
        let Some(id) = self.selected_preset.clone() else { return };
        let Some(pr) = self.presets.get(&id).cloned() else { return };
        let cfg = self.pe_form.get_config();
        let (errors, _) = nb::validate_config(&cfg);
        if !errors.is_empty() {
            self.info(tr!("Preset invalide"), tr!("Corrige les erreurs avant d'enregistrer :"), errors.join("\n"));
            return;
        }
        let mut name = self.pe_name.trim().to_string();
        if name.is_empty() {
            name = pr.name.clone();
        }
        if name != pr.name && self.presets.by_name(&name).is_some() {
            name = self.presets.unique_name(&name);
        }
        let default = self.adapters.iter().find(|a| a.name == self.pe_default);
        let r = match default {
            Some(a) => Some(AdapterRef { guid: a.guid.clone(), name: a.name.clone() }),
            None if self.pe_default != no_target() && !self.pe_default.is_empty() => pr.adapter.clone(),
            None => None,
        };
        self.presets.update(&id, name.clone(), self.pe_desc.trim().to_string(), cfg, r);
        self.presets_changed(None);
        self.toast(tr!("Preset « {0} » enregistré", name), Tag::Ok);
    }

    fn duplicate_preset(&mut self) {
        let Some(pr) = self.selected_preset.as_ref().and_then(|id| self.presets.get(id)).cloned() else { return };
        let n = self.presets.add(&tr!("{0} (copie)", &pr.name), pr.config.clone(), &pr.description);
        self.presets_changed(Some(n.id));
    }

    fn delete_preset(&mut self) {
        let Some(pr) = self.selected_preset.as_ref().and_then(|id| self.presets.get(id)).cloned() else { return };
        self.confirm(
            tr!("Supprimer le preset ?"),
            tr!("« {0} » sera définitivement supprimé.", &pr.name),
            tr!("Supprimer"),
            Kind::Danger,
            "",
            move |s| {
                s.presets.delete(&pr.id);
                s.selected_preset = None;
                s.presets_changed(None);
                s.toast(tr!("Preset supprimé"), Tag::Ok);
            },
        );
    }

    fn move_preset(&mut self, delta: i32) {
        if let Some(id) = self.selected_preset.clone() {
            self.presets.move_by(&id, delta);
            self.presets_changed(None);
        }
    }

    fn apply_preset_edit(&mut self) {
        let Some(pr) = self.selected_preset.as_ref().and_then(|id| self.presets.get(id)).cloned() else { return };
        if let Some(t) = self.adapters.iter().find(|a| a.name == self.pe_target).cloned() {
            let cfg = self.pe_form.get_config();
            self.apply(t, cfg, tr!("Preset « {0} »", &pr.name));
        }
    }

    fn apply_preset_quick(&mut self, id: &str) {
        let Some(pr) = self.presets.get(id).cloned() else { return };
        let a = self.preset_adapter(id).cloned().or_else(|| self.selected().cloned());
        if let Some(a) = a {
            self.apply(a, pr.config.clone(), tr!("Preset « {0} »", &pr.name));
        }
    }

    fn preset_to_editor(&mut self) {
        let c = self.pe_form.get_config();
        self.form.set_config(&c);
        self.tab = Tab::Config;
        self.toast(tr!("Preset chargé dans l'éditeur"), Tag::Ok);
    }

    fn import_presets(&mut self) {
        let Some(path) = rfd::FileDialog::new().set_title(tr!("Importer des presets")).add_filter("JSON", &["json"]).pick_file() else { return };
        match self.presets.import_file(&path) {
            Ok(n) => {
                self.presets_changed(None);
                self.toast(tr!("{0} preset(s) importé(s)", n), Tag::Ok);
                self.log(tr!("{0} preset(s) importé(s) depuis {1}", n, path.display()), Tag::None);
            }
            Err(e) => self.info(tr!("Import impossible"), e, ""),
        }
    }

    fn export_presets(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .set_title(tr!("Exporter les presets"))
            .set_file_name("netshift-presets.json")
            .add_filter("JSON", &["json"])
            .save_file()
        else {
            return;
        };
        match self.presets.export(&path) {
            Ok(()) => {
                let n = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                self.toast(tr!("Presets exportés vers {0}", n), Tag::Ok);
            }
            Err(e) => self.toast(tr!("Erreur : {0}", e.to_string()), Tag::Err),
        }
    }

    // ========================================================= HISTORY TAB
    fn history_tab(&mut self, ui: &mut Ui) {
        let p = pal(ui);
        let dark = ui.visuals().dark_mode;
        let mut todo: Vec<LocalJob> = Vec::new();
        let h = ui.available_height();
        egui::TopBottomPanel::bottom("journal-panel")
            .exact_height(h * 0.58)
            .resizable(false)
            .show_separator_line(false)
            .frame(card_frame(dark).outer_margin(Margin { left: 0, right: 0, top: 7, bottom: 0 }))
            .show_inside(ui, |ui| {
                ui.horizontal(|ui| {
                    label(ui, tr!("Journal"), f_h2(), p.text);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if Btn::ghost(tr!("Exporter…")).height(28.0).show(ui).clicked() {
                            todo.push(Box::new(|s: &mut App| s.export_journal()));
                        }
                        if Btn::ghost(tr!("Copier")).height(28.0).show(ui).clicked() {
                            todo.push(Box::new(|s: &mut App| {
                                let t = s.journal.text();
                                s.copy(&t, true);
                                s.toast(tr!("Journal copié"), Tag::Ok);
                            }));
                        }
                        if Btn::ghost(tr!("Vider")).height(28.0).show(ui).clicked() {
                            todo.push(Box::new(|s: &mut App| s.journal.clear()));
                        }
                    });
                });
                ui.add_space(6.0);
                self.journal.show(ui, "journal", None, f_mono());
            });
        egui::CentralPanel::default().frame(card_frame(dark).outer_margin(Margin { left: 0, right: 0, top: 0, bottom: 7 })).show_inside(ui, |ui| {
            ui.horizontal(|ui| {
                label(ui, tr!("Historique des changements"), f_h2(), p.text);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if Btn::ghost(tr!("Effacer")).height(28.0).show(ui).clicked() {
                        todo.push(Box::new(|s: &mut App| {
                            s.confirm(
                                tr!("Effacer l'historique ?"),
                                tr!("La possibilité d'annuler les changements passés sera perdue."),
                                tr!("Effacer"),
                                Kind::Danger,
                                "",
                                |s| s.history.clear(),
                            )
                        }));
                    }
                });
            });
            ui.add_space(6.0);
            egui::ScrollArea::vertical().id_salt("hist").auto_shrink([false, false]).show(ui, |ui| {
                ui.set_width(ui.available_width() - 6.0);
                if self.history.entries.is_empty() {
                    ui.add_space(16.0);
                    ui.vertical_centered(|ui| muted(ui, tr!("Aucun changement enregistré pour l'instant.")));
                }
                for (i, e) in self.history.entries.iter().enumerate() {
                    Frame::new().fill(p.surface2).corner_radius(8).inner_margin(Margin::symmetric(10, 6)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            let (bg, fg, sym) = if e.ok { (p.green_soft, p.green, "✓") } else { (p.red_soft, p.red, "✕") };
                            let (r, _) = ui.allocate_exact_size(egui::vec2(26.0, 26.0), Sense::hover());
                            ui.painter().circle_filled(r.center(), 13.0, bg);
                            ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, sym, f_small_bold(), fg);
                            ui.vertical(|ui| {
                                ui.horizontal(|ui| {
                                    label(ui, e.time.clone(), f_mono_small(), p.muted);
                                    ui.add_space(8.0);
                                    label(ui, format!("{}  ·  {}", e.adapter, e.label), f_h3(), p.text);
                                });
                                label(ui, format!("{}   →   {}", store::summarize(&e.before), store::summarize(&e.after)), f_mono_small(), p.muted);
                            });
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                let target = self.adapters.iter().find(|a| a.description == e.adapter_desc).cloned();
                                let en = target.is_some() && self.admin;
                                if Btn::new(tr!("Réappliquer")).small().height(28.0).enabled(en).show(ui).clicked() {
                                    let (t, c, l) = (target.clone().unwrap(), e.after.clone(), tr!("Réapplication ({0})", &e.time));
                                    todo.push(Box::new(move |s: &mut App| s.apply(t, c, l)));
                                }
                                if Btn::new(tr!("Restaurer l'avant")).small().height(28.0).enabled(en).show(ui).clicked() {
                                    let (t, c, l) = (target.unwrap(), e.before.clone(), tr!("Restauration ({0})", &e.time));
                                    todo.push(Box::new(move |s: &mut App| s.apply(t, c, l)));
                                }
                            });
                        });
                    });
                    let _ = i;
                    ui.add_space(3.0);
                }
            });
        });
        for f in todo {
            f(self);
        }
    }

    fn export_journal(&mut self) {
        let name = format!("netshift-journal-{}.txt", chrono::Local::now().format("%Y%m%d-%H%M"));
        if let Some(path) = rfd::FileDialog::new().set_title(tr!("Exporter le journal")).set_file_name(name).add_filter("Texte", &["txt"]).save_file() {
            match std::fs::write(&path, self.journal.text()) {
                Ok(()) => self.toast(tr!("Journal exporté"), Tag::Ok),
                Err(e) => self.toast(tr!("Erreur : {0}", e.to_string()), Tag::Err),
            }
        }
    }

    // ============================================================ STATUSBAR
    fn statusbar(&mut self, ui: &mut Ui) {
        let p = pal(ui);
        ui.horizontal(|ui| {
            let c = match self.status.1 {
                Tag::Ok => p.green,
                Tag::Err => p.red,
                Tag::Warn => p.orange,
                Tag::None => p.text,
                _ => p.muted,
            };
            ui.add(egui::Label::new(txt(self.status.0.clone(), f_small(), c)).truncate());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if self.admin {
                    pill(ui, tr!("Administrateur"), p.green_soft, p.green);
                } else {
                    pill(ui, tr!("Lecture seule"), p.orange_soft, p.orange);
                }
                if self.busy > 0 || self.refreshing {
                    ui.add(egui::Spinner::new().size(14.0).color(p.accent));
                }
            });
        });
    }

    // ============================================================ ADAPTERS
    pub fn refresh_adapters(&mut self, quiet: bool) {
        if self.refreshing {
            return;
        }
        self.refreshing = true;
        let busy = if quiet { None } else { Some(tr!("Lecture des cartes réseau…")) };
        self.bg(busy, nb::list_adapters, move |s, r| {
            s.refreshing = false;
            match r {
                Ok(adapters) => s.on_adapters(adapters, quiet),
                Err(e) => {
                    s.toast(tr!("Lecture des cartes impossible : {0}", &e), Tag::Err);
                    s.log(tr!("Lecture des cartes impossible : {0}", e), Tag::Err);
                }
            }
        });
    }

    fn on_adapters(&mut self, adapters: Vec<Adapter>, quiet: bool) {
        if !self.adapters.is_empty() && quiet {
            let mut msgs: Vec<(String, Tag)> = Vec::new();
            let mut toast = None;
            for a in &adapters {
                match self.adapters.iter().find(|o| o.guid == a.guid) {
                    Some(o) if o.status != a.status => {
                        msgs.push((format!("{} : {} → {}", a.name, o.status, a.status), if a.up() { Tag::Ok } else { Tag::Warn }));
                        toast = Some(format!("{} : {}", a.name, if a.up() { tr!("connectée") } else { a.status.to_lowercase() }));
                    }
                    Some(o) if o.primary_ip() != a.primary_ip() => {
                        let ip = a.primary_ip().map(|p| format!("{}/{}", p.ip, p.prefix)).unwrap_or_else(|| tr!("aucune"));
                        msgs.push((tr!("{0} : nouvelle adresse {1}", &a.name, ip), Tag::None));
                    }
                    None => msgs.push((tr!("Nouvelle carte détectée : {0} ({1})", &a.name, &a.description), Tag::Accent)),
                    _ => {}
                }
            }
            for (m, t) in msgs {
                self.log(m, t);
            }
            if let Some(t) = toast {
                self.toast(t, Tag::None);
            }
        }
        self.adapters = adapters;
        if !self.selected_guid.as_ref().map(|g| self.adapters.iter().any(|a| &a.guid == g)).unwrap_or(false) {
            self.selected_guid = self
                .adapters
                .iter()
                .find(|a| a.up() && !a.virtual_)
                .or_else(|| self.adapters.first())
                .map(|a| a.guid.clone());
        }
        self.update_preset_target();
        if !quiet {
            self.toast(tr!("{0} carte(s) réseau détectée(s)", self.adapters.len()), Tag::Ok);
            if self.form.ip.is_empty() {
                if let Some(c) = self.selected().map(|a| a.to_config()) {
                    self.form.set_config(&c);
                }
            }
        }
        self.sync_tray();
    }

    fn select_adapter(&mut self, guid: &str) {
        self.selected_guid = Some(guid.to_string());
        self.settings.set("last_adapter", guid);
        if let Some(n) = self.selected().map(|a| a.name.clone()) {
            self.pe_target = n;
        }
    }

    // ================================================================ MISC
    fn create_shortcut(&mut self) {
        let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default();
        let dir = store::app_dir().display().to_string();
        let q = exec::ps_quote;
        let ps = format!(
            "$d=[Environment]::GetFolderPath('Desktop');$s=(New-Object -ComObject WScript.Shell).CreateShortcut((Join-Path $d '{APP_NAME}.lnk'));\
             $s.TargetPath='{}';$s.WorkingDirectory='{}';$s.IconLocation='{},0';$s.Save()",
            q(&exe),
            q(&dir),
            q(&exe)
        );
        self.bg(None, move || exec::run_ps(&ps, 30), |s, (code, out)| {
            if code == 0 {
                s.toast(tr!("Raccourci créé sur le bureau"), Tag::Ok);
            } else {
                s.toast(tr!("Impossible de créer le raccourci"), Tag::Err);
                s.log(out, Tag::Err);
            }
        });
    }

    pub fn notify(&self, msg: String) {
        if let Some(t) = &self.tray {
            t.notify(&msg, APP_NAME);
        }
    }

    /// Publie le contenu du menu de la zone de notification (s'il a changé).
    fn sync_tray(&mut self) {
        let Some(t) = &self.tray else { return };
        let presets: Vec<TrayPreset> = self
            .presets
            .presets
            .iter()
            .map(|p| TrayPreset {
                id: p.id.clone(),
                name: p.name.clone(),
                target: self.preset_adapter(&p.id).map(|a| (a.guid.clone(), a.name.clone())),
            })
            .collect();
        let adapters: Vec<(String, String, String)> = self
            .adapters
            .iter()
            .map(|a| {
                let state = match a.primary_ip() {
                    Some(ip) if a.up() => format!("{}/{}", ip.ip, ip.prefix),
                    _ if a.disabled() => tr!("désactivée"),
                    _ => tr!("déconnectée"),
                };
                (a.guid.clone(), a.name.clone(), format!("{}  {} — {}", if a.up() { "●" } else { "○" }, a.name, state))
            })
            .collect();
        let sig = format!("{:?}{:?}{}", presets.iter().map(|p| (&p.id, &p.name, &p.target)).collect::<Vec<_>>(), adapters, crate::i18n::language());
        if sig == self.tray_sig {
            return;
        }
        self.tray_sig = sig;
        t.set_menu(TrayMenu { presets, adapters });
    }

    pub fn tray_apply(&mut self, pid: String, guid: String) {
        let p = self.presets.get(&pid).cloned();
        let a = self.adapters.iter().find(|x| x.guid == guid).cloned();
        match (p, a) {
            (Some(p), Some(a)) => self.apply(a, p.config.clone(), tr!("Preset « {0} »", &p.name)),
            _ => self.notify(tr!("Preset ou carte introuvable")),
        }
    }

    fn set_lang(&mut self, label: &str) {
        let Some((code, _)) = crate::i18n::LANGUAGES.iter().find(|l| l.1 == label) else { return };
        if *code == crate::i18n::language() {
            return;
        }
        self.settings.set("lang", *code);
        self.dialog(
            Dialog::new(tr!("Redémarrer NetShift ?"), tr!("La nouvelle langue sera utilisée au prochain démarrage. Redémarrer maintenant ?"))
                .ok(tr!("Redémarrer"))
                .on_ok(|s, _| s.restart()),
        );
        self.toast(tr!("Langue enregistrée : appliquée au prochain démarrage"), Tag::Ok);
    }

    /// Relance l'app (même niveau de droits : un processus lancé par un processus admin est admin).
    fn restart(&mut self) {
        let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default();
        let flag = if self.admin { "--elevated" } else { "--no-elevate" };
        if exec::spawn_detached(&[exe, flag.to_string()]).is_ok() {
            self.quit_app();
        }
    }

    pub fn quit_app(&mut self) {
        self.quitting = true;
        self.ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    fn save_window(&mut self, ctx: &egui::Context) {
        let (inner, outer, maximized) = ctx.input(|i| (i.viewport().inner_rect, i.viewport().outer_rect, i.viewport().maximized.unwrap_or(false)));
        if let (Some(r), Some(o)) = (inner, outer) {
            if !maximized && r.width() > 200.0 {
                self.settings.set(
                    "window",
                    serde_json::json!({"w": r.width(), "h": r.height(), "x": o.min.x, "y": o.min.y}),
                );
            }
        }
        self.settings.set("maximized", maximized);
    }

    fn handle_close(&mut self, ctx: &egui::Context) {
        if !ctx.input(|i| i.viewport().close_requested()) {
            return;
        }
        if !self.quitting && self.settings.get_bool("close_to_tray", false) && self.tray.is_some() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.save_window(ctx);
            tray::hide_window(self.hwnd);
            if !self.tray_hint_shown {
                self.tray_hint_shown = true;
                self.notify(tr!(
                    "NetShift reste disponible dans la zone de notification (clic droit pour les presets, « Quitter » pour fermer)."
                ));
            }
            return;
        }
        self.save_window(ctx);
        if let Some(t) = self.tray.take() {
            t.stop();
        }
        self.tools.shutdown();
        exec::close_ps();
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        if self.dialogs.is_empty() {
            if ctx.input(|i| i.key_pressed(egui::Key::F5)) {
                self.refresh_adapters(false);
            }
            if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::Enter)) && self.tab == Tab::Config {
                self.apply_editor();
            }
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.pump();
        self.handle_close(ctx);
        self.shortcuts(ctx);
        let p = pal_ctx(ctx);

        egui::SidePanel::left("sidebar")
            .exact_width(300.0)
            .resizable(false)
            .show_separator_line(false)
            .frame(Frame::new().fill(p.sidebar))
            .show(ctx, |ui| self.sidebar(ui));
        egui::TopBottomPanel::bottom("statusbar")
            .exact_height(34.0)
            .show_separator_line(false)
            .frame(Frame::new().fill(p.bg).inner_margin(Margin { left: 20, right: 20, top: 6, bottom: 8 }))
            .show(ctx, |ui| self.statusbar(ui));
        egui::CentralPanel::default()
            .frame(Frame::new().fill(p.bg).inner_margin(Margin { left: 20, right: 20, top: 16, bottom: 0 }))
            .show(ctx, |ui| self.main_area(ui));

        if let Some(d) = self.dialogs.front_mut() {
            if let Some(ok) = d.show(ctx) {
                let mut d = self.dialogs.pop_front().unwrap();
                if ok {
                    if let Some(f) = d.on_ok.take() {
                        let vals = d.fields.iter().map(|f| f.value.clone()).collect();
                        f(self, vals);
                    }
                }
            }
        }
        if let Some(w) = &mut self.text_window {
            if !w.show(ctx) {
                self.text_window = None;
            }
        }
        self.sync_tray();

        // prochains réveils (minuteries, auto-actualisation, capture)
        let now = Instant::now();
        let mut next = self.next_auto;
        for (t, _) in &self.timers {
            next = next.min(*t);
        }
        if let Some(t) = self.status_until {
            next = next.min(t);
        }
        let mut wait = next.saturating_duration_since(now);
        if self.tools.needs_tick() {
            wait = wait.min(Duration::from_millis(200));
        }
        if self.vpn.needs_tick(self.tab == Tab::Vpn) {
            wait = wait.min(Duration::from_secs(5));
        }
        ctx.request_repaint_after(wait.max(Duration::from_millis(16)));
    }
}
