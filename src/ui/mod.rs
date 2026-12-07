//! Thème, polices et widgets réutilisables.

pub mod app;
pub mod capture_view;
pub mod config_form;
pub mod tools;
pub mod vpn_view;

use eframe::egui::{
    self, text::LayoutJob, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Frame, Margin,
    Response, RichText, Sense, Stroke, StrokeKind, TextFormat, Ui, Vec2,
};
use std::sync::Arc;

// --------------------------------------------------------------------------- //
//  Palette (clair, sombre)
// --------------------------------------------------------------------------- //
const fn hex(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

#[derive(Clone, Copy)]
pub struct Pal {
    pub bg: Color32,
    pub sidebar: Color32,
    pub surface: Color32,
    pub surface2: Color32,
    pub hover: Color32,
    pub border: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub accent: Color32,
    pub accent_hover: Color32,
    pub accent_soft: Color32,
    pub green: Color32,
    pub green_hover: Color32,
    pub green_soft: Color32,
    pub red: Color32,
    pub red_hover: Color32,
    pub red_soft: Color32,
    pub orange: Color32,
    pub orange_soft: Color32,
    pub grey_soft: Color32,
    pub purple: Color32,
    pub teal: Color32,
    pub disabled_text: Color32,
    pub on_success: Color32,
}

pub const LIGHT: Pal = Pal {
    bg: hex(0xF3F5F9),
    sidebar: hex(0xE8EBF1),
    surface: hex(0xFFFFFF),
    surface2: hex(0xF1F3F7),
    hover: hex(0xE6E9F0),
    border: hex(0xDDE1E8),
    text: hex(0x111827),
    muted: hex(0x6B7280),
    accent: hex(0x2563EB),
    accent_hover: hex(0x1D4ED8),
    accent_soft: hex(0xDBE7FE),
    green: hex(0x15803D),
    green_hover: hex(0x166534),
    green_soft: hex(0xDCFCE7),
    red: hex(0xDC2626),
    red_hover: hex(0xFECACA),
    red_soft: hex(0xFEE2E2),
    orange: hex(0xB45309),
    orange_soft: hex(0xFEF3C7),
    grey_soft: hex(0xE5E7EB),
    purple: hex(0x7C3AED),
    teal: hex(0x0F766E),
    disabled_text: hex(0x9CA3AF),
    on_success: hex(0xFFFFFF),
};

pub const DARK: Pal = Pal {
    bg: hex(0x0E1116),
    sidebar: hex(0x12161D),
    surface: hex(0x171B23),
    surface2: hex(0x1F242E),
    hover: hex(0x262C38),
    border: hex(0x2A303C),
    text: hex(0xE6E9EF),
    muted: hex(0x8A93A4),
    accent: hex(0x3B82F6),
    accent_hover: hex(0x2563EB),
    accent_soft: hex(0x1B2A47),
    green: hex(0x22C55E),
    green_hover: hex(0x16A34A),
    green_soft: hex(0x14301F),
    red: hex(0xF87171),
    red_hover: hex(0x4A1F22),
    red_soft: hex(0x3A1A1C),
    orange: hex(0xFBBF24),
    orange_soft: hex(0x3A2E12),
    grey_soft: hex(0x2A303C),
    purple: hex(0xA78BFA),
    teal: hex(0x2DD4BF),
    disabled_text: hex(0x6B7280),
    on_success: hex(0x0B1F12),
};

pub fn pal(ui: &Ui) -> &'static Pal {
    if ui.visuals().dark_mode {
        &DARK
    } else {
        &LIGHT
    }
}

pub fn pal_ctx(ctx: &egui::Context) -> &'static Pal {
    if ctx.style().visuals.dark_mode {
        &DARK
    } else {
        &LIGHT
    }
}

