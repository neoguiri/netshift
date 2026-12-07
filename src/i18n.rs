//! Traductions de l'interface. Le français est la langue source ; les autres langues sont des catalogues
//! {texte français: traduction} (locales/*.json, embarqués dans l'exécutable).
//!
//! La langue est fixée au démarrage, dans cet ordre : variable d'environnement NETSHIFT_LANG,
//! réglage « lang » de settings.json, langue de l'interface Windows.
//!
//! Les chaînes utilisent la syntaxe de `str.format` de Python (`{0}`, `{1:.0f}`, `{0:>5}`, `{2:,}`…),
//! ce qui permet de reprendre tel quel le catalogue de la version Python.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::OnceLock;

pub const LANGUAGES: &[(&str, &str)] = &[("fr", "Français"), ("en", "English")];

static LANG: OnceLock<&'static str> = OnceLock::new();
static CATALOG: OnceLock<HashMap<String, String>> = OnceLock::new();

/// Traduit puis formate : `tr!("Texte {0}", x)`.
#[macro_export]
macro_rules! tr {
    ($s:expr) => {
        $crate::i18n::t($s)
    };
    ($s:expr, $($a:expr),+ $(,)?) => {
        $crate::i18n::tr_fmt($s, &[$($crate::i18n::Arg::from($a)),+])
    };
}

pub fn init(lang: &str) {
    let l: &'static str = if lang == "fr" { "fr" } else { "en" };
    let _ = LANG.set(l);
    let cat: HashMap<String, String> = match l {
        "en" => serde_json::from_str(include_str!("../locales/en.json")).unwrap_or_default(),
        _ => HashMap::new(),
    };
    let _ = CATALOG.set(cat);
}

pub fn language() -> &'static str {
    LANG.get().copied().unwrap_or("fr")
}

pub fn language_label(code: &str) -> &'static str {
    LANGUAGES.iter().find(|(c, _)| *c == code).map(|(_, l)| *l).unwrap_or("English")
}

/// Texte traduit (sans formatage).
pub fn t(text: &str) -> String {
    CATALOG.get().and_then(|c| c.get(text)).cloned().unwrap_or_else(|| text.to_string())
}

pub fn tr_fmt(text: &str, args: &[Arg]) -> String {
    format_py(&t(text), args)
}

fn settings_candidates() -> Vec<PathBuf> {
    let base = crate::store::app_dir();
    let appdata = crate::store::user_data_dir().join("settings.json");
    if base.join("unins000.exe").exists() {
        vec![appdata]
    } else {
        vec![base.join("data").join("settings.json"), appdata]
    }
}

fn windows_language() -> &'static str {
    // LANG_FRENCH = 0x0C
    let id = unsafe { windows_sys::Win32::Globalization::GetUserDefaultUILanguage() };
    if (id & 0x3FF) == 0x0C {
        "fr"
    } else {
        "en"
    }
}

pub fn detect() -> String {
    if let Ok(env) = std::env::var("NETSHIFT_LANG") {
        let env = env.to_lowercase();
        if LANGUAGES.iter().any(|(c, _)| *c == env) {
            return env;
        }
    }
    for path in settings_candidates() {
        if let Ok(txt) = std::fs::read_to_string(&path) {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&txt) {
                if let Some(l) = v.get("lang").and_then(|l| l.as_str()) {
                    if LANGUAGES.iter().any(|(c, _)| *c == l) {
                        return l.to_string();
                    }
                }
            }
        }
    }
    windows_language().to_string()
}

// --------------------------------------------------------------------------- //
//  Formatage façon str.format
// --------------------------------------------------------------------------- //
#[derive(Clone, Debug)]
pub enum Arg {
    S(String),
    I(i64),
    F(f64),
}

