//! Accès système Windows : lecture et application des configurations IP.

use std::net::{Ipv4Addr, Ipv6Addr};

use serde_json::Value;

use crate::exec::{ps_quote, run, run_args, run_ps};
use crate::ipv4::{self, parse_mask, prefix_to_mask, Net};
use crate::store::{Config, V6Config};
use crate::tr;

// --------------------------------------------------------------------------- //
//  Modèle
// --------------------------------------------------------------------------- //
#[derive(Clone, Debug, PartialEq)]
pub struct IpAddr {
    pub ip: String,
    pub prefix: u8,
    pub origin: String, // Manual, Dhcp, RouterAdvertisement, WellKnown…
}

impl IpAddr {
    pub fn mask(&self) -> String {
        prefix_to_mask(self.prefix)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Adapter {
    pub name: String,
    pub description: String,
    pub status: String,
    pub mac: String,
    pub speed: String,
    pub index: u32,
    pub guid: String,
    pub virtual_: bool,
    pub dhcp: bool,
    pub dns_static: bool,
    pub mtu: Option<u32>,
    pub ips: Vec<IpAddr>,
    pub gateways: Vec<String>,
    pub dns: Vec<String>,
    pub kind: String,
    pub metric: Option<u32>,
    pub auto_metric: bool,
    pub dns_suffix: String,
    pub ipv6_enabled: bool,
    pub ips6: Vec<IpAddr>,
    pub gateways6: Vec<String>,
    pub dns6: Vec<String>,
    pub dns6_static: bool,
    pub router_discovery: bool,
}

impl Adapter {
    /// disabled / static / auto (SLAAC, DHCPv6).
    pub fn ipv6_mode(&self) -> &'static str {
        if !self.ipv6_enabled {
            "disabled"
        } else if self.ips6.iter().any(|i| i.origin == "Manual") || !self.router_discovery {
            "static"
        } else {
            "auto"
        }
    }

    /// Adresses IPv6 hors lien local (fe80::/10).
    pub fn global_ips6(&self) -> Vec<&IpAddr> {
        self.ips6.iter().filter(|i| !i.ip.to_lowercase().starts_with("fe80")).collect()
    }

    pub fn up(&self) -> bool {
        self.status.eq_ignore_ascii_case("up")
    }

    pub fn disabled(&self) -> bool {
        self.status.eq_ignore_ascii_case("disabled")
    }

    pub fn primary_ip(&self) -> Option<&IpAddr> {
        self.ips.iter().find(|i| !i.ip.starts_with("169.254.")).or_else(|| self.ips.first())
    }

    /// Convertit la configuration actuelle en configuration de preset.
    pub fn to_config(&self) -> Config {
        let p = self.primary_ip();
        let dns_manual = self.dns_static || !self.dhcp;
        Config {
            mode: if self.dhcp { "dhcp" } else { "static" }.into(),
            ip: if self.dhcp { String::new() } else { p.map(|p| p.ip.clone()).unwrap_or_default() },
            mask: if self.dhcp { String::new() } else { p.map(|p| p.mask()).unwrap_or_default() },
            gateway: if self.dhcp { String::new() } else { self.gateways.first().cloned().unwrap_or_default() },
            dns_mode: if dns_manual { "static" } else { "auto" }.into(),
            dns1: if dns_manual { self.dns.first().cloned().unwrap_or_default() } else { String::new() },
            dns2: if dns_manual { self.dns.get(1).cloned().unwrap_or_default() } else { String::new() },
            extra_ips: if self.dhcp {
                vec![]
            } else {
                self.ips
                    .iter()
                    .filter(|i| p.map(|p| p.ip != i.ip).unwrap_or(false))
                    .map(|i| format!("{}/{}", i.ip, i.prefix))
                    .collect()
            },
            adv: true,
            metric: match self.metric {
                Some(m) if !self.auto_metric => m.to_string(),
                _ => "auto".into(),
            },
            dns_suffix: self.dns_suffix.clone(),
            v6: self.to_v6_config(),
        }
    }

    pub fn to_v6_config(&self) -> V6Config {
        let mode = self.ipv6_mode();
        let manual: Vec<&IpAddr> = self.ips6.iter().filter(|i| i.origin == "Manual").collect();
        let st = mode == "static";
        let dns_ok = st || self.dns6_static;
        V6Config {
            mode: mode.into(),
            ip: if st { manual.first().map(|m| m.ip.clone()).unwrap_or_default() } else { String::new() },
            prefix: if st { manual.first().map(|m| m.prefix.to_string()).unwrap_or("64".into()) } else { "64".into() },
            gateway: if st { self.gateways6.first().cloned().unwrap_or_default() } else { String::new() },
            dns1: if dns_ok { self.dns6.first().cloned().unwrap_or_default() } else { String::new() },
            dns2: if dns_ok { self.dns6.get(1).cloned().unwrap_or_default() } else { String::new() },
        }
    }
}

// --------------------------------------------------------------------------- //
//  Type de carte (affichage et filtres)
// --------------------------------------------------------------------------- //
/// (clé, libellé, libellé court)
pub fn kinds() -> Vec<(&'static str, String, String)> {
    vec![
        ("ethernet", tr!("Ethernet"), "ETH".into()),
        ("wifi", tr!("Wi-Fi"), "WI-FI".into()),
        ("mobile", tr!("Mobile (4G/5G)"), "WWAN".into()),
        ("vpn", "VPN".into(), "VPN".into()),
        ("bluetooth", tr!("Bluetooth"), "BT".into()),
        ("virtual", tr!("Virtuelles"), "VIRT".into()),
        ("other", tr!("Autres"), tr!("AUTRE")),
    ]
}

pub fn kind_label(kind: &str) -> (String, String) {
    let k = kinds();
    let e = k.iter().find(|(key, _, _)| *key == kind).or_else(|| k.iter().find(|(key, _, _)| *key == "other")).unwrap();
    (e.1.clone(), e.2.clone())
}

const VPN_HINTS: &[&str] = &[
    "wireguard", "wintun", "openvpn", "tap-windows", "tap adapter", "tap-protonvpn", "vpn", "anyconnect", "fortinet",
    "fortissl", "fortivpn", "globalprotect", "pangp", "juniper", "pulse secure", "zscaler", "nordlynx", "tailscale",
    "zerotier", "forticlient", "check point", "sonicwall", "f5 ", "wan miniport",
];
const VIRTUAL_HINTS: &[&str] = &[
    "hyper-v", "vethernet", "vmware", "virtualbox", "parallels", "virtio", "loopback", "npcap", "docker", "wsl",
    "kernel debug", "teredo", "isatap", "6to4", "host-only", "qemu", "xen ",
];

/// Devine le type d'une carte à partir des propriétés renvoyées par Get-NetAdapter.
pub fn classify(name: &str, description: &str, media: &str, physical: &str, if_type: i64, virtual_: bool, hardware: bool) -> &'static str {
    let text = format!("{name} {description}").to_lowercase();
    let media = media.to_lowercase();
    let physical = physical.to_lowercase();
    if if_type == 23 || if_type == 131 || VPN_HINTS.iter().any(|h| text.contains(h)) {
        return "vpn";
    }
    if physical.contains("bluetooth") || text.contains("bluetooth") {
        return "bluetooth";
    }
    if media.contains("wireless wan") || physical.contains("wwan") || text.contains("mobile broadband") || if_type == 243 {
        return "mobile";
    }
    if media.contains("802.11")
        || physical.contains("802.11")
        || if_type == 71
        || ["wi-fi", "wifi", "wireless", "wlan"].iter().any(|h| text.contains(h))
    {
        return "wifi";
    }
    if virtual_ || VIRTUAL_HINTS.iter().any(|h| text.contains(h)) || (!hardware && if_type != 6) {
        return "virtual";
    }
    if media.contains("802.3") || physical.contains("802.3") || if_type == 6 {
        return "ethernet";
    }
    "other"
}

