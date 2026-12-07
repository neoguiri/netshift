//! Persistance : presets, paramètres et historique (fichiers JSON, format identique à la version Python).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

use crate::{ipv4, tr};

pub fn app_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Vrai si NetShift a été installé (installeur Inno Setup) plutôt que lancé en version portable.
pub fn is_installed() -> bool {
    app_dir().join("unins000.exe").exists()
}

pub fn user_data_dir() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("USERPROFILE").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("."))
        .join("NetShift")
}

/// Version installée : %APPDATA%\NetShift. Version portable : data\ à côté de l'exécutable
/// (repli sur %APPDATA% si non inscriptible).
pub fn data_dir() -> PathBuf {
    if !is_installed() {
        let d = app_dir().join("data");
        if std::fs::create_dir_all(&d).is_ok() {
            let probe = d.join(".write_test");
            if std::fs::write(&probe, "ok").is_ok() {
                let _ = std::fs::remove_file(&probe);
                return d;
            }
        }
    }
    let d = user_data_dir();
    let _ = std::fs::create_dir_all(&d);
    d
}

static RNG: AtomicU64 = AtomicU64::new(0);

/// Identifiant hexadécimal aléatoire (équivalent de uuid4().hex[:n]).
pub fn random_hex(n: usize) -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut out = String::new();
    while out.len() < n {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u64(RNG.fetch_add(1, Ordering::Relaxed));
        h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos());
        out.push_str(&format!("{:016x}", h.finish()));
    }
    out.truncate(n);
    out
}

// --------------------------------------------------------------------------- //
//  Configuration IP (format des presets)
// --------------------------------------------------------------------------- //
fn lenient_string<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::String(s) => s,
        Value::Null => String::new(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        other => other.to_string(),
    })
}

fn lenient_bool<'de, D: Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::Bool(b) => b,
        Value::Number(n) => n.as_f64().unwrap_or(0.0) != 0.0,
        Value::String(s) => !s.is_empty(),
        _ => false,
    })
}

fn lenient_list<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::Array(a) => a
            .into_iter()
            .map(|v| match v {
                Value::String(s) => s,
                other => other.to_string(),
            })
            .filter(|s| !s.trim().is_empty())
            .collect(),
        Value::String(s) if !s.trim().is_empty() => vec![s],
        _ => Vec::new(),
    })
}