// --------------------------------------------------------------------------- //
//  Polices (Segoe UI, Cascadia Mono / Consolas, Segoe UI Symbol)
// --------------------------------------------------------------------------- //
pub fn setup_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let dir = std::path::PathBuf::from(std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into())).join("Fonts");
    let mut load = |key: &str, files: &[&str]| -> bool {
        for f in files {
            if let Ok(bytes) = std::fs::read(dir.join(f)) {
                fonts.font_data.insert(key.to_string(), Arc::new(FontData::from_owned(bytes)));
                return true;
            }
        }
        false
    };
    let has_ui = load("ui", &["segoeui.ttf"]);
    let has_bold = load("ui-bold", &["segoeuib.ttf", "seguisb.ttf"]);
    let has_mono = load("mono", &["CascadiaMono.ttf", "consola.ttf"]);
    let has_sym = load("symbols", &["seguisym.ttf"]);

    let default_prop = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let default_mono = fonts.families.get(&FontFamily::Monospace).cloned().unwrap_or_default();
    let mut prop = Vec::new();
    if has_ui {
        prop.push("ui".to_string());
    }
    if has_sym {
        prop.push("symbols".to_string());
    }
    prop.extend(default_prop.iter().cloned());
    let mut bold = Vec::new();
    if has_bold {
        bold.push("ui-bold".to_string());
    }
    bold.extend(prop.iter().cloned());
    let mut mono = Vec::new();
    if has_mono {
        mono.push("mono".to_string());
    }
    if has_sym {
        mono.push("symbols".to_string());
    }
    mono.extend(default_mono.iter().cloned());
    fonts.families.insert(FontFamily::Proportional, prop);
    fonts.families.insert(FontFamily::Monospace, mono);
    fonts.families.insert(FontFamily::Name("bold".into()), bold);
    ctx.set_fonts(fonts);
}

pub fn f_body() -> FontId {
    FontId::proportional(14.0)
}
pub fn f_small() -> FontId {
    FontId::proportional(12.0)
}
pub fn f_bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}
pub fn f_h1() -> FontId {
    f_bold(21.0)
}
pub fn f_h2() -> FontId {
    f_bold(16.0)
}
pub fn f_h3() -> FontId {
    f_bold(14.0)
}
pub fn f_small_bold() -> FontId {
    f_bold(12.0)
}
pub fn f_mono() -> FontId {
    FontId::monospace(12.5)
}
pub fn f_mono_small() -> FontId {
    FontId::monospace(11.5)
}

pub fn visuals(p: &Pal, dark: bool) -> egui::Visuals {
    let mut v = if dark { egui::Visuals::dark() } else { egui::Visuals::light() };
    v.panel_fill = p.bg;
    v.window_fill = p.surface;
    v.window_stroke = Stroke::new(1.0_f32, p.border);
    v.extreme_bg_color = p.surface2;
    v.faint_bg_color = p.surface2;
    v.code_bg_color = p.surface2;
    v.override_text_color = None;
    v.hyperlink_color = p.accent;
    v.selection.bg_fill = p.accent.gamma_multiply(0.55);
    v.selection.stroke = Stroke::new(1.0_f32, p.text);
    v.window_corner_radius = CornerRadius::same(12);
    v.menu_corner_radius = CornerRadius::same(8);
    v.warn_fg_color = p.orange;
    v.error_fg_color = p.red;
    let r = CornerRadius::same(8);
    let w = &mut v.widgets;
    w.noninteractive.bg_fill = p.surface;
    w.noninteractive.weak_bg_fill = p.surface;
    w.noninteractive.bg_stroke = Stroke::new(1.0_f32, p.border);
    w.noninteractive.fg_stroke = Stroke::new(1.0_f32, p.text);
    w.noninteractive.corner_radius = r;
    w.inactive.bg_fill = p.surface2;
    w.inactive.weak_bg_fill = p.surface2;
    w.inactive.bg_stroke = Stroke::new(1.0_f32, p.border);
    w.inactive.fg_stroke = Stroke::new(1.0_f32, p.text);
    w.inactive.corner_radius = r;
    w.hovered.bg_fill = p.hover;
    w.hovered.weak_bg_fill = p.hover;
    w.hovered.bg_stroke = Stroke::new(1.0_f32, p.accent.gamma_multiply(0.6));
    w.hovered.fg_stroke = Stroke::new(1.5_f32, p.text);
    w.hovered.corner_radius = r;
    w.active.bg_fill = p.hover;
    w.active.weak_bg_fill = p.hover;
    w.active.bg_stroke = Stroke::new(1.0_f32, p.accent);
    w.active.fg_stroke = Stroke::new(1.5_f32, p.text);
    w.active.corner_radius = r;
    w.open.bg_fill = p.surface2;
    w.open.weak_bg_fill = p.surface2;
    w.open.bg_stroke = Stroke::new(1.0_f32, p.accent);
    w.open.fg_stroke = Stroke::new(1.0_f32, p.text);
    w.open.corner_radius = r;
    v
}

