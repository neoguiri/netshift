//! NetShift — gestionnaire de configurations réseau pour Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
// sv![] (vec de String) dans les commandes, fermetures différées de l'interface, branches DHCP/statique
#![allow(clippy::useless_vec, clippy::type_complexity, clippy::needless_late_init)]

mod i18n;
mod capture;
mod exec;
mod ipv4;
mod netbackend;
mod nettools;
mod store;
mod tray;
mod ui;
mod vpn;

use eframe::egui;

/// Taille et position de la fenêtre enregistrées (format Rust, ou « 1320x840+10+20 » de la version Python).
fn saved_geometry() -> (egui::Vec2, Option<egui::Pos2>, bool) {
    let s = store::Settings::new(&store::data_dir());
    let mut size = egui::vec2(1320.0, 840.0);
    let mut pos = None;
    if let Some(w) = s.data.get("window").and_then(|v| v.as_object()) {
        let f = |k: &str| w.get(k).and_then(|v| v.as_f64()).map(|v| v as f32);
        if let (Some(w), Some(h)) = (f("w"), f("h")) {
            size = egui::vec2(w.max(1120.0), h.max(720.0));
        }
        if let (Some(x), Some(y)) = (f("x"), f("y")) {
            pos = Some(egui::pos2(x, y));
        }
    } else if let Some(g) = s.get_str("geometry") {
        let (wh, xy) = g.split_once('+').map(|(a, b)| (a.to_string(), Some(b.to_string()))).unwrap_or((g.clone(), None));
        if let Some((w, h)) = wh.split_once('x') {
            if let (Ok(w), Ok(h)) = (w.parse::<f32>(), h.parse::<f32>()) {
                size = egui::vec2(w.max(1120.0), h.max(720.0));
            }
        }
        if let Some((x, y)) = xy.as_deref().and_then(|s| s.split_once('+')) {
            if let (Ok(x), Ok(y)) = (x.parse::<f32>(), y.parse::<f32>()) {
                pos = Some(egui::pos2(x, y));
            }
        }
    }
    // position hors écran (écran débranché…) : laisser Windows choisir
    if let Some(p) = pos {
        if p.x < -50.0 || p.y < -50.0 || p.x > 10_000.0 || p.y > 10_000.0 {
            pos = None;
        }
    }
    // ne pas déborder de la zone de travail (barre des tâches comprise)
    if let Some((wx, wy, ww, wh)) = work_area() {
        let chrome = 40.0; // barre de titre et bordures
        size.x = size.x.min(ww - 16.0);
        size.y = size.y.min(wh - chrome - 8.0);
        match pos.as_mut() {
            Some(p) => {
                p.x = p.x.clamp(wx, (wx + ww - size.x - 16.0).max(wx));
                p.y = p.y.clamp(wy, (wy + wh - size.y - chrome).max(wy));
            }
            // centré dans la zone de travail (eframe centre sur l'écran entier, sous la barre des tâches)
            None => pos = Some(egui::pos2(wx + ((ww - size.x) / 2.0).max(0.0), wy + ((wh - size.y - chrome) / 2.0).max(0.0))),
        }
    }
    (size, pos, s.get_bool("maximized", false))
}

/// Zone de travail de l'écran principal, en points logiques (x, y, largeur, hauteur).
fn work_area() -> Option<(f32, f32, f32, f32)> {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Gdi::{GetDC, GetDeviceCaps, ReleaseDC, LOGPIXELSY};
    use windows_sys::Win32::UI::WindowsAndMessaging::{SystemParametersInfoW, SPI_GETWORKAREA};
    unsafe {
        let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        if SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut r as *mut _ as *mut _, 0) == 0 {
            return None;
        }
        let dc = GetDC(std::ptr::null_mut());
        let dpi = GetDeviceCaps(dc, LOGPIXELSY as _);
        ReleaseDC(std::ptr::null_mut(), dc);
        let k = if dpi > 0 { dpi as f32 / 96.0 } else { 1.0 };
        Some((r.left as f32 / k, r.top as f32 / k, (r.right - r.left) as f32 / k, (r.bottom - r.top) as f32 / k))
    }
}

fn app_icon() -> Option<egui::IconData> {
    let img = image::load_from_memory(include_bytes!("../assets/netshift.png")).ok()?.to_rgba8();
    Some(egui::IconData { width: img.width(), height: img.height(), rgba: img.into_raw() })
}

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let has = |f: &str| args.iter().any(|a| a == f);

    // Élévation automatique au lancement (une seule tentative, sinon mode lecture seule)
    if !exec::is_admin() && !has("--elevated") && !has("--no-elevate") && exec::relaunch_as_admin() {
        return Ok(());
    }
    i18n::init(&i18n::detect());
    std::thread::spawn(exec::warmup_ps);

    let (size, pos, maximized) = saved_geometry();
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("NetShift")
        .with_inner_size(size)
        .with_min_inner_size([1120.0, 720.0])
        .with_maximized(maximized);
    if let Some(p) = pos {
        viewport = viewport.with_position(p);
    }
    if let Some(icon) = app_icon() {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions { viewport, centered: pos.is_none(), ..Default::default() };
    let r = eframe::run_native("NetShift", options, Box::new(|cc| Ok(Box::new(ui::app::App::new(cc)))));
    exec::close_ps();
    r
}