impl From<&str> for Arg {
    fn from(v: &str) -> Self {
        Arg::S(v.to_string())
    }
}
impl From<String> for Arg {
    fn from(v: String) -> Self {
        Arg::S(v)
    }
}
impl From<&String> for Arg {
    fn from(v: &String) -> Self {
        Arg::S(v.clone())
    }
}
impl From<std::path::Display<'_>> for Arg {
    fn from(v: std::path::Display<'_>) -> Self {
        Arg::S(v.to_string())
    }
}
macro_rules! arg_int {
    ($($t:ty),*) => { $(impl From<$t> for Arg { fn from(v: $t) -> Self { Arg::I(v as i64) } })* };
}
arg_int!(i8, i16, i32, i64, u8, u16, u32, u64, usize, isize);
impl From<f64> for Arg {
    fn from(v: f64) -> Self {
        Arg::F(v)
    }
}
impl From<f32> for Arg {
    fn from(v: f32) -> Self {
        Arg::F(v as f64)
    }
}

/// Sous-ensemble de la mini-langue de format de Python : [[fill]align][0][width][,][.precision][type].
pub fn format_py(template: &str, args: &[Arg]) -> String {
    let chars: Vec<char> = template.chars().collect();
    let mut out = String::with_capacity(template.len() + 16);
    let mut auto_idx = 0usize;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '{' {
            if i + 1 < chars.len() && chars[i + 1] == '{' {
                out.push('{');
                i += 2;
                continue;
            }
            if let Some(end) = chars[i + 1..].iter().position(|&x| x == '}') {
                let field: String = chars[i + 1..i + 1 + end].iter().collect();
                let (name, spec) = match field.find(':') {
                    Some(p) => (&field[..p], &field[p + 1..]),
                    None => (field.as_str(), ""),
                };
                let idx = if name.is_empty() {
                    auto_idx += 1;
                    auto_idx - 1
                } else {
                    name.parse::<usize>().unwrap_or(usize::MAX)
                };
                match args.get(idx) {
                    Some(a) => out.push_str(&format_arg(a, spec)),
                    None => {
                        out.push('{');
                        out.push_str(&field);
                        out.push('}');
                    }
                }
                i += end + 2;
                continue;
            }
        } else if c == '}' && i + 1 < chars.len() && chars[i + 1] == '}' {
            out.push('}');
            i += 2;
            continue;
        }
        out.push(c);
        i += 1;
    }
    out
}

fn group_thousands(digits: &str) -> String {
    let (sign, d) = if let Some(rest) = digits.strip_prefix('-') { ("-", rest) } else { ("", digits) };
    let (int, frac) = match d.find('.') {
        Some(p) => (&d[..p], &d[p..]),
        None => (d, ""),
    };
    let mut g = String::new();
    for (n, ch) in int.chars().enumerate() {
        if n > 0 && (int.len() - n) % 3 == 0 {
            g.push(',');
        }
        g.push(ch);
    }
    format!("{sign}{g}{frac}")
}