pub fn apply_style(ctx: &egui::Context) {
    ctx.set_visuals_of(egui::Theme::Light, visuals(&LIGHT, false));
    ctx.set_visuals_of(egui::Theme::Dark, visuals(&DARK, true));
    for theme in [egui::Theme::Light, egui::Theme::Dark] {
        ctx.style_mut_of(theme, |s| {
            s.interaction.selectable_labels = false;
            s.spacing.item_spacing = egui::vec2(8.0, 6.0);
            s.spacing.button_padding = egui::vec2(10.0, 5.0);
            s.spacing.interact_size.y = 30.0;
            s.spacing.combo_height = 320.0;
            s.text_styles.insert(egui::TextStyle::Body, f_body());
            s.text_styles.insert(egui::TextStyle::Button, f_body());
            s.text_styles.insert(egui::TextStyle::Small, f_small());
            s.text_styles.insert(egui::TextStyle::Monospace, f_mono());
            s.text_styles.insert(egui::TextStyle::Heading, f_h2());
        });
    }
}

// --------------------------------------------------------------------------- //
//  Briques
// --------------------------------------------------------------------------- //
pub fn txt(s: impl Into<String>, font: FontId, color: Color32) -> RichText {
    RichText::new(s.into()).font(font).color(color)
}

pub fn label(ui: &mut Ui, s: impl Into<String>, font: FontId, color: Color32) -> Response {
    ui.add(egui::Label::new(txt(s, font, color)).wrap_mode(egui::TextWrapMode::Extend))
}

pub fn label_wrap(ui: &mut Ui, s: impl Into<String>, font: FontId, color: Color32) -> Response {
    ui.add(egui::Label::new(txt(s, font, color)).wrap())
}

pub fn muted(ui: &mut Ui, s: impl Into<String>) -> Response {
    let c = pal(ui).muted;
    label(ui, s, f_small(), c)
}

pub fn card_frame(ui_or_dark: bool) -> Frame {
    let p = if ui_or_dark { &DARK } else { &LIGHT };
    Frame::new().fill(p.surface).stroke(Stroke::new(1.0_f32, p.border)).corner_radius(12).inner_margin(Margin::same(16))
}

pub fn card(ui: &Ui) -> Frame {
    card_frame(ui.visuals().dark_mode)
}

pub fn pill(ui: &mut Ui, s: impl Into<String>, bg: Color32, fg: Color32) -> Response {
    Frame::new()
        .fill(bg)
        .corner_radius(10)
        .inner_margin(Margin::symmetric(9, 3))
        .show(ui, |ui| label(ui, s, f_small_bold(), fg))
        .response
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Primary,
    Secondary,
    Ghost,
    Danger,
    Success,
}

/// Bouton stylé. Un bouton coloré désactivé prend un aspect neutre et lisible.
pub struct Btn {
    text: String,
    kind: Kind,
    enabled: bool,
    width: f32,
    height: f32,
    font: FontId,
}

impl Btn {
    pub fn new(text: impl Into<String>) -> Self {
        Btn { text: text.into(), kind: Kind::Secondary, enabled: true, width: 0.0, height: 32.0, font: f_body() }
    }
    pub fn primary(text: impl Into<String>) -> Self {
        Self::new(text).kind(Kind::Primary)
    }
    pub fn ghost(text: impl Into<String>) -> Self {
        Self::new(text).kind(Kind::Ghost)
    }
    pub fn danger(text: impl Into<String>) -> Self {
        Self::new(text).kind(Kind::Danger)
    }
    pub fn success(text: impl Into<String>) -> Self {
        Self::new(text).kind(Kind::Success)
    }
    pub fn kind(mut self, k: Kind) -> Self {
        self.kind = k;
        self
    }
    pub fn enabled(mut self, e: bool) -> Self {
        self.enabled = e;
        self
    }
    pub fn width(mut self, w: f32) -> Self {
        self.width = w;
        self
    }
    pub fn height(mut self, h: f32) -> Self {
        self.height = h;
        self
    }
    pub fn small(mut self) -> Self {
        self.font = f_small();
        self.height = self.height.min(26.0);
        self
    }
    pub fn font(mut self, f: FontId) -> Self {
        self.font = f;
        self
    }