const PS_LIST: &str = r#"
$ErrorActionPreference='SilentlyContinue'
$ipifs  = Get-NetIPInterface -AddressFamily IPv4 | Group-Object ifIndex -AsHashTable -AsString
$addrs  = Get-NetIPAddress -AddressFamily IPv4 | Group-Object InterfaceIndex -AsHashTable -AsString
$addrsP = Get-NetIPAddress -AddressFamily IPv4 -PolicyStore PersistentStore | Group-Object InterfaceIndex -AsHashTable -AsString
$rts    = Get-NetRoute -DestinationPrefix '0.0.0.0/0' | Group-Object ifIndex -AsHashTable -AsString
$rtsP   = Get-NetRoute -DestinationPrefix '0.0.0.0/0' -PolicyStore PersistentStore | Group-Object ifIndex -AsHashTable -AsString
$dnss   = Get-DnsClientServerAddress -AddressFamily IPv4 | Group-Object InterfaceIndex -AsHashTable -AsString
$dcs    = Get-DnsClient | Group-Object InterfaceIndex -AsHashTable -AsString
$ipifs6 = Get-NetIPInterface -AddressFamily IPv6 | Group-Object ifIndex -AsHashTable -AsString
$addrs6 = Get-NetIPAddress -AddressFamily IPv6 | Group-Object InterfaceIndex -AsHashTable -AsString
$rts6   = Get-NetRoute -DestinationPrefix '::/0' | Group-Object ifIndex -AsHashTable -AsString
$rts6P  = Get-NetRoute -DestinationPrefix '::/0' -PolicyStore PersistentStore | Group-Object ifIndex -AsHashTable -AsString
$dnss6  = Get-DnsClientServerAddress -AddressFamily IPv6 | Group-Object InterfaceIndex -AsHashTable -AsString
$binds6 = Get-NetAdapterBinding -ComponentID ms_tcpip6 | Group-Object Name -AsHashTable -AsString
foreach ($n in 'dcs','ipifs6','addrs6','rts6','rts6P','dnss6','binds6') { if (-not (Get-Variable $n -ValueOnly)) { Set-Variable $n @{} } }
if (-not $ipifs) { $ipifs=@{} }; if (-not $addrs) { $addrs=@{} }; if (-not $addrsP) { $addrsP=@{} }
if (-not $rts) { $rts=@{} }; if (-not $rtsP) { $rtsP=@{} }; if (-not $dnss) { $dnss=@{} }
$res = foreach ($a in (Get-NetAdapter | Sort-Object ifIndex)) {
  $i = "$($a.ifIndex)"
  $ipif = $ipifs[$i] | Select-Object -First 1
  $ips = @($addrs[$i])
  if (-not $addrs[$i]) { $ips = @($addrsP[$i] | Where-Object { $_ }) }
  $gw = @($rts[$i] | ForEach-Object { $_.NextHop })
  if (-not $rts[$i]) { $gw = @($rtsP[$i] | ForEach-Object { $_.NextHop }) }
  $dns = @(($dnss[$i] | Select-Object -First 1).ServerAddresses)
  $reg = Get-ItemProperty "HKLM:\SYSTEM\CurrentControlSet\Services\Tcpip\Parameters\Interfaces\$($a.InterfaceGuid)"
  $dhcp = if ($ipif) { "$($ipif.Dhcp)" -eq 'Enabled' } else { [int]$reg.EnableDHCP -eq 1 }
  [pscustomobject]@{
    name=$a.Name; desc=$a.InterfaceDescription; status="$($a.Status)"; mac=$a.MacAddress
    speed="$($a.LinkSpeed)"; index=[int]$a.ifIndex; guid="$($a.InterfaceGuid)"; virtual=[bool]$a.Virtual
    dhcp=$dhcp; dns_static=[bool]($reg.NameServer); mtu=$ipif.NlMtu
    media="$($a.MediaType)"; physical="$($a.PhysicalMediaType)"; iftype=[int]$a.InterfaceType
    hardware=[bool]$a.HardwareInterface
    metric=$ipif.InterfaceMetric; automatic_metric=("$($ipif.AutomaticMetric)" -ne 'Disabled')
    dns_suffix="$(($dcs[$i] | Select-Object -First 1).ConnectionSpecificSuffix)"
    ipv6_enabled=[bool](($binds6[$a.Name] | Select-Object -First 1).Enabled)
    router_discovery=("$(($ipifs6[$i] | Select-Object -First 1).RouterDiscovery)" -ne 'Disabled')
    ips6=@($addrs6[$i] | Where-Object { $_ } | ForEach-Object { [pscustomobject]@{ip="$($_.IPAddress)".Split('%')[0]; prefix=[int]$_.PrefixLength; origin="$($_.PrefixOrigin)"} })
    gateways6=@(@($rts6[$i]) + @($rts6P[$i]) | Where-Object { $_ } | ForEach-Object { "$($_.NextHop)" } | Where-Object { $_ -and $_ -ne '::' } | Select-Object -Unique)
    dns6=@(($dnss6[$i] | Select-Object -First 1).ServerAddresses | Where-Object { $_ -notlike 'fec0:0:0:ffff::*' })
    dns6_static=[bool]((Get-ItemProperty "HKLM:\SYSTEM\CurrentControlSet\Services\Tcpip6\Parameters\Interfaces\$($a.InterfaceGuid)").NameServer)
    ips=@($ips | ForEach-Object { [pscustomobject]@{ip=$_.IPAddress; prefix=[int]$_.PrefixLength; origin="$($_.PrefixOrigin)"} })
    gateways=@($gw | Where-Object { $_ -and $_ -ne '0.0.0.0' } | Select-Object -Unique)
    dns=$dns
  }
}
ConvertTo-Json -InputObject @($res) -Depth 5 -Compress
"#;

