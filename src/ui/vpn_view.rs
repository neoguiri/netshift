//! Onglet VPN : liste des connexions VPN Windows, éditeur, connexion / déconnexion.

use std::time::{Duration, Instant};

use eframe::egui::{self, Frame, Margin, Ui};

use super::app::App;
use super::*;
use crate::tr;
use crate::vpn::{self, Vpn, VpnConfig};

const NEW: &str = "__new__";

pub struct VpnView {
    vpns: Vec<Vpn>,
    selected: Option<String>, // clé Vpn::key, ou NEW
    busy: bool,
    loading: bool,
    last_refresh: Instant,
    // éditeur
    name: String,
    server: String,
    tunnel: String,
    auth: String,
    enc: String,
    psk: String,
    dns: String,
    split: bool,
    remember: bool,
    all_users: bool,
    routes: String,
}

impl Default for VpnView {
    fn default() -> Self {
        let mut v = VpnView {
            vpns: Vec::new(),
            selected: None,
            busy: false,
            loading: false,
            last_refresh: Instant::now(),
            name: String::new(),
            server: String::new(),
            tunnel: String::new(),
            auth: String::new(),
            enc: String::new(),
            psk: String::new(),
            dns: String::new(),
            split: false,
            remember: true,
            all_users: false,
            routes: String::new(),
        };
        v.load_editor(&VpnConfig::default());
        v
    }
}