    pub fn show(self, ui: &mut Ui) -> Response {
        let p = pal(ui);
        let id = ui.next_auto_id();
        let hovered = self.enabled && ui.ctx().read_response(id).map(|r| r.hovered()).unwrap_or(false);
        let (fill, hover, text_c, stroke) = match self.kind {
            Kind::Primary => (p.accent, p.accent_hover, Color32::WHITE, Stroke::NONE),
            Kind::Secondary => (p.surface2, p.hover, p.text, Stroke::new(1.0_f32, p.border)),
            Kind::Ghost => (Color32::TRANSPARENT, p.hover, p.text, Stroke::NONE),
            Kind::Danger => (p.red_soft, p.red_hover, p.red, Stroke::NONE),
            Kind::Success => (p.green, p.green_hover, p.on_success, Stroke::NONE),
        };
        let (fill, text_c, stroke) = if !self.enabled {
            let colored = matches!(self.kind, Kind::Primary | Kind::Danger | Kind::Success);
            (
                if colored { p.surface2 } else { fill },
                p.disabled_text,
                if colored || self.kind == Kind::Secondary { Stroke::new(1.0_f32, p.border) } else { stroke },
            )
        } else if hovered {
            (hover, text_c, stroke)
        } else {
            (fill, text_c, stroke)
        };
        let b = egui::Button::new(txt(self.text, self.font, text_c))
            .fill(fill)
            .stroke(stroke)
            .corner_radius(8)
            .min_size(Vec2::new(self.width, self.height));
        let r = ui.add_enabled_ui(self.enabled, |ui| {
            // pas d'estompage automatique : l'aspect désactivé est géré ci-dessus
            ui.style_mut().visuals.widgets.noninteractive.fg_stroke.color = text_c;
            ui.add(b)
        });
        let resp = r.inner;
        if resp.hovered() && self.enabled {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        resp
    }
}

/// Barre segmentée : renvoie la nouvelle valeur si l'utilisateur en choisit une autre.
pub fn segmented(ui: &mut Ui, current: &str, options: &[String], font: FontId, height: f32) -> Option<String> {
    let p = pal(ui);
    let mut out = None;
    Frame::new().fill(p.surface2).corner_radius(8).inner_margin(Margin::same(2)).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            for o in options {
                let sel = o == current;
                let id = ui.next_auto_id();
                let hovered = ui.ctx().read_response(id).map(|r| r.hovered()).unwrap_or(false);
                let fill = if sel {
                    if hovered { p.accent_hover } else { p.accent }
                } else if hovered {
                    p.hover
                } else {
                    Color32::TRANSPARENT
                };
                let tc = if sel { Color32::WHITE } else { p.text };
                let r = ui.add(
                    egui::Button::new(txt(o.clone(), font.clone(), tc))
                        .fill(fill)
                        .stroke(Stroke::NONE)
                        .corner_radius(7)
                        .min_size(Vec2::new(0.0, height - 4.0)),
                );
                if r.clicked() && !sel {
                    out = Some(o.clone());
                }
            }
        });
    });
    out
}

/// Interrupteur (style CustomTkinter). Renvoie vrai si la valeur a changé.
pub fn switch(ui: &mut Ui, on: &mut bool, text: impl Into<String>, enabled: bool) -> bool {
    let p = pal(ui);
    let text = text.into();
    let mut changed = false;
    ui.add_enabled_ui(enabled, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let size = egui::vec2(34.0, 18.0);
            let (rect, mut resp) = ui.allocate_exact_size(size, Sense::click());
            let lbl = ui.add(egui::Label::new(txt(text.clone(), f_small(), if enabled { p.muted } else { p.disabled_text })).sense(Sense::click()));
            if (resp.clicked() || lbl.clicked()) && enabled {
                *on = !*on;
                changed = true;
                resp.mark_changed();
            }
            let t = ui.ctx().animate_bool_responsive(resp.id, *on);
            let bg = if *on { p.accent } else { p.border };
            let bg = if enabled { bg } else { bg.gamma_multiply(0.5) };
            ui.painter().rect_filled(rect, 9.0, bg);
            let cx = egui::lerp((rect.left() + 9.0)..=(rect.right() - 9.0), t);
            ui.painter().circle_filled(egui::pos2(cx, rect.center().y), 6.5, Color32::WHITE);
            if (resp.hovered() || lbl.hovered()) && enabled {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
        });
    });
    changed
}