// --- accès tolérant aux valeurs JSON produites par ConvertTo-Json
pub fn as_list(v: Option<&Value>) -> Vec<&Value> {
    match v {
        None | Some(Value::Null) => vec![],
        Some(Value::Array(a)) => a.iter().collect(),
        Some(other) => vec![other],
    }
}
pub fn vstr(d: &Value, key: &str) -> String {
    match d.get(key) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        _ => String::new(),
    }
}
pub fn vbool(d: &Value, key: &str, default: bool) -> bool {
    match d.get(key) {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0) != 0.0,
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Null) => false,
        _ => default,
    }
}
pub fn vint(d: &Value, key: &str) -> Option<i64> {
    match d.get(key) {
        Some(Value::Number(n)) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
        Some(Value::String(s)) => s.trim().parse().ok(),
        _ => None,
    }
}
pub fn vstrings(d: &Value, key: &str) -> Vec<String> {
    as_list(d.get(key))
        .into_iter()
        .filter_map(|x| match x {
            Value::String(s) if !s.is_empty() => Some(s.clone()),
            Value::Number(n) => Some(n.to_string()),
            _ => None,
        })
        .collect()
}

/// Extrait le premier tableau JSON d'une sortie PowerShell.
pub fn json_array(out: &str) -> Result<Value, String> {
    match out.find('[') {
        Some(start) => serde_json::from_str(&out[start..]).map_err(|e| e.to_string()),
        None => Ok(Value::Array(vec![])),
    }
}

fn parse_ips(d: &Value, key: &str) -> Vec<IpAddr> {
    as_list(d.get(key))
        .into_iter()
        .filter(|x| x.is_object() && !vstr(x, "ip").is_empty())
        .map(|x| IpAddr {
            ip: vstr(x, "ip"),
            prefix: vint(x, "prefix").unwrap_or(0).clamp(0, 128) as u8,
            origin: vstr(x, "origin"),
        })
        .collect()
}

