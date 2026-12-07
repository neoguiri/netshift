//! Connexions VPN Windows (module PowerShell VpnClient + rasdial) : lister, créer, modifier, supprimer,
//! connecter, déconnecter, routes du split tunneling.

use crate::exec::{run_args, run_ps, spawn_detached};
use crate::netbackend::{as_list, json_array, vbool, vint, vstr, vstrings};
use crate::tr;

pub fn tunnel_types() -> Vec<(&'static str, String)> {
    vec![
        ("Automatic", tr!("Automatique")),
        ("Ikev2", "IKEv2".into()),
        ("Sstp", "SSTP".into()),
        ("L2tp", "L2TP/IPsec".into()),
        ("Pptp", "PPTP".into()),
    ]
}

pub fn auth_methods() -> Vec<(&'static str, String)> {
    vec![
        ("MSChapv2", "MS-CHAP v2".into()),
        ("Eap", "EAP".into()),
        ("Pap", "PAP".into()),
        ("Chap", "CHAP".into()),
        ("MachineCertificate", tr!("Certificat machine")),
    ]
}

pub fn encryption_levels() -> Vec<(&'static str, String)> {
    vec![
        ("Required", tr!("Requis")),
        ("Maximum", tr!("Maximal")),
        ("Optional", tr!("Optionnel")),
        ("NoEncryption", tr!("Aucun")),
        ("Custom", tr!("Personnalisé")),
    ]
}