/// Champ de saisie sur une ligne.
pub fn entry(ui: &mut Ui, value: &mut String, hint: &str, width: f32) -> Response {
    let w = if width <= 0.0 { ui.available_width() } else { width };
    ui.add(
        egui::TextEdit::singleline(value)
            .hint_text(hint)
            .desired_width(w)
            .margin(Margin::symmetric(8, 7))
            .font(f_body()),
    )
}

pub fn entry_enabled(ui: &mut Ui, enabled: bool, value: &mut String, hint: &str, width: f32) -> Response {
    let w = if width <= 0.0 { ui.available_width() } else { width };
    let p = pal(ui);
    ui.add_enabled(
        enabled,
        egui::TextEdit::singleline(value)
            .hint_text(hint)
            .desired_width(w)
            .margin(Margin::symmetric(8, 7))
            .font(f_body())
            .text_color(if enabled { p.text } else { p.muted }),
    )
}

/// Bordure rouge sur un champ invalide.
pub fn mark_invalid(ui: &Ui, r: &Response, bad: bool) {
    if bad {
        ui.painter().rect_stroke(r.rect, 6, Stroke::new(1.5_f32, pal(ui).red), StrokeKind::Inside);
    }
}

/// Liste déroulante. Renvoie la nouvelle valeur choisie.
pub fn combo(ui: &mut Ui, id: impl std::hash::Hash, current: &str, options: &[String], width: f32) -> Option<String> {
    let mut out = None;
    egui::ComboBox::from_id_salt(id)
        .selected_text(txt(current.to_string(), f_body(), pal(ui).text))
        .width(width)
        .height(400.0)
        .show_ui(ui, |ui| {
            for o in options {
                if ui.selectable_label(o == current, o.as_str()).clicked() && o != current {
                    out = Some(o.clone());
                }
            }
        });
    out
}