pub fn parse_adapters(data: &Value) -> Vec<Adapter> {
    as_list(Some(data))
        .into_iter()
        .filter(|d| d.is_object())
        .map(|d| {
            let name = vstr(d, "name");
            let desc = vstr(d, "desc");
            let kind = classify(
                &name,
                &desc,
                &vstr(d, "media"),
                &vstr(d, "physical"),
                vint(d, "iftype").unwrap_or(0),
                vbool(d, "virtual", false),
                vbool(d, "hardware", true),
            );
            Adapter {
                name,
                description: desc,
                status: vstr(d, "status"),
                mac: vstr(d, "mac"),
                speed: vstr(d, "speed"),
                index: vint(d, "index").unwrap_or(0).max(0) as u32,
                guid: vstr(d, "guid"),
                virtual_: vbool(d, "virtual", false),
                dhcp: vbool(d, "dhcp", false),
                dns_static: vbool(d, "dns_static", false),
                mtu: vint(d, "mtu").map(|m| m.max(0) as u32),
                ips: parse_ips(d, "ips"),
                gateways: vstrings(d, "gateways"),
                dns: vstrings(d, "dns"),
                kind: kind.into(),
                metric: vint(d, "metric").map(|m| m.max(0) as u32),
                auto_metric: vbool(d, "automatic_metric", true),
                dns_suffix: vstr(d, "dns_suffix"),
                ipv6_enabled: vbool(d, "ipv6_enabled", true),
                router_discovery: vbool(d, "router_discovery", true),
                ips6: parse_ips(d, "ips6"),
                gateways6: vstrings(d, "gateways6"),
                dns6: vstrings(d, "dns6"),
                dns6_static: vbool(d, "dns6_static", false),
            }
        })
        .collect()
}

pub fn list_adapters() -> Result<Vec<Adapter>, String> {
    let (code, out) = run_ps(PS_LIST, 45);
    if code != 0 || out.is_empty() {
        return Err(if out.is_empty() { tr!("Impossible de lire les cartes réseau") } else { out });
    }
    Ok(parse_adapters(&json_array(&out)?))
}

// --------------------------------------------------------------------------- //
//  Validation
// --------------------------------------------------------------------------- //
pub fn check_ip(value: &str, label: &str) -> Result<Ipv4Addr, String> {
    ipv4::parse_ip(value).ok_or_else(|| {
        let v = if value.is_empty() { tr!("(vide)") } else { value.to_string() };
        tr!("{0} invalide : {1}", label, v)
    })
}

pub fn split_ip_prefix(text: &str, default_prefix: u8) -> Result<(Ipv4Addr, u8), String> {
    let t = text.trim();
    let label = tr!("IP supplémentaire");
    match t.split_once('/') {
        Some((ip, m)) => Ok((check_ip(ip, &label)?, parse_mask(m)?)),
        None => Ok((check_ip(t, &label)?, default_prefix)),
    }
}

pub fn valid_dns_suffix(s: &str) -> bool {
    // [A-Za-z0-9]([A-Za-z0-9-]{0,62})(\.[A-Za-z0-9-]{1,63})*\.?
    let s = s.strip_suffix('.').unwrap_or(s);
    let ok_char = |c: char| c.is_ascii_alphanumeric() || c == '-';
    for (i, label) in s.split('.').enumerate() {
        let n = label.chars().count();
        if n == 0 || n > 63 || !label.chars().all(ok_char) {
            return false;
        }
        if i == 0 && !label.chars().next().unwrap().is_ascii_alphanumeric() {
            return false;
        }
    }
    true
}

/// Renvoie (erreurs, avertissements).
pub fn validate_config(cfg: &Config) -> (Vec<String>, Vec<String>) {
    let mut errors = Vec::new();
    let mut warns = Vec::new();
    if cfg.mode == "static" {
        let r: Result<(), String> = (|| {
            let ip = check_ip(&cfg.ip, &tr!("Adresse IP"))?;
            let prefix = parse_mask(&cfg.mask)?;
            let net = Net::new(ip, prefix);
            if prefix < 31 && (ip == net.network() || ip == net.broadcast()) {
                errors.push(tr!("{0} est l'adresse réseau ou broadcast de {1}", ip.to_string(), net.to_string()));
            }
            let gw = cfg.gateway.trim();
            if !gw.is_empty() {
                let gwa = check_ip(gw, &tr!("Passerelle"))?;
                if !net.contains(gwa) {
                    warns.push(tr!("La passerelle {0} n'est pas dans le sous-réseau {1}", gw, net.to_string()));
                }
                if gwa == ip {
                    errors.push(tr!("La passerelle est identique à l'adresse IP"));
                }
            }
            for extra in &cfg.extra_ips {
                if !extra.trim().is_empty() {
                    split_ip_prefix(extra, prefix)?;
                }
            }
            Ok(())
        })();
        if let Err(e) = r {
            errors.push(e);
        }
    }
    if cfg.adv {
        let m = cfg.metric.trim().to_lowercase();
        let m = if m.is_empty() { "auto".to_string() } else { m };
        let numeric_ok = m.chars().all(|c| c.is_ascii_digit()) && matches!(m.parse::<u32>(), Ok(1..=9999));
        if m != "auto" && !numeric_ok {
            errors.push(tr!("Métrique invalide : « auto » ou un entier de 1 à 9999"));
        }
        let suffix = cfg.dns_suffix.trim();
        if !suffix.is_empty() && !valid_dns_suffix(suffix) {
            errors.push(tr!("Suffixe DNS invalide : {0}", suffix));
        }
    }
    errors.extend(validate_v6(&cfg.v6));
    if cfg.dns_mode == "static" || cfg.mode == "static" {
        for (v, lbl) in [(&cfg.dns1, tr!("DNS primaire")), (&cfg.dns2, tr!("DNS secondaire"))] {
            if !v.trim().is_empty() {
                if let Err(e) = check_ip(v, &lbl) {
                    errors.push(e);
                }
            }
        }
    }
    (errors, warns)
}