pub fn label_of(map: &[(&'static str, String)], key: &str) -> String {
    map.iter().find(|(k, _)| *k == key).map(|(_, v)| v.clone()).unwrap_or_else(|| key.to_string())
}

#[derive(Clone, Debug, PartialEq)]
pub struct Vpn {
    pub name: String,
    pub server: String,
    pub tunnel: String,
    pub auth: String,
    pub encryption: String,
    pub split: bool,
    pub remember: bool,
    pub dns_suffix: String,
    pub all_users: bool,
    pub status: String,
    pub routes: Vec<String>,
    pub idle: i64,
    pub ips: Vec<String>,
}

impl Vpn {
    pub fn connected(&self) -> bool {
        self.status.eq_ignore_ascii_case("connected")
    }
    pub fn key(&self) -> String {
        format!("{}:{}", if self.all_users { "all" } else { "me" }, self.name)
    }
    pub fn to_cfg(&self) -> VpnConfig {
        VpnConfig {
            name: self.name.clone(),
            server: self.server.clone(),
            tunnel: self.tunnel.clone(),
            auth: self.auth.clone(),
            encryption: self.encryption.clone(),
            split: self.split,
            remember: self.remember,
            dns_suffix: self.dns_suffix.clone(),
            all_users: self.all_users,
            routes: self.routes.clone(),
            psk: String::new(),
        }
    }
}

/// Contenu de l'éditeur.
#[derive(Clone, Debug, PartialEq)]
pub struct VpnConfig {
    pub name: String,
    pub server: String,
    pub tunnel: String,
    pub auth: String,
    pub encryption: String,
    pub split: bool,
    pub remember: bool,
    pub dns_suffix: String,
    pub all_users: bool,
    pub routes: Vec<String>,
    pub psk: String,
}

impl Default for VpnConfig {
    fn default() -> Self {
        VpnConfig {
            name: String::new(),
            server: String::new(),
            tunnel: "Automatic".into(),
            auth: "MSChapv2".into(),
            encryption: "Required".into(),
            split: false,
            remember: true,
            dns_suffix: String::new(),
            all_users: false,
            routes: vec![],
            psk: String::new(),
        }
    }
}

const PS_LIST: &str = r#"
$ErrorActionPreference='SilentlyContinue'
$res = @()
foreach ($all in @($false, $true)) {
  $list = if ($all) { Get-VpnConnection -AllUserConnection } else { Get-VpnConnection }
  foreach ($v in @($list)) {
    if (-not $v) { continue }
    $ips = @()
    if ("$($v.ConnectionStatus)" -eq 'Connected') {
      $ips = @(Get-NetIPAddress -InterfaceAlias $v.Name -AddressFamily IPv4 | ForEach-Object { "$($_.IPAddress)/$($_.PrefixLength)" })
    }
    $res += [pscustomobject]@{
      name=$v.Name; server=$v.ServerAddress; tunnel="$($v.TunnelType)"
      auth=@($v.AuthenticationMethod | ForEach-Object { "$_" }); encryption="$($v.EncryptionLevel)"
      split=[bool]$v.SplitTunneling; remember=[bool]$v.RememberCredential; dns_suffix="$($v.DnsSuffix)"
      all_users=$all; status="$($v.ConnectionStatus)"; idle=[int]$v.IdleDisconnectSeconds
      routes=@($v.Routes | ForEach-Object { "$($_.DestinationPrefix)" }); ips=$ips
    }
  }
}
ConvertTo-Json -InputObject @($res) -Depth 4 -Compress
"#;

fn or(s: String, default: &str) -> String {
    if s.is_empty() {
        default.to_string()
    } else {
        s
    }
}

pub fn parse_list(out: &str) -> Result<Vec<Vpn>, String> {
    let data = json_array(out)?;
    let mut vpns: Vec<Vpn> = as_list(Some(&data))
        .into_iter()
        .filter(|d| d.is_object())
        .map(|d| {
            let auth = vstrings(d, "auth");
            Vpn {
                name: vstr(d, "name"),
                server: vstr(d, "server"),
                tunnel: or(vstr(d, "tunnel"), "Automatic"),
                auth: auth.first().cloned().unwrap_or_else(|| "MSChapv2".into()),
                encryption: or(vstr(d, "encryption"), "Required"),
                split: vbool(d, "split", false),
                remember: vbool(d, "remember", false),
                dns_suffix: vstr(d, "dns_suffix"),
                all_users: vbool(d, "all_users", false),
                status: or(vstr(d, "status"), "Disconnected"),
                routes: vstrings(d, "routes"),
                idle: vint(d, "idle").unwrap_or(0),
                ips: vstrings(d, "ips"),
            }
        })
        .collect();
    vpns.sort_by_key(|v| (!v.connected(), v.name.to_lowercase()));
    Ok(vpns)
}

pub fn list_vpns() -> Result<Vec<Vpn>, String> {
    let (code, out) = run_ps(PS_LIST, 30);
    if code != 0 && !out.contains('[') {
        return Err(if out.is_empty() { tr!("Impossible de lire les connexions VPN") } else { out });
    }
    parse_list(&out)
}

// --------------------------------------------------------------------------- //
//  Validation et construction des commandes
// --------------------------------------------------------------------------- //
fn valid_route(r: &str) -> bool {
    let r = r.trim();
    let (ip, p) = match r.split_once('/') {
        Some((a, b)) => (a, Some(b)),
        None => (r, None),
    };
    if let Ok(v4) = ip.parse::<std::net::Ipv4Addr>() {
        let _ = v4;
        return match p {
            None => true,
            Some(p) => crate::ipv4::parse_mask(p).is_ok(),
        };
    }
    if ip.parse::<std::net::Ipv6Addr>().is_ok() {
        return match p {
            None => true,
            Some(p) => matches!(p.parse::<u32>(), Ok(0..=128)),
        };
    }
    false
}

pub fn validate(cfg: &VpnConfig, existing_names: &[String]) -> (Vec<String>, Vec<String>) {
    let mut errors = Vec::new();
    let mut warns = Vec::new();
    let name = cfg.name.trim();
    if name.is_empty() {
        errors.push(tr!("Nom de la connexion manquant"));
    } else if name.chars().any(|c| "\\/:*?\"<>|".contains(c)) {
        errors.push(tr!("Le nom ne peut pas contenir \\ / : * ? \" < > |"));
    } else if existing_names.iter().any(|n| n == name) {
        errors.push(tr!("Une connexion « {0} » existe déjà", name));
    }
    if cfg.server.trim().is_empty() {
        errors.push(tr!("Adresse du serveur manquante"));
    }
    let tunnel = cfg.tunnel.as_str();
    if !tunnel_types().iter().any(|(k, _)| *k == tunnel) {
        errors.push(tr!("Type de tunnel inconnu : {0}", tunnel));
    }
    if !auth_methods().iter().any(|(k, _)| *k == cfg.auth) {
        errors.push(tr!("Méthode d'authentification inconnue : {0}", &cfg.auth));
    }
    if !encryption_levels().iter().any(|(k, _)| *k == cfg.encryption) {
        errors.push(tr!("Niveau de chiffrement inconnu : {0}", &cfg.encryption));
    }
    if !cfg.psk.is_empty() && tunnel != "L2tp" {
        errors.push(tr!("La clé pré-partagée ne s'utilise qu'avec L2TP/IPsec"));
    }
    if tunnel == "Pptp" {
        warns.push(tr!("PPTP est obsolète et peu sûr : préfère IKEv2 ou SSTP si le serveur le permet"));
    }
    if cfg.encryption == "NoEncryption" {
        warns.push(tr!("Sans chiffrement, le trafic du VPN circule en clair"));
    }
    if tunnel == "Ikev2" && ["Pap", "Chap", "MSChapv2"].contains(&cfg.auth.as_str()) {
        warns.push(tr!("IKEv2 s'utilise en général avec EAP ou un certificat machine"));
    }
    for r in &cfg.routes {
        if !valid_route(r) {
            errors.push(tr!("Route invalide : {0} (format attendu : 10.0.0.0/8)", r));
        }
    }
    if !cfg.routes.is_empty() && !cfg.split {
        warns.push(tr!("Les routes ne servent qu'avec le split tunneling activé"));
    }
    (errors, warns)
}

fn q(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

fn common_params(cfg: &VpnConfig) -> Vec<String> {
    let mut p = vec![
        format!("-ServerAddress {}", q(cfg.server.trim())),
        format!("-TunnelType {}", cfg.tunnel),
        format!("-AuthenticationMethod {}", cfg.auth),
        format!("-EncryptionLevel {}", cfg.encryption),
        format!("-SplitTunneling:${}", cfg.split),
        format!("-RememberCredential:${}", cfg.remember),
    ];
    if !cfg.dns_suffix.trim().is_empty() {
        p.push(format!("-DnsSuffix {}", q(cfg.dns_suffix.trim())));
    }
    if cfg.tunnel == "L2tp" && !cfg.psk.is_empty() {
        p.push(format!("-L2tpPsk {}", q(&cfg.psk)));
    }
    p
}

fn scope(all_users: bool) -> &'static str {
    if all_users {
        " -AllUserConnection"
    } else {
        ""
    }
}

fn route_cmds(name: &str, all_users: bool, add: &[String], remove: &[String]) -> Vec<String> {
    let mut out: Vec<String> = remove
        .iter()
        .map(|r| format!("Remove-VpnConnectionRoute -ConnectionName {} -DestinationPrefix {}{} -Confirm:$false", q(name), q(r), scope(all_users)))
        .collect();
    out.extend(
        add.iter().map(|r| format!("Add-VpnConnectionRoute -ConnectionName {} -DestinationPrefix {}{}", q(name), q(r), scope(all_users))),
    );
    out
}

fn clean_routes(cfg: &VpnConfig) -> Vec<String> {
    cfg.routes.iter().map(|r| r.trim().to_string()).filter(|r| !r.is_empty()).collect()
}

pub fn build_create(cfg: &VpnConfig) -> Vec<String> {
    let name = cfg.name.trim();
    let mut cmds =
        vec![format!("Add-VpnConnection -Name {} {}{} -Force", q(name), common_params(cfg).join(" "), scope(cfg.all_users))];
    cmds.extend(route_cmds(name, cfg.all_users, &clean_routes(cfg), &[]));
    cmds
}

/// Modifie une connexion existante. Le nom et la portée ne sont pas modifiables (contrainte Windows) :
/// un renommage passe par une recréation (voir build_recreate).
pub fn build_update(old: &Vpn, cfg: &VpnConfig) -> Vec<String> {
    let mut cmds =
        vec![format!("Set-VpnConnection -Name {} {}{} -Force", q(&old.name), common_params(cfg).join(" "), scope(old.all_users))];
    let new_routes = clean_routes(cfg);
    let add: Vec<String> = new_routes.iter().filter(|r| !old.routes.contains(r)).cloned().collect();
    let remove: Vec<String> = old.routes.iter().filter(|r| !new_routes.contains(r)).cloned().collect();
    cmds.extend(route_cmds(&old.name, old.all_users, &add, &remove));
    cmds
}

pub fn build_remove(v: &Vpn) -> String {
    format!("Remove-VpnConnection -Name {}{} -Force", q(&v.name), scope(v.all_users))
}

pub fn build_recreate(old: &Vpn, cfg: &VpnConfig) -> Vec<String> {
    let mut v = vec![build_remove(old)];
    v.extend(build_create(cfg));
    v
}

/// Le journal ne doit jamais contenir la clé pré-partagée.
pub fn mask_psk(cmd: &str) -> String {
    const KEY: &str = "-L2tpPsk '";
    let Some(start) = cmd.find(KEY) else { return cmd.to_string() };
    let body = &cmd[start + KEY.len()..];
    let chars: Vec<char> = body.chars().collect();
    let mut i = 0;
    let mut consumed = 0;
    while i < chars.len() {
        if chars[i] == '\'' {
            if i + 1 < chars.len() && chars[i + 1] == '\'' {
                i += 2;
                consumed += 2;
                continue;
            }
            break;
        }
        consumed += chars[i].len_utf8();
        i += 1;
    }
    let rest_start = start + KEY.len() + consumed;
    let rest = cmd.get(rest_start..).unwrap_or("");
    let rest = rest.strip_prefix('\'').unwrap_or(rest);
    format!("{}-L2tpPsk '••••••'{}", &cmd[..start], rest)
}

pub fn run_commands(cmds: &[String], log: &mut dyn FnMut(String)) -> bool {
    for c in cmds {
        log(format!("PS> {}", mask_psk(c)));
        let (code, out) = run_ps(c, 60);
        if !out.is_empty() {
            log(out);
        }
        if code != 0 {
            return false;
        }
    }
    true
}

// --------------------------------------------------------------------------- //
//  Connexion / déconnexion
// --------------------------------------------------------------------------- //
fn rasdial_errors() -> Vec<(&'static str, String)> {
    vec![
        ("691", tr!("Identifiant ou mot de passe refusé")),
        ("800", tr!("Le serveur VPN ne répond pas (adresse, pare-feu ou type de tunnel)")),
        ("809", tr!("Connexion bloquée en chemin (NAT/pare-feu, ports IPsec UDP 500/4500)")),
        ("789", tr!("Échec de la négociation L2TP/IPsec (clé pré-partagée ou certificat)")),
        ("812", tr!("Connexion refusée par la stratégie du serveur")),
        ("868", tr!("Nom du serveur introuvable (DNS)")),
        ("13801", tr!("Certificat IKE invalide ou non approuvé")),
        ("703", tr!("Identifiants requis : utilise « Connecter avec la fenêtre Windows » ou saisis-les")),
    ]
}

pub fn connect(v: &Vpn, user: &str, password: &str) -> (bool, String) {
    let mut args = vec!["rasdial".to_string(), v.name.clone()];
    if !user.is_empty() {
        args.push(user.to_string());
        args.push(password.to_string());
    }
    let (code, out) = crate::exec::run(&args, 90);
    if code == 0 {
        return (true, out);
    }
    let padded = format!(" {out}");
    let hint = rasdial_errors()
        .into_iter()
        .find(|(num, _)| padded.contains(&format!(" {num}")) || code.to_string() == *num)
        .map(|(_, m)| m);
    (false, match hint {
        Some(h) => format!("{h}\n{out}"),
        None => out,
    })
}

/// Ouvre la boîte de connexion Windows (saisie et mémorisation des identifiants par Windows).
pub fn connect_dialog(v: &Vpn) {
    let _ = spawn_detached(&["rasphone".to_string(), "-d".to_string(), v.name.clone()]);
}

pub fn disconnect(v: &Vpn) -> (bool, String) {
    let (code, out) = run_args(&["rasdial", &v.name, "/disconnect"], 30);
    (code == 0, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vpn() -> Vpn {
        Vpn {
            name: "Bureau".into(),
            server: "vpn.example.com".into(),
            tunnel: "Ikev2".into(),
            auth: "Eap".into(),
            encryption: "Required".into(),
            split: true,
            remember: true,
            dns_suffix: String::new(),
            all_users: false,
            status: "Disconnected".into(),
            routes: vec!["10.0.0.0/8".into(), "172.16.0.0/12".into()],
            idle: 0,
            ips: vec![],
        }
    }

    #[test]
    fn create_and_update() {
        let mut cfg = vpn().to_cfg();
        cfg.name = "L'agence".into();
        let c = build_create(&cfg);
        assert!(c[0].starts_with("Add-VpnConnection -Name 'L''agence' -ServerAddress 'vpn.example.com' -TunnelType Ikev2"));
        assert!(c[0].contains("-SplitTunneling:$true"));
        assert!(c[0].ends_with(" -Force"));
        assert_eq!(c.len(), 3);

        let mut cfg = vpn().to_cfg();
        cfg.routes = vec!["10.0.0.0/8".into(), "192.168.50.0/24".into()];
        let u = build_update(&vpn(), &cfg);
        assert!(u[0].starts_with("Set-VpnConnection -Name 'Bureau'"));
        assert!(u[1].starts_with("Remove-VpnConnectionRoute -ConnectionName 'Bureau' -DestinationPrefix '172.16.0.0/12'"));
        assert!(u[2].starts_with("Add-VpnConnectionRoute -ConnectionName 'Bureau' -DestinationPrefix '192.168.50.0/24'"));
        let r = build_recreate(&vpn(), &cfg);
        assert_eq!(r[0], "Remove-VpnConnection -Name 'Bureau' -Force");
    }

    #[test]
    fn psk_is_masked() {
        let mut cfg = VpnConfig { name: "x".into(), server: "s".into(), tunnel: "L2tp".into(), psk: "se'cr'et".into(), ..Default::default() };
        let c = &build_create(&cfg)[0];
        assert!(c.contains("-L2tpPsk 'se''cr''et'"));
        let m = mask_psk(c);
        assert!(!m.contains("se''cr''et"));
        assert!(m.contains("-L2tpPsk '••••••' -Force"));
        cfg.tunnel = "Sstp".into();
        assert!(!validate(&cfg, &[]).0.is_empty());
    }

    #[test]
    fn validation() {
        let cfg = VpnConfig { name: "a/b".into(), server: "".into(), routes: vec!["nope".into()], ..Default::default() };
        let (e, w) = validate(&cfg, &[]);
        assert_eq!(e.len(), 3);
        assert_eq!(w.len(), 1);
        let cfg = VpnConfig { name: "Bureau".into(), server: "s".into(), ..Default::default() };
        assert_eq!(validate(&cfg, &["Bureau".into()]).0.len(), 1);
    }

    #[test]
    fn parse() {
        let out = r#"[{"name":"B","server":"s","tunnel":"Sstp","auth":"MSChapv2","encryption":"Required","split":false,
          "remember":true,"dns_suffix":"","all_users":true,"status":"Connected","idle":0,"routes":null,"ips":"10.8.0.2/32"},
          {"name":"A","server":"t","tunnel":"","auth":["Eap"],"status":"Disconnected","routes":["10.0.0.0/8"]}]"#;
        let v = parse_list(out).unwrap();
        assert_eq!(v[0].name, "B");
        assert_eq!(v[0].ips, vec!["10.8.0.2/32"]);
        assert_eq!(v[0].key(), "all:B");
        assert_eq!(v[1].tunnel, "Automatic");
        assert_eq!(v[1].auth, "Eap");
    }
}