fn format_arg(arg: &Arg, spec: &str) -> String {
    let s: Vec<char> = spec.chars().collect();
    let mut i = 0;
    let mut fill = ' ';
    let mut align: Option<char> = None;
    if s.len() >= 2 && matches!(s[1], '<' | '>' | '^' | '=') {
        fill = s[0];
        align = Some(s[1]);
        i = 2;
    } else if !s.is_empty() && matches!(s[0], '<' | '>' | '^' | '=') {
        align = Some(s[0]);
        i = 1;
    }
    let mut zero = false;
    if i < s.len() && s[i] == '0' {
        zero = true;
        i += 1;
    }
    let mut width = 0usize;
    while i < s.len() && s[i].is_ascii_digit() {
        width = width * 10 + s[i].to_digit(10).unwrap() as usize;
        i += 1;
    }
    let mut grouping = false;
    if i < s.len() && (s[i] == ',' || s[i] == '_') {
        grouping = true;
        i += 1;
    }
    let mut precision: Option<usize> = None;
    if i < s.len() && s[i] == '.' {
        i += 1;
        let mut p = 0usize;
        while i < s.len() && s[i].is_ascii_digit() {
            p = p * 10 + s[i].to_digit(10).unwrap() as usize;
            i += 1;
        }
        precision = Some(p);
    }
    let ty = s.get(i).copied();

    let numeric = !matches!(arg, Arg::S(_));
    let mut body = match (arg, ty) {
        (Arg::S(v), _) => match precision {
            Some(p) => v.chars().take(p).collect(),
            None => v.clone(),
        },
        (Arg::I(v), Some('x')) => format!("{v:x}"),
        (Arg::I(v), Some('X')) => format!("{v:X}"),
        (Arg::I(v), Some('b')) => format!("{v:b}"),
        (Arg::I(v), Some('f') | Some('%')) => format!("{:.*}", precision.unwrap_or(6), *v as f64),
        (Arg::I(v), _) => v.to_string(),
        (Arg::F(v), Some('d')) => format!("{}", v.round() as i64),
        (Arg::F(v), _) => match precision {
            Some(p) => format!("{v:.p$}"),
            None if ty == Some('f') => format!("{v:.6}"),
            None => {
                if v.fract() == 0.0 && v.abs() < 1e16 {
                    format!("{v:.1}")
                } else {
                    v.to_string()
                }
            }
        },
    };
    if grouping {
        body = group_thousands(&body);
    }
    let len = body.chars().count();
    if width <= len {
        return body;
    }
    let pad = width - len;
    if zero && align.is_none() {
        let (sign, rest) = if let Some(r) = body.strip_prefix('-') { ("-", r.to_string()) } else { ("", body.clone()) };
        return format!("{sign}{}{rest}", "0".repeat(pad));
    }
    let align = align.unwrap_or(if numeric { '>' } else { '<' });
    let f = fill.to_string();
    match align {
        '<' => format!("{body}{}", f.repeat(pad)),
        '^' => format!("{}{body}{}", f.repeat(pad / 2), f.repeat(pad - pad / 2)),
        _ => format!("{}{body}", f.repeat(pad)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn python_like_format() {
        assert_eq!(format_py("{0} {1}", &[Arg::from("a"), Arg::from(2)]), "a 2");
        assert_eq!(format_py("{0:.1f} Mo", &[Arg::from(2.345)]), "2.3 Mo");
        assert_eq!(format_py("{0:.0f} %", &[Arg::from(12.6)]), "13 %");
        assert_eq!(format_py("#{0:<4}|", &[Arg::from(7)]), "#7   |");
        assert_eq!(format_py("{0:>5}/tcp", &[Arg::from(22)]), "   22/tcp");
        assert_eq!(format_py("0x{0:04x}", &[Arg::from(255)]), "0x00ff");
        assert_eq!(format_py("{0:03d}", &[Arg::from(7)]), "007");
        assert_eq!(format_py("{0:,} hôtes", &[Arg::from(1048574)]), "1,048,574 hôtes");
        assert_eq!(format_py("{0:>8}|", &[Arg::from("1 ms")]), "    1 ms|");
        assert_eq!(format_py("{{x}} {0}", &[Arg::from(1)]), "{x} 1");
    }

    #[test]
    fn catalog_placeholders_match() {
        let cat: HashMap<String, String> = serde_json::from_str(include_str!("../locales/en.json")).unwrap();
        fn fields(s: &str) -> Vec<String> {
            let mut v = Vec::new();
            let mut rest = s;
            while let Some(p) = rest.find('{') {
                if let Some(e) = rest[p..].find('}') {
                    v.push(rest[p..p + e + 1].to_string());
                    rest = &rest[p + e + 1..];
                } else {
                    break;
                }
            }
            v.sort();
            v
        }
        for (fr, en) in &cat {
            assert_eq!(fields(fr), fields(en), "placeholders differ: {fr:?} -> {en:?}");
        }
    }
}