pub const V6_MODES: &[&str] = &["unchanged", "auto", "static", "disabled"];

pub fn check_ip6(value: &str, label: &str) -> Result<Ipv6Addr, String> {
    let v = value.trim().split('%').next().unwrap_or("");
    v.parse::<Ipv6Addr>().map_err(|_| {
        let shown = if value.is_empty() { tr!("(vide)") } else { value.to_string() };
        tr!("{0} invalide : {1}", label, shown)
    })
}

fn is_link_local6(ip: &Ipv6Addr) -> bool {
    (ip.segments()[0] & 0xffc0) == 0xfe80
}

pub fn validate_v6(v6: &V6Config) -> Vec<String> {
    if v6.mode.is_empty() || v6.mode == "unchanged" || v6.mode == "disabled" {
        return vec![];
    }
    if !V6_MODES.contains(&v6.mode.as_str()) {
        return vec![tr!("Mode IPv6 inconnu : {0}", &v6.mode)];
    }
    let mut errors = Vec::new();
    if v6.mode == "static" {
        match check_ip6(&v6.ip, &tr!("Adresse IPv6")) {
            Ok(ip) => {
                if is_link_local6(&ip) || ip.is_multicast() || ip.is_unspecified() || ip.is_loopback() {
                    errors.push(tr!("{0} ne peut pas être utilisée comme adresse statique", ip.to_string()));
                }
            }
            Err(e) => errors.push(e),
        }
        let p = v6.prefix.trim().trim_start_matches('/');
        if !(p.chars().all(|c| c.is_ascii_digit()) && matches!(p.parse::<u32>(), Ok(1..=128))) {
            errors.push(tr!("Préfixe IPv6 invalide (1 à 128, généralement 64)"));
        }
        if !v6.gateway.trim().is_empty() {
            if let Err(e) = check_ip6(&v6.gateway, &tr!("Passerelle IPv6")) {
                errors.push(e);
            }
        }
    }
    for (v, lbl) in [(&v6.dns1, tr!("DNS IPv6 primaire")), (&v6.dns2, tr!("DNS IPv6 secondaire"))] {
        if !v.trim().is_empty() {
            if let Err(e) = check_ip6(v, &lbl) {
                errors.push(e);
            }
        }
    }
    errors
}

// --------------------------------------------------------------------------- //
//  Construction des commandes
// --------------------------------------------------------------------------- //
#[derive(Clone, Debug, PartialEq)]
pub enum Cmd {
    Argv(Vec<String>),
    Ps(String),
}

fn netsh(args: &[String]) -> Cmd {
    let mut v: Vec<String> = ["netsh", "interface", "ipv4"].iter().map(|s| s.to_string()).collect();
    v.extend(args.iter().cloned());
    Cmd::Argv(v)
}

fn netsh6(args: &[String]) -> Cmd {
    let mut v: Vec<String> = ["netsh", "interface", "ipv6"].iter().map(|s| s.to_string()).collect();
    v.extend(args.iter().cloned());
    Cmd::Argv(v)
}

macro_rules! sv {
    ($($x:expr),* $(,)?) => { vec![$($x.to_string()),*] };
}

