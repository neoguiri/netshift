//! Formulaire de configuration IP (éditeur et presets).

use eframe::egui::{self, Ui};

use super::{combo, entry_enabled, f_h3, f_mono, f_small, label, label_wrap, mark_invalid, pal, segmented, switch, Btn};
use crate::ipv4::{self, Net};
use crate::netbackend::validate_config;
use crate::store::{Config, V6Config, PUBLIC_DNS};
use crate::tr;

pub fn v6_labels() -> Vec<(&'static str, String)> {
    vec![
        ("unchanged", tr!("Inchangé")),
        ("auto", tr!("Automatique")),
        ("static", tr!("Statique")),
        ("disabled", tr!("Désactivé")),
    ]
}

#[derive(Clone)]
pub struct ConfigForm {
    id: &'static str,
    pub static_mode: bool,
    pub ip: String,
    pub mask: String,
    pub gateway: String,
    pub dns_auto: bool,
    pub dns1: String,
    pub dns2: String,
    pub extra: String,
    pub v6_mode: String,
    pub v6_ip: String,
    pub v6_prefix: String,
    pub v6_gw: String,
    pub v6_dns1: String,
    pub v6_dns2: String,
    pub adv: bool,
    pub metric: String,
    pub dns_suffix: String,
}

impl ConfigForm {
    pub fn new(id: &'static str) -> Self {
        let mut f = ConfigForm {
            id,
            static_mode: true,
            ip: String::new(),
            mask: String::new(),
            gateway: String::new(),
            dns_auto: false,
            dns1: String::new(),
            dns2: String::new(),
            extra: String::new(),
            v6_mode: "unchanged".into(),
            v6_ip: String::new(),
            v6_prefix: "64".into(),
            v6_gw: String::new(),
            v6_dns1: String::new(),
            v6_dns2: String::new(),
            adv: false,
            metric: String::new(),
            dns_suffix: String::new(),
        };
        f.set_config(&Config::default());
        f
    }

    pub fn set_config(&mut self, cfg: &Config) {
        let cfg = cfg.clone().normalized();
        self.static_mode = !cfg.is_dhcp();
        self.ip = cfg.ip.clone();
        self.mask = if cfg.mask.is_empty() && self.static_mode { "255.255.255.0".into() } else { cfg.mask.clone() };
        self.gateway = cfg.gateway.clone();
        self.dns1 = cfg.dns1.clone();
        self.dns2 = cfg.dns2.clone();
        self.extra = cfg.extra_ips.join("\n");
        self.adv = cfg.adv;
        let v6 = &cfg.v6;
        self.v6_mode = if v6_labels().iter().any(|(k, _)| *k == v6.mode) { v6.mode.clone() } else { "unchanged".into() };
        self.v6_ip = v6.ip.clone();
        self.v6_prefix = if v6.mode == "static" { v6.prefix.clone() } else { "64".into() };
        self.v6_gw = v6.gateway.clone();
        self.v6_dns1 = v6.dns1.clone();
        self.v6_dns2 = v6.dns2.clone();
        self.metric = if cfg.metric == "auto" { String::new() } else { cfg.metric.clone() };
        self.dns_suffix = cfg.dns_suffix.clone();
        self.dns_auto = cfg.is_dhcp() && cfg.dns_mode != "static";
    }

    pub fn get_config(&self) -> Config {
        let st = self.static_mode;
        let dns_static = st || !self.dns_auto;
        Config {
            mode: if st { "static" } else { "dhcp" }.into(),
            ip: if st { self.ip.trim().into() } else { String::new() },
            mask: if st { self.mask.trim().into() } else { String::new() },
            gateway: if st { self.gateway.trim().into() } else { String::new() },
            dns_mode: if dns_static { "static" } else { "auto" }.into(),
            dns1: if dns_static { self.dns1.trim().into() } else { String::new() },
            dns2: if dns_static { self.dns2.trim().into() } else { String::new() },
            extra_ips: if st {
                self.extra.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect()
            } else {
                vec![]
            },
            adv: self.adv,
            metric: if self.metric.trim().is_empty() { "auto".into() } else { self.metric.trim().into() },
            dns_suffix: self.dns_suffix.trim().into(),
            v6: self.get_v6(),
        }
    }

    fn get_v6(&self) -> V6Config {
        let mode = self.v6_mode.as_str();
        let st = mode == "static";
        let with_dns = mode == "auto" || st;
        V6Config {
            mode: mode.into(),
            ip: if st { self.v6_ip.trim().into() } else { String::new() },
            prefix: if st {
                let p = self.v6_prefix.trim().trim_start_matches('/');
                if p.is_empty() { "64".into() } else { p.into() }
            } else {
                "64".into()
            },
            gateway: if st { self.v6_gw.trim().into() } else { String::new() },
            dns1: if with_dns { self.v6_dns1.trim().into() } else { String::new() },
            dns2: if with_dns { self.v6_dns2.trim().into() } else { String::new() },
        }
    }