fn metric_auto() -> String {
    "auto".into()
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct V6Config {
    #[serde(deserialize_with = "lenient_string")]
    pub mode: String, // unchanged, auto, static, disabled
    #[serde(deserialize_with = "lenient_string")]
    pub ip: String,
    #[serde(deserialize_with = "lenient_string")]
    pub prefix: String,
    #[serde(deserialize_with = "lenient_string")]
    pub gateway: String,
    #[serde(deserialize_with = "lenient_string")]
    pub dns1: String,
    #[serde(deserialize_with = "lenient_string")]
    pub dns2: String,
}

impl Default for V6Config {
    fn default() -> Self {
        V6Config {
            mode: "unchanged".into(),
            ip: String::new(),
            prefix: "64".into(),
            gateway: String::new(),
            dns1: String::new(),
            dns2: String::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    #[serde(deserialize_with = "lenient_string")]
    pub mode: String, // static / dhcp
    #[serde(deserialize_with = "lenient_string")]
    pub ip: String,
    #[serde(deserialize_with = "lenient_string")]
    pub mask: String,
    #[serde(deserialize_with = "lenient_string")]
    pub gateway: String,
    #[serde(deserialize_with = "lenient_string")]
    pub dns_mode: String, // static / auto
    #[serde(deserialize_with = "lenient_string")]
    pub dns1: String,
    #[serde(deserialize_with = "lenient_string")]
    pub dns2: String,
    #[serde(deserialize_with = "lenient_list")]
    pub extra_ips: Vec<String>,
    #[serde(deserialize_with = "lenient_bool")]
    pub adv: bool,
    #[serde(deserialize_with = "lenient_string", default = "metric_auto")]
    pub metric: String,
    #[serde(deserialize_with = "lenient_string")]
    pub dns_suffix: String,
    pub v6: V6Config,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            mode: "static".into(),
            ip: String::new(),
            mask: "255.255.255.0".into(),
            gateway: String::new(),
            dns_mode: "static".into(),
            dns1: String::new(),
            dns2: String::new(),
            extra_ips: Vec::new(),
            adv: false,
            metric: "auto".into(),
            dns_suffix: String::new(),
            v6: V6Config::default(),
        }
    }
}

impl Config {
    pub fn is_dhcp(&self) -> bool {
        self.mode == "dhcp"
    }
    pub fn dhcp() -> Self {
        Config { mode: "dhcp".into(), mask: String::new(), dns_mode: "auto".into(), ..Default::default() }
    }
    pub fn normalized(mut self) -> Self {
        self.extra_ips.retain(|x| !x.trim().is_empty());
        if self.metric.trim().is_empty() {
            self.metric = "auto".into();
        }
        if self.v6.mode.is_empty() {
            self.v6.mode = "unchanged".into();
        }
        if self.v6.prefix.is_empty() {
            self.v6.prefix = "64".into();
        }
        self
    }
}

pub const PUBLIC_DNS: &[(&str, &str, &str)] = &[
    ("Cloudflare", "1.1.1.1", "1.0.0.1"),
    ("Google", "8.8.8.8", "8.8.4.4"),
    ("Quad9", "9.9.9.9", "149.112.112.112"),
    ("OpenDNS", "208.67.222.222", "208.67.220.220"),
];

pub fn summarize(cfg: &Config) -> String {
    if cfg.is_dhcp() {
        let mut s = "DHCP".to_string();
        if cfg.dns_mode == "static" && !cfg.dns1.is_empty() {
            s += &tr!(" · DNS {0}", &cfg.dns1);
        }
        return s;
    }
    let pfx = ipv4::parse_mask(&cfg.mask).map(|p| format!("/{p}")).unwrap_or_default();
    let mut s = format!("{}{pfx}", if cfg.ip.is_empty() { "?" } else { &cfg.ip });
    if !cfg.gateway.is_empty() {
        s += &tr!(" · GW {0}", &cfg.gateway);
    }
    if !cfg.extra_ips.is_empty() {
        s += &tr!(" · +{0} IP", cfg.extra_ips.len());
    }
    if cfg.adv && cfg.metric != "auto" {
        s += &tr!(" · métrique {0}", &cfg.metric);
    }
    match cfg.v6.mode.as_str() {
        "static" => s += &tr!(" · IPv6 {0}/{1}", &cfg.v6.ip, &cfg.v6.prefix),
        "auto" => s += &tr!(" · IPv6 auto"),
        "disabled" => s += &tr!(" · IPv6 off"),
        _ => {}
    }
    s
}

/// Description détaillée (boîte de confirmation).
pub fn describe(cfg: &Config) -> String {
    let mut lines = Vec::new();
    if cfg.is_dhcp() {
        lines.push(tr!("Adresse    : automatique (DHCP)"));
    } else {
        let mask = match ipv4::parse_mask(&cfg.mask) {
            Ok(p) => format!("{} (/{p})", ipv4::prefix_to_mask(p)),
            Err(_) => cfg.mask.clone(),
        };
        lines.push(tr!("Adresse    : {0}", &cfg.ip));
        lines.push(tr!("Masque     : {0}", mask));
        let gw = if cfg.gateway.is_empty() { tr!("aucune") } else { cfg.gateway.clone() };
        lines.push(tr!("Passerelle : {0}", gw));
        for x in &cfg.extra_ips {
            lines.push(tr!("IP suppl.  : {0}", x));
        }
    }
    if cfg.dns_mode == "auto" && cfg.is_dhcp() {
        lines.push(tr!("DNS        : automatiques (DHCP)"));
    } else {
        let d: Vec<&str> = [cfg.dns1.as_str(), cfg.dns2.as_str()].into_iter().filter(|d| !d.is_empty()).collect();
        let dns = if d.is_empty() { tr!("aucun") } else { d.join(", ") };
        lines.push(tr!("DNS        : {0}", dns));
    }
    let v6 = &cfg.v6;
    match v6.mode.as_str() {
        "auto" => {
            let extra = if v6.dns1.is_empty() { String::new() } else { tr!(" · DNS {0}", &v6.dns1) };
            lines.push(tr!("IPv6       : automatique") + &extra);
        }
        "static" => {
            let via = if v6.gateway.is_empty() { String::new() } else { tr!(" via {0}", &v6.gateway) };
            lines.push(tr!("IPv6       : {0}/{1}", &v6.ip, &v6.prefix) + &via);
            let d: Vec<&str> = [v6.dns1.as_str(), v6.dns2.as_str()].into_iter().filter(|d| !d.is_empty()).collect();
            if !d.is_empty() {
                lines.push(tr!("DNS IPv6   : {0}", d.join(", ")));
            }
        }
        "disabled" => lines.push(tr!("IPv6       : désactivé sur la carte")),
        _ => {}
    }
    if cfg.adv {
        lines.push(tr!("Métrique   : {0}", if cfg.metric.is_empty() { "auto" } else { &cfg.metric }));
        let suf = if cfg.dns_suffix.is_empty() { tr!("aucun") } else { cfg.dns_suffix.clone() };
        lines.push(tr!("Suffixe DNS: {0}", suf));
    }
    lines.join("\n")
}

// --------------------------------------------------------------------------- //
//  Fichiers JSON
// --------------------------------------------------------------------------- //
fn load_json(path: &Path) -> Option<Value> {
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

fn save_json(path: &Path, data: &impl Serialize) {
    let tmp = path.with_extension("tmp");
    if let Ok(txt) = serde_json::to_string_pretty(data) {
        if std::fs::write(&tmp, txt).is_ok() {
            let _ = std::fs::rename(&tmp, path);
        }
    }
}

// --------------------------------------------------------------------------- //
//  Presets
// --------------------------------------------------------------------------- //
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AdapterRef {
    #[serde(default, deserialize_with = "lenient_string")]
    pub guid: String,
    #[serde(default, deserialize_with = "lenient_string")]
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Preset {
    #[serde(default, deserialize_with = "lenient_string")]
    pub id: String,
    #[serde(default, deserialize_with = "lenient_string")]
    pub name: String,
    #[serde(default, deserialize_with = "lenient_string")]
    pub description: String,
    #[serde(default)]
    pub adapter: Option<AdapterRef>, // carte par défaut, ou None
    #[serde(default)]
    pub config: Config,
}

impl Preset {
    fn fixed(mut self) -> Self {
        if self.id.is_empty() {
            self.id = random_hex(12);
        }
        if self.name.is_empty() {
            self.name = tr!("Sans nom");
        }
        self.config = self.config.normalized();
        self
    }
}

pub fn default_presets() -> Vec<Preset> {
    let mk = |name: &str, desc: &str, config: Config| Preset {
        id: random_hex(12),
        name: tr!(name),
        description: tr!(desc),
        adapter: None,
        config,
    };
    vec![
        mk("DHCP automatique", "IP et DNS fournis par le serveur DHCP", Config::dhcp()),
        mk(
            "Box 192.168.1.x",
            "Exemple : réseau domestique classique",
            Config {
                ip: "192.168.1.50".into(),
                gateway: "192.168.1.1".into(),
                dns1: "192.168.1.1".into(),
                dns2: "1.1.1.1".into(),
                ..Default::default()
            },
        ),
        mk(
            "Lien direct 10.0.0.x",
            "Exemple : câble direct vers un équipement, sans passerelle",
            Config { ip: "10.0.0.10".into(), ..Default::default() },
        ),
    ]
}

pub struct PresetStore {
    path: PathBuf,
    pub presets: Vec<Preset>,
}

fn parse_preset_list(v: &Value) -> Vec<Preset> {
    let items = match v {
        Value::Object(o) => o.get("presets").cloned().unwrap_or(Value::Array(vec![])),
        Value::Array(_) => v.clone(),
        _ => Value::Array(vec![]),
    };
    items
        .as_array()
        .map(|a| a.iter().filter_map(|p| serde_json::from_value::<Preset>(p.clone()).ok()).collect())
        .unwrap_or_default()
}

impl PresetStore {
    pub fn new(dir: &Path) -> Self {
        let path = dir.join("presets.json");
        let first_run = !path.exists();
        let presets = load_json(&path).map(|v| parse_preset_list(&v)).unwrap_or_default();
        let mut s = PresetStore { path, presets: presets.into_iter().map(Preset::fixed).collect() };
        if first_run {
            s.presets = default_presets();
            s.save();
        }
        s
    }

    pub fn save(&self) {
        save_json(&self.path, &serde_json::json!({"version": 1, "presets": self.presets}));
    }

    pub fn get(&self, id: &str) -> Option<&Preset> {
        self.presets.iter().find(|p| p.id == id)
    }

    pub fn by_name(&self, name: &str) -> Option<&Preset> {
        self.presets.iter().find(|p| p.name == name)
    }

    pub fn unique_name(&self, base: &str) -> String {
        if !self.presets.iter().any(|p| p.name == base) {
            return base.to_string();
        }
        let mut i = 2;
        while self.presets.iter().any(|p| p.name == format!("{base} ({i})")) {
            i += 1;
        }
        format!("{base} ({i})")
    }

    pub fn add(&mut self, name: &str, config: Config, description: &str) -> Preset {
        let n = if name.trim().is_empty() { tr!("Nouveau preset") } else { name.trim().to_string() };
        let p = Preset {
            id: random_hex(12),
            name: self.unique_name(&n),
            description: description.to_string(),
            adapter: None,
            config: config.normalized(),
        };
        self.presets.push(p.clone());
        self.save();
        p
    }

    pub fn update(&mut self, id: &str, name: String, description: String, config: Config, adapter: Option<AdapterRef>) {
        if let Some(p) = self.presets.iter_mut().find(|p| p.id == id) {
            p.name = if name.is_empty() { tr!("Sans nom") } else { name };
            p.description = description;
            p.config = config.normalized();
            p.adapter = adapter;
            self.save();
        }
    }

    pub fn delete(&mut self, id: &str) {
        self.presets.retain(|p| p.id != id);
        self.save();
    }

    pub fn move_by(&mut self, id: &str, delta: i32) {
        if let Some(idx) = self.presets.iter().position(|p| p.id == id) {
            let j = (idx as i32 + delta).clamp(0, self.presets.len() as i32 - 1) as usize;
            let p = self.presets.remove(idx);
            self.presets.insert(j, p);
            self.save();
        }
    }

    pub fn export(&self, path: &Path) -> std::io::Result<()> {
        let txt = serde_json::to_string_pretty(&serde_json::json!({"version": 1, "presets": self.presets}))
            .map_err(std::io::Error::other)?;
        std::fs::write(path, txt)
    }

    pub fn import_file(&mut self, path: &Path) -> Result<usize, String> {
        let txt = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        let v: Value = serde_json::from_str(&txt).map_err(|e| e.to_string())?;
        let items = match &v {
            Value::Object(o) => o.get("presets").cloned().unwrap_or(Value::Null),
            other => other.clone(),
        };
        let mut n = 0;
        for p in items.as_array().cloned().unwrap_or_default() {
            if let Some(cfg) = p.get("config") {
                let config: Config = serde_json::from_value(cfg.clone()).unwrap_or_default();
                let name = p.get("name").and_then(|x| x.as_str()).map(String::from).unwrap_or_else(|| tr!("Importé"));
                let desc = p.get("description").and_then(|x| x.as_str()).unwrap_or("").to_string();
                self.add(&name, config, &desc);
                n += 1;
            }
        }
        Ok(n)
    }
}

// --------------------------------------------------------------------------- //
//  Paramètres
// --------------------------------------------------------------------------- //
pub struct Settings {
    path: PathBuf,
    pub data: Map<String, Value>,
}

impl Settings {
    pub fn new(dir: &Path) -> Self {
        let path = dir.join("settings.json");
        let mut data = Map::new();
        data.insert("theme".into(), "dark".into());
        data.insert("show_virtual".into(), true.into());
        data.insert("auto_refresh".into(), true.into());
        if let Some(Value::Object(o)) = load_json(&path) {
            data.extend(o);
        }
        Settings { path, data }
    }

    pub fn get_bool(&self, key: &str, default: bool) -> bool {
        self.data.get(key).and_then(Value::as_bool).unwrap_or(default)
    }

    pub fn get_str(&self, key: &str) -> Option<String> {
        self.data.get(key).and_then(Value::as_str).map(String::from)
    }

    pub fn get_list(&self, key: &str) -> Vec<String> {
        self.data
            .get(key)
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
            .unwrap_or_default()
    }

    pub fn has(&self, key: &str) -> bool {
        self.data.contains_key(key)
    }

    pub fn set(&mut self, key: &str, value: impl Into<Value>) {
        self.data.insert(key.into(), value.into());
        save_json(&self.path, &self.data);
    }
}

// --------------------------------------------------------------------------- //
//  Historique
// --------------------------------------------------------------------------- //
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HistoryEntry {
    #[serde(default, deserialize_with = "lenient_string")]
    pub time: String,
    #[serde(default, deserialize_with = "lenient_string")]
    pub adapter: String,
    #[serde(default, deserialize_with = "lenient_string")]
    pub adapter_desc: String,
    #[serde(default)]
    pub before: Config,
    #[serde(default)]
    pub after: Config,
    #[serde(default, deserialize_with = "lenient_string")]
    pub label: String,
    #[serde(default = "yes")]
    pub ok: bool,
}

fn yes() -> bool {
    true
}

pub struct History {
    path: PathBuf,
    pub entries: Vec<HistoryEntry>,
}

impl History {
    pub const MAX: usize = 50;

    pub fn new(dir: &Path) -> Self {
        let path = dir.join("history.json");
        let entries = load_json(&path)
            .and_then(|v| v.get("entries").cloned())
            .and_then(|e| e.as_array().cloned())
            .map(|a| a.into_iter().filter_map(|x| serde_json::from_value(x).ok()).collect())
            .unwrap_or_default();
        History { path, entries }
    }

    fn save(&self) {
        save_json(&self.path, &serde_json::json!({"entries": self.entries}));
    }

    pub fn add(&mut self, adapter: &str, adapter_desc: &str, before: Config, after: Config, label: &str, ok: bool) {
        self.entries.insert(
            0,
            HistoryEntry {
                time: chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
                adapter: adapter.into(),
                adapter_desc: adapter_desc.into(),
                before,
                after,
                label: label.into(),
                ok,
            },
        );
        self.entries.truncate(Self::MAX);
        self.save();
    }

    pub fn last_for(&self, adapter_desc: &str) -> Option<&HistoryEntry> {
        self.entries.iter().find(|e| e.adapter_desc == adapter_desc)
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.save();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmpdir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("netshift-test-{name}-{}", random_hex(8)));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn python_preset_file_is_read() {
        let d = tmpdir("presets");
        std::fs::write(
            d.join("presets.json"),
            r#"{"version":1,"presets":[{"id":"abc","name":"Lab","description":"","adapter":null,
               "config":{"mode":"static","ip":"10.0.0.2","mask":"/8","gateway":"","dns_mode":"static",
               "dns1":"","dns2":"","extra_ips":["10.0.0.3/8",""],"metric":10}}]}"#,
        )
        .unwrap();
        let s = PresetStore::new(&d);
        assert_eq!(s.presets.len(), 1);
        let c = &s.presets[0].config;
        assert_eq!(c.ip, "10.0.0.2");
        assert_eq!(c.extra_ips, vec!["10.0.0.3/8"]);
        assert_eq!(c.metric, "10");
        assert_eq!(c.v6.mode, "unchanged");
        assert_eq!(c.v6.prefix, "64");
    }

    #[test]
    fn store_operations() {
        let d = tmpdir("ops");
        let mut s = PresetStore::new(&d);
        assert_eq!(s.presets.len(), 3); // presets par défaut au premier lancement
        let a = s.add("X", Config::default(), "");
        let b = s.add("X", Config::default(), "");
        assert_eq!(b.name, "X (2)");
        s.move_by(&b.id, -10);
        assert_eq!(s.presets[0].id, b.id);
        s.delete(&a.id);
        assert!(s.get(&a.id).is_none());
        let s2 = PresetStore::new(&d);
        assert_eq!(s2.presets.len(), s.presets.len());

        let mut h = History::new(&d);
        for i in 0..60 {
            h.add("eth", "Intel", Config::default(), Config::dhcp(), &format!("{i}"), true);
        }
        assert_eq!(h.entries.len(), History::MAX);
        assert_eq!(h.last_for("Intel").unwrap().label, "59");
    }

    #[test]
    fn summaries() {
        crate::i18n::init("fr");
        assert_eq!(summarize(&Config::dhcp()), "DHCP");
        let c = Config { ip: "192.168.1.5".into(), gateway: "192.168.1.1".into(), ..Default::default() };
        assert_eq!(summarize(&c), "192.168.1.5/24 · GW 192.168.1.1");
    }
}