/// IPv6 : auto (SLAAC/DHCPv6), statique, ou désactivé (liaison ms_tcpip6). « unchanged » ne touche à rien.
pub fn build_v6_commands(adapter: &Adapter, v6: &V6Config) -> Result<Vec<Cmd>, String> {
    let mode = v6.mode.as_str();
    if mode.is_empty() || mode == "unchanged" {
        return Ok(vec![]);
    }
    let idx = adapter.index.to_string();
    let name = ps_quote(&adapter.name);
    if mode == "disabled" {
        return Ok(if adapter.ipv6_enabled {
            vec![Cmd::Ps(format!("Disable-NetAdapterBinding -Name '{name}' -ComponentID ms_tcpip6 -Confirm:$false"))]
        } else {
            vec![]
        });
    }
    let mut cmds = Vec::new();
    if !adapter.ipv6_enabled {
        cmds.push(Cmd::Ps(format!("Enable-NetAdapterBinding -Name '{name}' -ComponentID ms_tcpip6 -Confirm:$false")));
    }
    let new_ip = if mode == "static" { Some(check_ip6(&v6.ip, "Adresse IPv6")?.to_string()) } else { None };
    for a in &adapter.ips6 {
        if a.origin == "Manual" && Some(&a.ip) != new_ip.as_ref() {
            cmds.push(netsh6(&sv!["delete", "address", format!("interface={idx}"), format!("address={}", a.ip)]));
        }
    }
    for gw in &adapter.gateways6 {
        cmds.push(netsh6(&sv!["delete", "route", "prefix=::/0", format!("interface={idx}"), format!("nexthop={gw}")]));
    }
    if mode == "auto" {
        cmds.push(netsh6(&sv!["set", "interface", format!("interface={idx}"), "routerdiscovery=enabled"]));
    } else {
        let p = v6.prefix.trim().trim_start_matches('/');
        let prefix = if p.is_empty() { "64" } else { p };
        cmds.push(netsh6(&sv!["set", "interface", format!("interface={idx}"), "routerdiscovery=disabled"]));
        cmds.push(netsh6(&sv!["add", "address", format!("interface={idx}"), format!("address={}/{prefix}", new_ip.clone().unwrap())]));
        if !v6.gateway.trim().is_empty() {
            let gw = check_ip6(&v6.gateway, "Passerelle IPv6")?;
            cmds.push(netsh6(&sv!["add", "route", "prefix=::/0", format!("interface={idx}"), format!("nexthop={gw}")]));
        }
    }
    let mut servers = Vec::new();
    for s in [&v6.dns1, &v6.dns2] {
        if !s.trim().is_empty() {
            servers.push(check_ip6(s, "DNS IPv6")?.to_string());
        }
    }
    if let Some(first) = servers.first() {
        cmds.push(netsh6(&sv!["set", "dnsservers", format!("name={idx}"), "source=static", format!("address={first}"), "register=primary", "validate=no"]));
        for (i, s) in servers.iter().enumerate().skip(1) {
            cmds.push(netsh6(&sv!["add", "dnsservers", format!("name={idx}"), format!("address={s}"), format!("index={}", i + 1), "validate=no"]));
        }
    } else {
        cmds.push(netsh6(&sv!["set", "dnsservers", format!("name={idx}"), "source=dhcp"]));
    }
    Ok(cmds)
}

/// Liste de commandes : argv netsh ou script PowerShell. L'interface est désignée par son index
/// (robuste aux noms localisés ou non ASCII).
pub fn build_commands(adapter: &Adapter, cfg: &Config) -> Result<Vec<Cmd>, String> {
    let n = format!("name={}", adapter.index);
    let mut cmds = Vec::new();
    let dns_static;
    if cfg.is_dhcp() {
        cmds.push(netsh(&sv!["set", "address", n, "source=dhcp"]));
        dns_static = cfg.dns_mode == "static" && (!cfg.dns1.is_empty() || !cfg.dns2.is_empty());
    } else {
        let prefix = parse_mask(&cfg.mask)?;
        let mask = prefix_to_mask(prefix);
        let gw = cfg.gateway.trim();
        let mut cmd = sv!["set", "address", n, "source=static", format!("address={}", cfg.ip.trim()), format!("mask={mask}")];
        if gw.is_empty() {
            cmd.push("gateway=none".into());
        } else {
            cmd.push(format!("gateway={gw}"));
            cmd.push("gwmetric=0".into());
        }
        cmds.push(netsh(&cmd));
        for extra in &cfg.extra_ips {
            if !extra.trim().is_empty() {
                let (ip, p) = split_ip_prefix(extra, prefix)?;
                cmds.push(netsh(&sv!["add", "address", n, format!("address={ip}"), format!("mask={}", prefix_to_mask(p))]));
            }
        }
        dns_static = true;
    }
    if dns_static {
        let servers: Vec<String> =
            [&cfg.dns1, &cfg.dns2].iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
        if let Some(first) = servers.first() {
            cmds.push(netsh(&sv!["set", "dnsservers", n, "source=static", format!("address={first}"), "register=primary", "validate=no"]));
            for (i, s) in servers.iter().enumerate().skip(1) {
                cmds.push(netsh(&sv!["add", "dnsservers", n, format!("address={s}"), format!("index={}", i + 1), "validate=no"]));
            }
        } else {
            cmds.push(netsh(&sv!["set", "dnsservers", n, "source=static", "address=none", "register=primary", "validate=no"]));
        }
    } else {
        cmds.push(netsh(&sv!["set", "dnsservers", n, "source=dhcp"]));
    }
    if cfg.adv {
        let idx = adapter.index;
        let m = cfg.metric.trim().to_lowercase();
        if m.is_empty() || m == "auto" {
            cmds.push(Cmd::Ps(format!("Set-NetIPInterface -InterfaceIndex {idx} -AddressFamily IPv4 -AutomaticMetric Enabled")));
        } else {
            let mv: u32 = m.parse().map_err(|_| tr!("Métrique invalide : « auto » ou un entier de 1 à 9999"))?;
            cmds.push(Cmd::Ps(format!("Set-NetIPInterface -InterfaceIndex {idx} -AddressFamily IPv4 -InterfaceMetric {mv}")));
        }
        let suffix = ps_quote(cfg.dns_suffix.trim());
        cmds.push(Cmd::Ps(format!("Set-DnsClient -InterfaceIndex {idx} -ConnectionSpecificSuffix '{suffix}'")));
    }
    cmds.extend(build_v6_commands(adapter, &cfg.v6)?);
    Ok(cmds)
}

fn harmless(out: &str) -> bool {
    let o = out.to_lowercase();
    ["déjà", "already", "deja"].iter().any(|k| o.contains(k))
}