    fn auto_gateway(&mut self) {
        let m = if self.mask.trim().is_empty() { "24" } else { self.mask.trim() };
        if let (Some(ip), Ok(p)) = (ipv4::parse_ip(&self.ip), ipv4::parse_mask(m)) {
            let net = Net::new(ip, p);
            self.gateway = std::net::Ipv4Addr::from(net.addr.wrapping_add(1)).to_string();
        }
    }

    fn mask_hint(&self) -> String {
        if !self.static_mode {
            return String::new();
        }
        match ipv4::parse_mask(&self.mask) {
            Ok(p) => {
                let hosts: u64 = if p < 31 { (1u64 << (32 - p)) - 2 } else { 1u64 << (32 - p) };
                let mut h = tr!("/{0} = {1} · {2:,} hôtes", p, ipv4::prefix_to_mask(p), hosts).replace(',', " ");
                if let Some(ip) = ipv4::parse_ip(&self.ip) {
                    h += &tr!(" · réseau {0}", Net::new(ip, p).network().to_string());
                }
                h
            }
            Err(_) => String::new(),
        }
    }

    /// Dessine le formulaire.
    pub fn show(&mut self, ui: &mut Ui) {
        let p = pal(ui);
        let id = self.id;
        let statique = tr!("Statique");
        let cur = if self.static_mode { statique.clone() } else { "DHCP".to_string() };
        if let Some(v) = segmented(ui, &cur, &["DHCP".to_string(), statique.clone()], super::f_body(), 32.0) {
            self.static_mode = v == statique;
            if self.static_mode {
                self.dns_auto = false;
                if self.mask.is_empty() {
                    self.mask = "255.255.255.0".into();
                }
            }
        }
        ui.add_space(8.0);
        let st = self.static_mode;
        let ip_bad = st && !self.ip.trim().is_empty() && ipv4::parse_ip(&self.ip).is_none();
        let mask_bad = st && !self.mask.trim().is_empty() && ipv4::parse_mask(&self.mask).is_err();
        let gw_bad = st && !self.gateway.trim().is_empty() && ipv4::parse_ip(&self.gateway).is_none();
        let hint = self.mask_hint();
        ui.columns(2, |c| {
            label(&mut c[0], tr!("Adresse IP"), f_small(), p.muted);
            let r = entry_enabled(&mut c[0], st, &mut self.ip, "192.168.1.50", 0.0);
            mark_invalid(&c[0], &r, ip_bad);
            label(&mut c[1], tr!("Masque  (255.255.255.0 ou /24)"), f_small(), p.muted);
            let r = entry_enabled(&mut c[1], st, &mut self.mask, "255.255.255.0", 0.0);
            mark_invalid(&c[1], &r, mask_bad);
            label(&mut c[1], hint, f_small(), p.muted);
        });
        label(ui, tr!("Passerelle"), f_small(), p.muted);
        ui.columns(2, |c| {
            c[0].horizontal(|ui| {
                let w = ui.available_width() - 48.0;
                let r = entry_enabled(ui, st, &mut self.gateway, &tr!("optionnelle"), w);
                mark_invalid(ui, &r, gw_bad);
                if Btn::new(".1").width(40.0).height(32.0).enabled(st).show(ui).on_hover_text(tr!("Passerelle")).clicked() {
                    self.auto_gateway();
                }
            });
        });

        // DNS
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            label(ui, tr!("Serveurs DNS"), f_h3(), p.text);
            ui.add_space(10.0);
            switch(ui, &mut self.dns_auto, tr!("Automatiques (DHCP)"), !st);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let mut opts = vec![tr!("DNS publics…")];
                opts.extend(PUBLIC_DNS.iter().map(|d| d.0.to_string()));
                if let Some(name) = combo(ui, (id, "dnspub"), &opts[0], &opts, 140.0) {
                    if let Some((_, a, b)) = PUBLIC_DNS.iter().find(|d| d.0 == name) {
                        self.dns_auto = false;
                        self.dns1 = a.to_string();
                        self.dns2 = b.to_string();
                    }
                }
            });
        });
        if st {
            self.dns_auto = false;
        }
        let dns_on = st || !self.dns_auto;
        let d1_bad = dns_on && !self.dns1.trim().is_empty() && ipv4::parse_ip(&self.dns1).is_none();
        let d2_bad = dns_on && !self.dns2.trim().is_empty() && ipv4::parse_ip(&self.dns2).is_none();
        ui.columns(2, |c| {
            label(&mut c[0], tr!("DNS primaire"), f_small(), p.muted);
            let r = entry_enabled(&mut c[0], dns_on, &mut self.dns1, &tr!("ex. 1.1.1.1"), 0.0);
            mark_invalid(&c[0], &r, d1_bad);
            label(&mut c[1], tr!("DNS secondaire"), f_small(), p.muted);
            let r = entry_enabled(&mut c[1], dns_on, &mut self.dns2, &tr!("optionnel"), 0.0);
            mark_invalid(&c[1], &r, d2_bad);
        });

        ui.add_space(8.0);
        label(ui, tr!("IP supplémentaires (une par ligne, ex. 10.0.0.5/24)"), f_small(), p.muted);
        ui.add_enabled(
            st,
            egui::TextEdit::multiline(&mut self.extra)
                .desired_rows(2)
                .desired_width(f32::INFINITY)
                .font(f_mono())
                .text_color(if st { p.text } else { p.muted }),
        );

        // IPv6
        ui.add_space(12.0);
        let labels = v6_labels();
        ui.horizontal(|ui| {
            label(ui, "IPv6", f_h3(), p.text);
            ui.add_space(10.0);
            let cur = labels.iter().find(|(k, _)| *k == self.v6_mode).map(|l| l.1.clone()).unwrap_or_default();
            let opts: Vec<String> = labels.iter().map(|l| l.1.clone()).collect();
            if let Some(v) = segmented(ui, &cur, &opts, f_small(), 28.0) {
                if let Some((k, _)) = labels.iter().find(|l| l.1 == v) {
                    self.v6_mode = k.to_string();
                }
            }
        });
        if self.v6_mode == "auto" || self.v6_mode == "static" {
            let st6 = self.v6_mode == "static";
            ui.columns(2, |c| {
                label(&mut c[0], tr!("Adresse IPv6"), f_small(), p.muted);
                entry_enabled(&mut c[0], st6, &mut self.v6_ip, &tr!("ex. 2001:db8:10::25"), 0.0);
                label(&mut c[1], tr!("Longueur de préfixe"), f_small(), p.muted);
                entry_enabled(&mut c[1], st6, &mut self.v6_prefix, "64", 0.0);
            });
            ui.columns(2, |c| {
                label(&mut c[0], tr!("Passerelle IPv6 (souvent fe80::1)"), f_small(), p.muted);
                entry_enabled(&mut c[0], st6, &mut self.v6_gw, &tr!("optionnelle"), 0.0);
            });
            ui.columns(2, |c| {
                label(&mut c[0], tr!("DNS IPv6 primaire (vide = automatiques)"), f_small(), p.muted);
                entry_enabled(&mut c[0], true, &mut self.v6_dns1, &tr!("ex. 2606:4700:4700::1111"), 0.0);
                label(&mut c[1], tr!("DNS IPv6 secondaire"), f_small(), p.muted);
                entry_enabled(&mut c[1], true, &mut self.v6_dns2, &tr!("optionnel"), 0.0);
            });
            let hint = if st6 {
                tr!("La découverte de routeur est désactivée : seule l'adresse ci-dessus est utilisée (l'adresse de lien local fe80:: est conservée).")
            } else {
                tr!("Adresses obtenues automatiquement (annonces du routeur / DHCPv6). Les DNS IPv6 restent automatiques si les champs DNS sont vides.")
            };
            label_wrap(ui, hint, f_small(), p.muted);
        }

        ui.add_space(10.0);
        switch(ui, &mut self.adv, tr!("Options avancées : métrique d'interface et suffixe DNS"), true);
        if self.adv {
            ui.columns(2, |c| {
                label(&mut c[0], tr!("Métrique (auto ou 1–9999, plus petit = prioritaire)"), f_small(), p.muted);
                entry_enabled(&mut c[0], true, &mut self.metric, "auto", 0.0);
                label(&mut c[1], tr!("Suffixe DNS de la connexion"), f_small(), p.muted);
                entry_enabled(&mut c[1], true, &mut self.dns_suffix, &tr!("ex. corp.example (vide = aucun)"), 0.0);
            });
        }

        // Validation en direct
        let cfg = self.get_config();
        let (errors, warns) = validate_config(&cfg);
        let has_input = cfg.is_dhcp() || !cfg.ip.is_empty();
        ui.add_space(6.0);
        if !errors.is_empty() && has_input {
            label_wrap(ui, format!("✕  {}", errors.join("\n✕  ")), f_small(), p.red);
        } else if !warns.is_empty() {
            label_wrap(ui, format!("⚠  {}", warns.join("\n⚠  ")), f_small(), p.orange);
        } else if has_input {
            label(ui, tr!("✓  Configuration valide"), f_small(), p.green);
        }
    }
}