/// Ligne de séparation.
pub fn separator(ui: &mut Ui) {
    let p = pal(ui);
    let (r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().rect_filled(r, 0.0, p.border);
}

/// Carte cliquable (sélection, survol). Renvoie la réponse de la zone entière.
pub fn clickable_card(
    ui: &mut Ui,
    id: egui::Id,
    selected: bool,
    base: Color32,
    add: impl FnOnce(&mut Ui),
) -> Response {
    let p = pal(ui);
    let hovered = ui.ctx().read_response(id).map(|r| r.hovered()).unwrap_or(false);
    let fill = if selected {
        p.accent_soft
    } else if hovered {
        p.hover
    } else {
        base
    };
    let stroke = if selected { Stroke::new(2.0_f32, p.accent) } else { Stroke::new(1.0_f32, p.border) };
    let r = Frame::new()
        .fill(fill)
        .stroke(stroke)
        .corner_radius(10)
        .inner_margin(Margin { left: 10, right: 10, top: 7, bottom: 7 })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .response;
    let resp = ui.interact(r.rect, id, Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

// --------------------------------------------------------------------------- //
//  Console (sortie monospace colorée)
// --------------------------------------------------------------------------- //
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tag {
    None,
    Ok,
    Err,
    Warn,
    Muted,
    Accent,
}

#[derive(Default, Clone)]
pub struct Console {
    pub lines: Vec<(String, Tag)>,
    pub wrap: bool,
    scroll_top: bool,
}

impl Console {
    pub const MAX_LINES: usize = 20_000;

    pub fn wrapped() -> Self {
        Console { wrap: true, ..Default::default() }
    }
    pub fn write(&mut self, text: impl Into<String>, tag: Tag) {
        self.lines.push((text.into(), tag));
        if self.lines.len() > Self::MAX_LINES {
            self.lines.drain(..self.lines.len() - Self::MAX_LINES);
        }
    }
    pub fn clear(&mut self) {
        self.lines.clear();
    }
    pub fn text(&self) -> String {
        self.lines.iter().map(|l| l.0.as_str()).collect::<Vec<_>>().join("\n")
    }
    /// Affiche le début plutôt que la fin au prochain rendu (détails, aide).
    pub fn scroll_to_top(&mut self) {
        self.scroll_top = true;
    }

    pub fn show(&mut self, ui: &mut Ui, id: &str, height: Option<f32>, font: FontId) {
        let p = pal(ui);
        let frame = Frame::new()
            .fill(p.surface2)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(10)
            .inner_margin(Margin::same(10));
        let top = std::mem::take(&mut self.scroll_top);
        frame.show(ui, |ui| {
            let h = height.unwrap_or_else(|| ui.available_height()).max(40.0);
            ui.set_min_size(egui::vec2(ui.available_width(), h - 20.0));
            let mut sa = egui::ScrollArea::both()
                .id_salt(id)
                .auto_shrink([false, false])
                .max_height(h - 20.0)
                .stick_to_bottom(!top);
            if top {
                sa = sa.vertical_scroll_offset(0.0);
            }
            if self.wrap {
                sa = egui::ScrollArea::vertical().id_salt(id).auto_shrink([false, false]).max_height(h - 20.0).stick_to_bottom(!top);
                if top {
                    sa = sa.vertical_scroll_offset(0.0);
                }
            }
            sa.show(ui, |ui| {
                let mut job = LayoutJob::default();
                if !self.wrap {
                    job.wrap.max_width = f32::INFINITY;
                } else {
                    job.wrap.max_width = ui.available_width();
                }
                for (i, (line, tag)) in self.lines.iter().enumerate() {
                    let color = match tag {
                        Tag::None => p.text,
                        Tag::Ok => p.green,
                        Tag::Err => p.red,
                        Tag::Warn => p.orange,
                        Tag::Muted => p.muted,
                        Tag::Accent => p.accent,
                    };
                    let s = if i + 1 < self.lines.len() { format!("{line}\n") } else { line.clone() };
                    job.append(&s, 0.0, TextFormat { font_id: font.clone(), color, ..Default::default() });
                }
                ui.add(egui::Label::new(job).selectable(true));
            });
        });
    }
}

// --------------------------------------------------------------------------- //
//  Dialogues modaux
// --------------------------------------------------------------------------- //
pub type OnOk = Box<dyn FnOnce(&mut app::App, Vec<String>)>;

pub struct Field {
    pub label: String,
    pub value: String,
    pub hint: String,
    pub password: bool,
}

pub struct Dialog {
    pub title: String,
    pub message: String,
    pub detail: String,
    pub ok_text: String,
    pub cancel_text: Option<String>,
    pub kind: Kind,
    pub fields: Vec<Field>,
    pub on_ok: Option<OnOk>,
    /// Les champs ne peuvent pas être vides (premier champ).
    pub require_first: bool,
    focused: bool,
}

impl Dialog {
    pub fn new(title: impl Into<String>, message: impl Into<String>) -> Self {
        Dialog {
            title: title.into(),
            message: message.into(),
            detail: String::new(),
            ok_text: "OK".into(),
            cancel_text: Some(crate::tr!("Annuler")),
            kind: Kind::Primary,
            fields: vec![],
            on_ok: None,
            require_first: false,
            focused: false,
        }
    }
    pub fn detail(mut self, d: impl Into<String>) -> Self {
        self.detail = d.into();
        self
    }
    pub fn ok(mut self, t: impl Into<String>) -> Self {
        self.ok_text = t.into();
        self
    }
    pub fn kind(mut self, k: Kind) -> Self {
        self.kind = k;
        self
    }
    pub fn no_cancel(mut self) -> Self {
        self.cancel_text = None;
        self
    }
    pub fn field(mut self, label: impl Into<String>, value: impl Into<String>, hint: impl Into<String>, password: bool) -> Self {
        self.fields.push(Field { label: label.into(), value: value.into(), hint: hint.into(), password });
        self
    }
    pub fn require_first(mut self) -> Self {
        self.require_first = true;
        self
    }
    pub fn on_ok(mut self, f: impl FnOnce(&mut app::App, Vec<String>) + 'static) -> Self {
        self.on_ok = Some(Box::new(f));
        self
    }

    /// Affiche le dialogue ; renvoie Some(true) (OK), Some(false) (annulé) ou None (toujours ouvert).
    pub fn show(&mut self, ctx: &egui::Context) -> Option<bool> {
        let p = pal_ctx(ctx);
        let mut result = None;
        let modal = egui::Modal::new(egui::Id::new("netshift-dialog"))
            .frame(Frame::new().fill(p.surface).stroke(Stroke::new(1.0_f32, p.border)).corner_radius(12).inner_margin(Margin::same(22)))
            .show(ctx, |ui| {
                ui.set_width(460.0);
                label(ui, self.title.clone(), f_h2(), p.text);
                if !self.message.is_empty() {
                    ui.add_space(4.0);
                    label_wrap(ui, self.message.clone(), f_body(), p.muted);
                }
                if !self.detail.is_empty() {
                    ui.add_space(8.0);
                    Frame::new().fill(p.surface2).corner_radius(8).inner_margin(Margin::same(12)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                            label_wrap(ui, self.detail.clone(), f_mono_small(), p.text);
                        });
                    });
                }
                let mut submit = false;
                let n = self.fields.len();
                for (i, f) in self.fields.iter_mut().enumerate() {
                    ui.add_space(8.0);
                    if !f.label.is_empty() {
                        label(ui, f.label.clone(), f_small(), p.muted);
                    }
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut f.value)
                            .hint_text(f.hint.clone())
                            .password(f.password)
                            .desired_width(f32::INFINITY)
                            .margin(Margin::symmetric(8, 7))
                            .font(f_body()),
                    );
                    if i == 0 && !self.focused {
                        r.request_focus();
                        self.focused = true;
                    }
                    if r.lost_focus() && ui.input(|inp| inp.key_pressed(egui::Key::Enter)) && i + 1 == n {
                        submit = true;
                    }
                }
                ui.add_space(18.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let can_ok = !self.require_first || self.fields.first().map(|f| !f.value.trim().is_empty()).unwrap_or(true);
                    if Btn::new(self.ok_text.clone()).kind(self.kind).width(110.0).enabled(can_ok).show(ui).clicked() || (submit && can_ok) {
                        result = Some(true);
                    }
                    if let Some(c) = &self.cancel_text {
                        if Btn::ghost(c.clone()).width(90.0).show(ui).clicked() {
                            result = Some(false);
                        }
                    }
                });
                if self.fields.is_empty() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    result = Some(true);
                }
            });
        if result.is_none() && modal.should_close() {
            result = Some(self.cancel_text.is_none());
        }
        result
    }
}