/// Applique une configuration ; `log` reçoit les commandes et leur sortie.
pub fn apply_config(adapter: &Adapter, cfg: &Config, log: &mut dyn FnMut(String)) -> bool {
    let cmds = match build_commands(adapter, cfg) {
        Ok(c) => c,
        Err(e) => {
            log(e);
            return false;
        }
    };
    let mut ok = true;
    for cmd in cmds {
        let (code, out) = match &cmd {
            Cmd::Ps(s) => {
                log(format!("PS> {s}"));
                run_ps(s, 60)
            }
            Cmd::Argv(a) => {
                log(format!("$ {}", a.join(" ")));
                run(a, 60)
            }
        };
        if !out.is_empty() {
            log(out.clone());
        }
        // netsh renvoie 1 quand la config est déjà identique (« DHCP est déjà activé… »)
        if code != 0 && !harmless(&out) {
            ok = false;
        }
    }
    ok
}

// --------------------------------------------------------------------------- //
//  Actions sur la carte
// --------------------------------------------------------------------------- //
pub fn set_adapter_enabled(adapter: &Adapter, enabled: bool) -> (i32, String) {
    let verb = if enabled { "Enable-NetAdapter" } else { "Disable-NetAdapter" };
    run_ps(&format!("{verb} -InterfaceDescription '{}' -Confirm:$false", ps_quote(&adapter.description)), 60)
}

pub fn rename_adapter(adapter: &Adapter, new_name: &str) -> (i32, String) {
    run_ps(
        &format!(
            "Rename-NetAdapter -InterfaceDescription '{}' -NewName '{}' -Confirm:$false",
            ps_quote(&adapter.description),
            ps_quote(new_name)
        ),
        60,
    )
}

pub fn set_mtu(adapter: &Adapter, mtu: u32) -> (i32, String) {
    run_args(
        &["netsh", "interface", "ipv4", "set", "subinterface", &adapter.index.to_string(), &format!("mtu={mtu}"), "store=persistent"],
        60,
    )
}

pub fn dhcp_renew(adapter: &Adapter) -> (i32, String) {
    run_args(&["ipconfig", "/renew", &adapter.name], 90)
}