fn key_of(map: &[(&'static str, String)], label: &str) -> String {
    map.iter().find(|(_, l)| l == label).map(|(k, _)| k.to_string()).unwrap_or_else(|| label.to_string())
}

fn labels(map: &[(&'static str, String)]) -> Vec<String> {
    map.iter().map(|(_, l)| l.clone()).collect()
}

/// Exécute `f` sur la vue VPN sortie de l'application (pour les rappels différés).
fn with(a: &mut App, f: impl FnOnce(&mut VpnView, &mut App)) {
    let mut v = std::mem::take(&mut a.vpn);
    f(&mut v, a);
    a.vpn = v;
}

impl VpnView {
    pub fn needs_tick(&self, on_tab: bool) -> bool {
        on_tab
    }

    /// Relit la liste des VPN (appelable depuis l'application).
    pub fn refresh(app: &mut App, quiet: bool) {
        with(app, |v, a| v.refresh_from(a, quiet));
    }

    fn refresh_from(&mut self, app: &mut App, quiet: bool) {
        if self.busy || self.loading {
            return;
        }
        self.loading = true;
        self.last_refresh = Instant::now();
        let busy = if quiet { None } else { Some(tr!("Lecture des connexions VPN…")) };
        app.bg(busy, vpn::list_vpns, move |a, r| {
            a.vpn.loading = false;
            a.vpn.last_refresh = Instant::now();
            match r {
                Ok(vpns) => with(a, |v, _| v.on_list(vpns)),
                Err(e) => a.toast(tr!("Lecture des VPN impossible : {0}", e), Tag::Err),
            }
        });
    }

    fn on_list(&mut self, vpns: Vec<Vpn>) {
        self.vpns = vpns;
        if let Some(sel) = &self.selected {
            if sel != NEW && self.current().is_none() {
                self.selected = None;
            }
        }
        if self.selected.is_none() {
            match self.vpns.first().map(|v| v.key()) {
                Some(k) => self.select(&k),
                None => self.new_vpn(None),
            }
        }
    }

    fn current(&self) -> Option<&Vpn> {
        let sel = self.selected.as_ref()?;
        self.vpns.iter().find(|v| &v.key() == sel)
    }

    fn select(&mut self, key: &str) {
        self.selected = Some(key.to_string());
        if let Some(c) = self.current().map(|v| v.to_cfg()) {
            self.load_editor(&c);
        }
    }

    fn new_vpn(&mut self, template: Option<VpnConfig>) {
        self.selected = Some(NEW.into());
        self.load_editor(&template.unwrap_or_default());
    }

    fn load_editor(&mut self, c: &VpnConfig) {
        self.name = c.name.clone();
        self.server = c.server.clone();
        self.dns = c.dns_suffix.clone();
        self.psk.clear();
        self.tunnel = vpn::label_of(&vpn::tunnel_types(), &c.tunnel);
        self.auth = vpn::label_of(&vpn::auth_methods(), &c.auth);
        self.enc = vpn::label_of(&vpn::encryption_levels(), &c.encryption);
        self.split = c.split;
        self.remember = c.remember;
        self.all_users = c.all_users;
        self.routes = c.routes.join("\n");
    }

    fn form(&self) -> VpnConfig {
        VpnConfig {
            name: self.name.trim().to_string(),
            server: self.server.trim().to_string(),
            tunnel: key_of(&vpn::tunnel_types(), &self.tunnel),
            auth: key_of(&vpn::auth_methods(), &self.auth),
            encryption: key_of(&vpn::encryption_levels(), &self.enc),
            psk: self.psk.clone(),
            dns_suffix: self.dns.trim().to_string(),
            split: self.split,
            remember: self.remember,
            all_users: self.all_users,
            routes: self.routes.lines().map(|r| r.trim().to_string()).filter(|r| !r.is_empty()).collect(),
        }
    }

    fn existing_names(&self, exclude: Option<&Vpn>) -> Vec<String> {
        let scope = exclude.map(|v| v.all_users).unwrap_or(self.all_users);
        self.vpns
            .iter()
            .filter(|v| v.all_users == scope && Some(v.key()) != exclude.map(|e| e.key()))
            .map(|v| v.name.clone())
            .collect()
    }

    // ===================================================================== vue
    pub fn show(&mut self, app: &mut App, ui: &mut Ui) {
        if app.settings.get_bool("auto_refresh", true)
            && !self.busy
            && !self.loading
            && self.last_refresh.elapsed() >= Duration::from_secs(5)
            && app.window_visible()
        {
            self.refresh_from(app, true);
        }
        let p = pal(ui);
        let dark = ui.visuals().dark_mode;
        let mut todo: Vec<Box<dyn FnOnce(&mut VpnView, &mut App)>> = Vec::new();

        // ---------------------------------------------------------- liste
        egui::SidePanel::left("vpn-list")
            .exact_width(360.0)
            .resizable(false)
            .show_separator_line(false)
            .frame(card_frame(dark).outer_margin(Margin { left: 0, right: 14, top: 0, bottom: 0 }))
            .show_inside(ui, |ui| {
                ui.horizontal(|ui| {
                    label(ui, tr!("Connexions VPN"), f_h2(), p.text);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if Btn::primary(tr!("+ Nouvelle")).height(30.0).show(ui).clicked() {
                            todo.push(Box::new(|v, _| v.new_vpn(None)));
                        }
                        if Btn::ghost("⟳").width(30.0).height(30.0).font(egui::FontId::proportional(15.0)).show(ui).clicked() {
                            todo.push(Box::new(|v, a| v.refresh_from(a, false)));
                        }
                    });
                });
                ui.add_space(6.0);
                egui::TopBottomPanel::bottom("vpn-note").frame(Frame::new()).show_inside(ui, |ui| {
                    ui.add_space(6.0);
                    label_wrap(
                        ui,
                        tr!("Les clients tiers (WireGuard, OpenVPN, AnyConnect…) apparaissent\ndans la liste des cartes avec le type « VPN ».").replace('\n', " "),
                        f_small(),
                        p.muted,
                    );
                });
                egui::CentralPanel::default().frame(Frame::new()).show_inside(ui, |ui| {
                    egui::ScrollArea::vertical().id_salt("vpn-scroll").auto_shrink([false, false]).show(ui, |ui| {
                        ui.set_width(ui.available_width() - 6.0);
                        if self.vpns.is_empty() {
                            ui.add_space(24.0);
                            ui.vertical_centered(|ui| {
                                let t = if self.loading {
                                    tr!("Lecture des connexions VPN…")
                                } else {
                                    tr!("Aucune connexion VPN Windows.\nCrée-en une avec « + Nouvelle ».")
                                };
                                muted(ui, t)
                            });
                        }
                        for v in &self.vpns {
                            let key = v.key();
                            let sel = self.selected.as_ref() == Some(&key);
                            let r = clickable_card(ui, egui::Id::new(("vpn", &key)), sel, p.surface2, |ui| {
                                ui.spacing_mut().item_spacing.y = 1.0;
                                ui.horizontal(|ui| {
                                    label(ui, "●", egui::FontId::proportional(11.0), if v.connected() { p.green } else { p.muted });
                                    ui.add(egui::Label::new(txt(v.name.clone(), f_h3(), p.text)).truncate());
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        Frame::new().fill(p.grey_soft).corner_radius(4).inner_margin(Margin::symmetric(4, 1)).show(ui, |ui| {
                                            label(ui, vpn::label_of(&vpn::tunnel_types(), &v.tunnel), f_bold(9.5), p.muted);
                                        });
                                    });
                                });
                                let sub = if v.connected() && !v.ips.is_empty() {
                                    format!("{}{}{}", v.server, tr!("  · connecté "), v.ips.join(", "))
                                } else if v.connected() {
                                    format!("{}{}", v.server, tr!("  · connecté"))
                                } else {
                                    v.server.clone()
                                };
                                ui.horizontal(|ui| {
                                    ui.add_space(16.0);
                                    ui.add(egui::Label::new(txt(sub, f_mono_small(), if v.connected() { p.green } else { p.muted })).truncate());
                                });
                                ui.horizontal(|ui| {
                                    ui.add_space(16.0);
                                    let scope = if v.all_users { tr!("Tous les utilisateurs") } else { tr!("Utilisateur courant") };
                                    label(ui, scope, f_small(), p.muted);
                                });
                            });
                            if r.double_clicked() {
                                let k = key.clone();
                                todo.push(Box::new(move |v, a| v.toggle_connection(a, &k)));
                            } else if r.clicked() {
                                let k = key.clone();
                                todo.push(Box::new(move |v, _| v.select(&k)));
                            }
                            ui.add_space(3.0);
                        }
                    });
                });
            });

        // ---------------------------------------------------------- éditeur
        egui::CentralPanel::default().frame(card_frame(dark)).show_inside(ui, |ui| {
            let cur = self.current().cloned();
            let editing = cur.is_some();
            ui.horizontal(|ui| {
                label(ui, cur.as_ref().map(|v| v.name.clone()).unwrap_or_else(|| tr!("Nouvelle connexion VPN")), f_h2(), p.text);
                if let Some(v) = &cur {
                    ui.add_space(6.0);
                    if v.connected() {
                        let ips = if v.ips.is_empty() { String::new() } else { format!(" · {}", v.ips.join(", ")) };
                        pill(ui, format!("{}{ips}", tr!("Connecté")), p.green_soft, p.green);
                    } else {
                        pill(ui, tr!("Déconnecté"), p.grey_soft, p.muted);
                    }
                }
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let (on, off) = match &cur {
                    Some(v) => (!v.connected(), v.connected()),
                    None => (false, false),
                };
                if Btn::success(tr!("Connecter")).width(110.0).enabled(on).show(ui).clicked() {
                    todo.push(Box::new(|v, a| v.connect_saved(a, String::new(), String::new())));
                }
                if Btn::new(tr!("Avec identifiants…")).enabled(on).show(ui).clicked() {
                    todo.push(Box::new(|v, a| v.connect_with_creds(a)));
                }
                if Btn::ghost(tr!("Fenêtre Windows")).enabled(on).show(ui).clicked() {
                    todo.push(Box::new(|v, a| v.connect_windows(a)));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if Btn::danger(tr!("Déconnecter")).width(110.0).enabled(off).show(ui).clicked() {
                        todo.push(Box::new(|v, a| v.disconnect(a)));
                    }
                });
            });
            ui.add_space(6.0);

            // validation (toujours visible au-dessus des boutons)
            let mut cfg = self.form();
            let l2tp = cfg.tunnel == "L2tp";
            if !l2tp && !self.psk.is_empty() {
                self.psk.clear();
                cfg.psk.clear();
            }
            let (errors, warns) = vpn::validate(&cfg, &self.existing_names(cur.as_ref()));
            let (fb, fb_color) = if !errors.is_empty() && (!cfg.name.is_empty() || !cfg.server.is_empty()) {
                (format!("✕  {}", errors.join("\n✕  ")), p.red)
            } else if !warns.is_empty() {
                (format!("⚠  {}", warns.join("\n⚠  ")), p.orange)
            } else if !cfg.name.is_empty() && !cfg.server.is_empty() {
                (tr!("✓  Configuration valide"), p.green)
            } else {
                (String::new(), p.muted)
            };

            egui::TopBottomPanel::bottom("vpn-actions").frame(Frame::new()).show_inside(ui, |ui| {
                ui.add_space(6.0);
                if !fb.is_empty() {
                    label_wrap(ui, fb.clone(), f_small(), fb_color);
                    ui.add_space(6.0);
                }
                ui.horizontal(|ui| {
                    let save_txt = if editing { tr!("Enregistrer") } else { tr!("Créer la connexion") };
                    if Btn::primary(save_txt).width(180.0).height(36.0).enabled(app.admin && errors.is_empty() && !self.busy).show(ui).clicked() {
                        todo.push(Box::new(|v, a| v.save(a)));
                    }
                    if Btn::new(tr!("Dupliquer")).height(36.0).enabled(editing).show(ui).clicked() {
                        todo.push(Box::new(|v, _| v.duplicate()));
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if Btn::danger(tr!("Supprimer")).height(36.0).enabled(editing && app.admin && !self.busy).show(ui).clicked() {
                            todo.push(Box::new(|v, a| v.delete(a)));
                        }
                    });
                });
            });

            egui::CentralPanel::default().frame(Frame::new()).show_inside(ui, |ui| {
                egui::ScrollArea::vertical().id_salt("vpn-form").auto_shrink([false, false]).show(ui, |ui| {
                    ui.set_width(ui.available_width() - 10.0);
                    let tunnels = labels(&vpn::tunnel_types());
                    let auths = labels(&vpn::auth_methods());
                    let encs = labels(&vpn::encryption_levels());
                    ui.columns(2, |c| {
                        let w0 = c[0].available_width();
                        label(&mut c[0], tr!("Nom de la connexion"), f_small(), p.muted);
                        entry(&mut c[0], &mut self.name, &tr!("ex. VPN Bureau"), 0.0);
                        label(&mut c[1], tr!("Serveur (nom ou adresse IP)"), f_small(), p.muted);
                        entry(&mut c[1], &mut self.server, &tr!("ex. vpn.example.com"), 0.0);
                        c[0].add_space(6.0);
                        c[1].add_space(6.0);
                        label(&mut c[0], tr!("Type de tunnel"), f_small(), p.muted);
                        if let Some(v) = combo(&mut c[0], "vpn-tunnel", &self.tunnel.clone(), &tunnels, w0 - 8.0) {
                            self.tunnel = v;
                        }
                        label(&mut c[1], tr!("Authentification"), f_small(), p.muted);
                        if let Some(v) = combo(&mut c[1], "vpn-auth", &self.auth.clone(), &auths, w0 - 8.0) {
                            self.auth = v;
                        }
                        c[0].add_space(6.0);
                        c[1].add_space(6.0);
                        label(&mut c[0], tr!("Chiffrement"), f_small(), p.muted);
                        if let Some(v) = combo(&mut c[0], "vpn-enc", &self.enc.clone(), &encs, w0 - 8.0) {
                            self.enc = v;
                        }
                        label(&mut c[1], tr!("Clé pré-partagée (L2TP/IPsec)"), f_small(), p.muted);
                        c[1].add_enabled(
                            l2tp,
                            egui::TextEdit::singleline(&mut self.psk)
                                .password(true)
                                .hint_text(tr!("laisser vide pour ne pas la changer"))
                                .desired_width(f32::INFINITY)
                                .margin(Margin::symmetric(8, 7))
                                .font(f_body()),
                        );
                        c[0].add_space(6.0);
                        label(&mut c[0], tr!("Suffixe DNS (optionnel)"), f_small(), p.muted);
                        entry(&mut c[0], &mut self.dns, &tr!("ex. corp.example"), 0.0);
                    });
                    ui.add_space(12.0);
                    switch(ui, &mut self.split, tr!("Split tunneling (seules les routes ci-dessous passent par le VPN)"), true);
                    switch(ui, &mut self.remember, tr!("Mémoriser les identifiants (Windows)"), true);
                    switch(ui, &mut self.all_users, tr!("Pour tous les utilisateurs du poste (choisi à la création)"), !editing);
                    ui.add_space(10.0);
                    label(ui, tr!("Routes du split tunneling (une par ligne, ex. 10.0.0.0/8)"), f_small(), p.muted);
                    ui.add(
                        egui::TextEdit::multiline(&mut self.routes)
                            .desired_rows(4)
                            .desired_width(f32::INFINITY)
                            .font(f_mono())
                            .text_color(if self.split { p.text } else { p.muted })
                            .margin(Margin::symmetric(8, 6)),
                    );
                });
            });
        });

        for f in todo {
            f(self, app);
        }
    }

    // ================================================================= actions
    fn run(&mut self, app: &mut App, cmds: Vec<String>, what: String, pre_disconnect: Option<Vpn>, select_after: Option<String>) {
        self.busy = true;
        app.log(what.clone(), Tag::Accent);
        let w2 = what.clone();
        app.bg(
            Some(format!("{what}…")),
            move || {
                if let Some(v) = pre_disconnect {
                    vpn::disconnect(&v);
                }
                let mut logs = Vec::new();
                let ok = vpn::run_commands(&cmds, &mut |l| logs.push(l));
                (ok, logs)
            },
            move |a, (ok, logs)| {
                a.vpn.busy = false;
                for line in logs {
                    a.log(format!("   {}", line.replace('\n', "\n   ")), if ok { Tag::Muted } else { Tag::Err });
                }
                if ok {
                    a.toast(w2 + &tr!(" : terminé"), Tag::Ok);
                    if let Some(k) = select_after {
                        a.vpn.selected = Some(k);
                    }
                } else {
                    a.toast(w2 + &tr!(" : échec — voir le journal"), Tag::Err);
                }
                VpnView::refresh(a, true);
            },
        );
    }

    fn save(&mut self, app: &mut App) {
        let cfg = self.form();
        let old = self.current().cloned();
        let (errors, warns) = vpn::validate(&cfg, &self.existing_names(old.as_ref()));
        if !errors.is_empty() {
            app.info(tr!("Connexion invalide"), tr!("Corrige ces points :"), errors.join("\n"));
            return;
        }
        if !warns.is_empty() {
            app.confirm(
                tr!("Enregistrer malgré les avertissements ?"),
                "",
                tr!("Enregistrer"),
                Kind::Primary,
                warns.join("\n"),
                move |a| with(a, |v, a| v.save_connected(a, cfg, old)),
            );
            return;
        }
        self.save_connected(app, cfg, old);
    }

    fn save_connected(&mut self, app: &mut App, cfg: VpnConfig, old: Option<Vpn>) {
        if let Some(o) = old.clone().filter(|o| o.connected()) {
            app.confirm(
                tr!("Déconnecter d'abord ?"),
                tr!(
                    "« {0} » est connecté : Windows ne permet pas de le modifier pendant la connexion. Le déconnecter puis enregistrer ?",
                    &o.name
                ),
                tr!("Déconnecter"),
                Kind::Primary,
                "",
                move |a| with(a, |v, a| v.save_final(a, cfg, old, true)),
            );
            return;
        }
        self.save_final(app, cfg, old, false);
    }

    fn save_final(&mut self, app: &mut App, cfg: VpnConfig, old: Option<Vpn>, disconnect: bool) {
        let scope = old.as_ref().map(|o| o.all_users).unwrap_or(cfg.all_users);
        let new_key = format!("{}:{}", if scope { "all" } else { "me" }, cfg.name);
        let pre = if disconnect { old.clone() } else { None };
        match &old {
            None => {
                let what = tr!("Création du VPN « {0} »", &cfg.name);
                self.run(app, vpn::build_create(&cfg), what, pre, Some(new_key));
            }
            Some(o) if o.name != cfg.name => {
                let o = o.clone();
                app.confirm(
                    tr!("Renommer la connexion ?"),
                    tr!("Windows ne permet pas de renommer un VPN : la connexion sera supprimée puis recréée. Les identifiants mémorisés devront être ressaisis."),
                    tr!("Renommer"),
                    Kind::Primary,
                    "",
                    move |a| {
                        with(a, |v, a| {
                            let what = tr!("Renommage du VPN « {0} » en « {1} »", &o.name, &cfg.name);
                            v.run(a, vpn::build_recreate(&o, &cfg), what, pre, Some(new_key));
                        })
                    },
                );
            }
            Some(o) => {
                let what = tr!("Modification du VPN « {0} »", &o.name);
                self.run(app, vpn::build_update(o, &cfg), what, pre, Some(new_key));
            }
        }
    }

    fn duplicate(&mut self) {
        if let Some(v) = self.current().cloned() {
            let mut c = v.to_cfg();
            c.name = tr!("{0} (copie)", &v.name);
            self.new_vpn(Some(c));
        }
    }

    fn delete(&mut self, app: &mut App) {
        let Some(v) = self.current().cloned() else { return };
        app.confirm(
            tr!("Supprimer la connexion VPN ?"),
            tr!("« {0} » sera supprimée de Windows.", &v.name),
            tr!("Supprimer"),
            Kind::Danger,
            "",
            move |a| {
                with(a, |view, a| {
                    view.selected = None;
                    let pre = if v.connected() { Some(v.clone()) } else { None };
                    let what = tr!("Suppression du VPN « {0} »", &v.name);
                    view.run(a, vec![vpn::build_remove(&v)], what, pre, None);
                })
            },
        );
    }

    fn toggle_connection(&mut self, app: &mut App, key: &str) {
        self.select(key);
        if let Some(v) = self.current() {
            if v.connected() {
                self.disconnect(app);
            } else {
                self.connect_saved(app, String::new(), String::new());
            }
        }
    }

    fn connect_saved(&mut self, app: &mut App, user: String, password: String) {
        let Some(v) = self.current().cloned() else { return };
        let mut msg = tr!("Connexion au VPN « {0} »", &v.name);
        if !user.is_empty() {
            msg += &tr!(" (utilisateur {0})", &user);
        }
        app.log(msg, Tag::Accent);
        let v2 = v.clone();
        app.bg(
            Some(tr!("Connexion à « {0} »…", &v.name)),
            move || vpn::connect(&v2, &user, &password),
            move |a, (ok, out)| {
                a.log(if out.is_empty() { tr!("(pas de sortie)") } else { out.clone() }, if ok { Tag::Muted } else { Tag::Err });
                if ok {
                    a.toast(tr!("Connecté à « {0} »", &v.name), Tag::Ok);
                } else {
                    let first = if out.is_empty() { tr!("Échec") } else { out.lines().next().unwrap_or("").to_string() };
                    a.toast(tr!("Connexion impossible : {0}", first), Tag::Err);
                }
                VpnView::refresh(a, true);
                a.refresh_adapters(true);
            },
        );
    }

    fn connect_with_creds(&mut self, app: &mut App) {
        let Some(v) = self.current().cloned() else { return };
        app.dialog(
            Dialog::new(tr!("Connexion à « {0} »", &v.name), tr!("Utilisés pour cette connexion uniquement ; NetShift ne les enregistre pas."))
                .ok(tr!("Connecter"))
                .kind(Kind::Success)
                .field(tr!("Utilisateur"), "", tr!("DOMAINE\\utilisateur ou utilisateur@domaine"), false)
                .field(tr!("Mot de passe"), "", "", true)
                .require_first()
                .on_ok(move |a, vals| {
                    let (user, pw) = (vals[0].trim().to_string(), vals[1].clone());
                    with(a, |view, a| {
                        view.select(&v.key());
                        view.connect_saved(a, user, pw);
                    });
                }),
        );
    }

    fn connect_windows(&mut self, app: &mut App) {
        if let Some(v) = self.current().cloned() {
            vpn::connect_dialog(&v);
            app.log(tr!("Fenêtre de connexion Windows ouverte pour « {0} »", &v.name), Tag::None);
            app.after(4000, |a| VpnView::refresh(a, true));
        }
    }

    fn disconnect(&mut self, app: &mut App) {
        let Some(v) = self.current().cloned() else { return };
        let v2 = v.clone();
        app.bg(
            Some(tr!("Déconnexion de « {0} »…", &v.name)),
            move || vpn::disconnect(&v2),
            move |a, (ok, out)| {
                let o = if out.is_empty() { "OK".to_string() } else { out };
                a.log(tr!("Déconnexion de « {0} » : {1}", &v.name, o), if ok { Tag::None } else { Tag::Err });
                if ok {
                    a.toast(tr!("« {0} » déconnecté", &v.name), Tag::Ok);
                } else {
                    a.toast(tr!("Déconnexion impossible"), Tag::Err);
                }
                VpnView::refresh(a, true);
                a.refresh_adapters(true);
            },
        );
    }
}