/// Fenêtre de texte monospace (aide, statistiques) avec bouton Copier.
pub struct TextWindow {
    pub title: String,
    pub text: String,
    pub size: Vec2,
}

impl TextWindow {
    /// Renvoie faux quand la fenêtre est fermée.
    pub fn show(&mut self, ctx: &egui::Context) -> bool {
        let p = pal_ctx(ctx);
        let mut open = true;
        let mut close = false;
        egui::Window::new(self.title.clone())
            .id(egui::Id::new("netshift-textwin"))
            .open(&mut open)
            .default_size(self.size)
            .resizable(true)
            .collapsible(false)
            .frame(Frame::new().fill(p.surface).stroke(Stroke::new(1.0_f32, p.border)).corner_radius(12).inner_margin(Margin::same(16)))
            .show(ctx, |ui| {
                egui::TopBottomPanel::bottom("tw-bar").frame(Frame::new()).show_inside(ui, |ui| {
                    ui.add_space(10.0);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if Btn::primary(crate::tr!("Fermer")).width(100.0).show(ui).clicked() {
                            close = true;
                        }
                        if Btn::new(crate::tr!("Copier")).width(90.0).show(ui).clicked() {
                            ui.ctx().copy_text(self.text.clone());
                        }
                    });
                });
                egui::CentralPanel::default().frame(Frame::new()).show_inside(ui, |ui| {
                    Frame::new().fill(p.surface2).corner_radius(8).inner_margin(Margin::same(10)).show(ui, |ui| {
                        egui::ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| {
                            ui.add(egui::Label::new(txt(self.text.clone(), f_mono(), p.text)).selectable(true).extend());
                        });
                    });
                });
            });
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            close = true;
        }
        open && !close
    }
}