pub fn dhcp_release(adapter: &Adapter) -> (i32, String) {
    run_args(&["ipconfig", "/release", &adapter.name], 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn adapter() -> Adapter {
        Adapter {
            name: "Ethernet".into(),
            description: "Intel(R) Ethernet".into(),
            status: "Up".into(),
            mac: "00-11-22-33-44-55".into(),
            speed: "1 Gbps".into(),
            index: 12,
            guid: "{GUID}".into(),
            virtual_: false,
            dhcp: false,
            dns_static: true,
            mtu: Some(1500),
            ips: vec![
                IpAddr { ip: "192.168.1.10".into(), prefix: 24, origin: "Manual".into() },
                IpAddr { ip: "10.0.0.5".into(), prefix: 8, origin: "Manual".into() },
            ],
            gateways: vec!["192.168.1.1".into()],
            dns: vec!["1.1.1.1".into(), "8.8.8.8".into()],
            kind: "ethernet".into(),
            metric: Some(25),
            auto_metric: true,
            dns_suffix: String::new(),
            ipv6_enabled: true,
            ips6: vec![IpAddr { ip: "fe80::1".into(), prefix: 64, origin: "WellKnown".into() }],
            gateways6: vec![],
            dns6: vec![],
            dns6_static: false,
            router_discovery: true,
        }
    }

    fn argvs(cmds: &[Cmd]) -> Vec<String> {
        cmds.iter()
            .map(|c| match c {
                Cmd::Argv(a) => a.join(" "),
                Cmd::Ps(s) => format!("PS {s}"),
            })
            .collect()
    }

    #[test]
    fn static_commands() {
        let cfg = Config {
            ip: "192.168.1.50".into(),
            mask: "/24".into(),
            gateway: "192.168.1.1".into(),
            dns1: "1.1.1.1".into(),
            dns2: "9.9.9.9".into(),
            extra_ips: vec!["10.0.0.5/8".into()],
            ..Default::default()
        };
        let c = argvs(&build_commands(&adapter(), &cfg).unwrap());
        assert_eq!(c[0], "netsh interface ipv4 set address name=12 source=static address=192.168.1.50 mask=255.255.255.0 gateway=192.168.1.1 gwmetric=0");
        assert_eq!(c[1], "netsh interface ipv4 add address name=12 address=10.0.0.5 mask=255.0.0.0");
        assert_eq!(c[2], "netsh interface ipv4 set dnsservers name=12 source=static address=1.1.1.1 register=primary validate=no");
        assert_eq!(c[3], "netsh interface ipv4 add dnsservers name=12 address=9.9.9.9 index=2 validate=no");
        assert_eq!(c.len(), 4);
    }

    #[test]
    fn dhcp_commands() {
        let c = argvs(&build_commands(&adapter(), &Config::dhcp()).unwrap());
        assert_eq!(c, vec!["netsh interface ipv4 set address name=12 source=dhcp", "netsh interface ipv4 set dnsservers name=12 source=dhcp"]);
        let cfg = Config { dns_mode: "static".into(), dns1: "1.1.1.1".into(), ..Config::dhcp() };
        let c = argvs(&build_commands(&adapter(), &cfg).unwrap());
        assert!(c[1].contains("source=static address=1.1.1.1"));
    }

    #[test]
    fn advanced_and_v6() {
        let mut cfg = Config { ip: "10.1.1.2".into(), adv: true, metric: "10".into(), dns_suffix: "corp.example".into(), ..Default::default() };
        cfg.v6 = V6Config { mode: "static".into(), ip: "2001:db8::25".into(), prefix: "64".into(), gateway: "fe80::1".into(), ..Default::default() };
        let c = argvs(&build_commands(&adapter(), &cfg).unwrap());
        assert!(c.contains(&"PS Set-NetIPInterface -InterfaceIndex 12 -AddressFamily IPv4 -InterfaceMetric 10".to_string()));
        assert!(c.contains(&"PS Set-DnsClient -InterfaceIndex 12 -ConnectionSpecificSuffix 'corp.example'".to_string()));
        assert!(c.contains(&"netsh interface ipv6 add address interface=12 address=2001:db8::25/64".to_string()));
        assert!(c.contains(&"netsh interface ipv6 add route prefix=::/0 interface=12 nexthop=fe80::1".to_string()));
        assert!(c.contains(&"netsh interface ipv6 set dnsservers name=12 source=dhcp".to_string()));
        let mut a = adapter();
        a.ipv6_enabled = true;
        let v6 = V6Config { mode: "disabled".into(), ..Default::default() };
        let c = argvs(&build_v6_commands(&a, &v6).unwrap());
        assert_eq!(c, vec!["PS Disable-NetAdapterBinding -Name 'Ethernet' -ComponentID ms_tcpip6 -Confirm:$false"]);
    }

    #[test]
    fn validation() {
        let ok = Config { ip: "192.168.1.50".into(), gateway: "192.168.1.1".into(), ..Default::default() };
        assert_eq!(validate_config(&ok), (vec![], vec![]));
        let bad = Config { ip: "192.168.1.0".into(), ..Default::default() };
        assert_eq!(validate_config(&bad).0.len(), 1);
        let warn = Config { ip: "192.168.1.50".into(), gateway: "10.0.0.1".into(), ..Default::default() };
        assert_eq!(validate_config(&warn).1.len(), 1);
        let same = Config { ip: "192.168.1.50".into(), gateway: "192.168.1.50".into(), ..Default::default() };
        assert_eq!(validate_config(&same).0.len(), 1);
        let metric = Config { ip: "10.0.0.2".into(), adv: true, metric: "0".into(), ..Default::default() };
        assert_eq!(validate_config(&metric).0.len(), 1);
        let suffix = Config { ip: "10.0.0.2".into(), adv: true, dns_suffix: "-bad".into(), ..Default::default() };
        assert_eq!(validate_config(&suffix).0.len(), 1);
        assert!(valid_dns_suffix("corp.example."));
        let mut v6 = Config::dhcp();
        v6.v6 = V6Config { mode: "static".into(), ip: "fe80::5".into(), prefix: "129".into(), ..Default::default() };
        assert_eq!(validate_config(&v6).0.len(), 2);
    }

    #[test]
    fn to_config_roundtrip() {
        let c = adapter().to_config();
        assert_eq!(c.mode, "static");
        assert_eq!(c.ip, "192.168.1.10");
        assert_eq!(c.mask, "255.255.255.0");
        assert_eq!(c.extra_ips, vec!["10.0.0.5/8"]);
        assert_eq!(c.dns1, "1.1.1.1");
        assert_eq!(c.v6.mode, "auto");
        assert_eq!(c.metric, "auto");
    }

    #[test]
    fn classification() {
        assert_eq!(classify("Wi-Fi", "Intel Wireless-AC", "Native 802.11", "", 71, false, true), "wifi");
        assert_eq!(classify("Ethernet", "Realtek PCIe GbE", "802.3", "802.3", 6, false, true), "ethernet");
        assert_eq!(classify("wg0", "WireGuard Tunnel", "", "", 53, true, false), "vpn");
        assert_eq!(classify("vEthernet (WSL)", "Hyper-V Virtual Ethernet Adapter", "802.3", "", 6, true, false), "virtual");
        assert_eq!(classify("BT", "Bluetooth Device (PAN)", "", "BlueTooth", 6, false, true), "bluetooth");
    }

    #[test]
    fn parse_powershell_json() {
        let out = r#"WARNING: x
[{"name":"Ethernet","desc":"Intel","status":"Up","mac":"AA-BB","speed":"1 Gbps","index":7,"guid":"{G}",
"virtual":false,"dhcp":true,"dns_static":false,"mtu":1500,"media":"802.3","physical":"802.3","iftype":6,
"hardware":true,"metric":25,"automatic_metric":true,"dns_suffix":"","ipv6_enabled":true,"router_discovery":true,
"ips6":{"ip":"fe80::1","prefix":64,"origin":"WellKnown"},"gateways6":[],"dns6":null,"dns6_static":false,
"ips":[{"ip":"192.168.1.20","prefix":24,"origin":"Dhcp"}],"gateways":"192.168.1.1","dns":["192.168.1.1"]}]"#;
        let a = parse_adapters(&json_array(out).unwrap());
        assert_eq!(a.len(), 1);
        assert_eq!(a[0].ips6.len(), 1);
        assert_eq!(a[0].gateways, vec!["192.168.1.1"]);
        assert_eq!(a[0].kind, "ethernet");
        assert!(a[0].dhcp);
    }
}
