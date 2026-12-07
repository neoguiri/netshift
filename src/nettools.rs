//! Outils réseau : ping ICMP natif, ARP, scan de sous-réseau, test de ports, calculs.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use windows_sys::Win32::NetworkManagement::IpHelper::{
    IcmpCloseHandle, IcmpCreateFile, IcmpSendEcho, SendARP, ICMP_ECHO_REPLY, IP_OPTION_INFORMATION,
};

use crate::ipv4::{self, Net};
use crate::tr;

// --------------------------------------------------------------------------- //
//  Winsock
// --------------------------------------------------------------------------- //
pub fn wsa_init() {
    static INIT: OnceLock<()> = OnceLock::new();
    INIT.get_or_init(|| unsafe {
        let mut data: windows_sys::Win32::Networking::WinSock::WSADATA = std::mem::zeroed();
        windows_sys::Win32::Networking::WinSock::WSAStartup(0x0202, &mut data);
    });
}

/// Résolution IPv4 (équivalent de socket.gethostbyname).
pub fn resolve_v4(host: &str) -> Option<Ipv4Addr> {
    if let Ok(ip) = host.trim().parse::<Ipv4Addr>() {
        return Some(ip);
    }
    (host.trim(), 0).to_socket_addrs().ok()?.find_map(|a| match a.ip() {
        IpAddr::V4(v) => Some(v),
        _ => None,
    })
}

// --------------------------------------------------------------------------- //
//  ICMP via iphlpapi (pas de sous-processus, pas besoin d'être admin)
// --------------------------------------------------------------------------- //
#[derive(Clone, Debug, Default)]
pub struct PingResult {
    pub ok: bool,
    pub rtt: Option<u32>,
    pub ttl: Option<u8>,
    pub reply_from: String,
    pub error: String,
}

fn icmp_status(code: u32) -> Option<String> {
    Some(match code {
        11002 => tr!("Réseau de destination inaccessible"),
        11003 => tr!("Hôte de destination inaccessible"),
        11010 => tr!("Délai d'attente dépassé"),
        11013 => tr!("TTL expiré"),
        11050 => tr!("Échec général"),
        _ => return None,
    })
}

fn ip_to_ulong(ip: Ipv4Addr) -> u32 {
    u32::from_le_bytes(ip.octets())
}

fn ulong_to_ip(v: u32) -> Ipv4Addr {
    Ipv4Addr::from(v.to_le_bytes())
}

pub fn ping_ip(ip: Ipv4Addr, timeout_ms: u32, size: usize, ttl: u8) -> PingResult {
    unsafe {
        let handle = IcmpCreateFile();
        if handle.is_null() || handle as isize == -1 {
            return PingResult { error: tr!("IcmpCreateFile a échoué"), ..Default::default() };
        }
        let data = vec![0x61u8; size];
        let opts = IP_OPTION_INFORMATION { Ttl: ttl, Tos: 0, Flags: 0, OptionsSize: 0, OptionsData: std::ptr::null_mut() };
        let buf_size = std::mem::size_of::<ICMP_ECHO_REPLY>() + size + 64;
        // tampon aligné sur 8 octets
        let mut buf = vec![0u64; buf_size.div_ceil(8)];
        let n = IcmpSendEcho(
            handle,
            ip_to_ulong(ip),
            data.as_ptr() as *const _,
            size as u16,
            &opts,
            buf.as_mut_ptr() as *mut _,
            (buf.len() * 8) as u32,
            timeout_ms,
        );
        let err = windows_sys::Win32::Foundation::GetLastError();
        IcmpCloseHandle(handle);
        let rep = &*(buf.as_ptr() as *const ICMP_ECHO_REPLY);
        let src = if rep.Address != 0 { ulong_to_ip(rep.Address).to_string() } else { String::new() };
        if n == 0 {
            let code = if rep.Status != 0 { rep.Status } else { err };
            return PingResult {
                reply_from: src,
                error: icmp_status(code).unwrap_or_else(|| tr!("Délai d'attente dépassé")),
                ..Default::default()
            };
        }
        if rep.Status != 0 {
            return PingResult {
                rtt: Some(rep.RoundTripTime),
                reply_from: src,
                error: icmp_status(rep.Status).unwrap_or_else(|| tr!("Statut ICMP {0}", rep.Status)),
                ..Default::default()
            };
        }
        PingResult { ok: true, rtt: Some(rep.RoundTripTime), ttl: Some(rep.Options.Ttl), reply_from: src, error: String::new() }
    }
}

pub fn ping(host: &str, timeout_ms: u32, size: usize, ttl: u8) -> PingResult {
    match resolve_v4(host) {
        Some(ip) => ping_ip(ip, timeout_ms, size, ttl),
        None => PingResult { error: tr!("Hôte introuvable : {0}", host), ..Default::default() },
    }
}

/// MAC d'un hôte du sous-réseau local via SendARP ('' si absent).
pub fn arp_lookup(ip: Ipv4Addr) -> String {
    let mut mac = [0u8; 8];
    let mut len: u32 = 6;
    let r = unsafe { SendARP(ip_to_ulong(ip), 0, mac.as_mut_ptr() as *mut _, &mut len) };
    if r != 0 || len == 0 {
        return String::new();
    }
    mac[..len.min(8) as usize].iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join("-")
}

static OUI: OnceLock<HashMap<String, String>> = OnceLock::new();

/// Fabricant d'après le préfixe MAC (registre IEEE embarqué, aucune requête réseau).
pub fn mac_vendor(mac: &str) -> String {
    let h: String = mac.to_uppercase().chars().filter(|c| c.is_ascii_hexdigit()).collect();
    if h.len() < 6 {
        return String::new();
    }
    if u8::from_str_radix(&h[..2], 16).unwrap_or(0) & 0x02 != 0 {
        return tr!("Adresse privée (aléatoire)");
    }
    let map = OUI.get_or_init(|| {
        use std::io::Read;
        let mut txt = String::new();
        let mut gz = flate2::read::GzDecoder::new(&include_bytes!("../assets/oui.tsv.gz")[..]);
        if gz.read_to_string(&mut txt).is_err() {
            return HashMap::new();
        }
        txt.lines().filter_map(|l| l.split_once('\t')).map(|(k, v)| (k.to_string(), v.to_string())).collect()
    });
    map.get(&h[..6]).cloned().unwrap_or_default()
}

#[repr(C)]
struct SockAddrIn {
    family: u16,
    port: u16,
    addr: [u8; 4],
    zero: [u8; 8],
}

#[repr(C)]
struct SockAddrIn6 {
    family: u16,
    port: u16,
    flowinfo: u32,
    addr: [u8; 16],
    scope_id: u32,
}

/// Recherche DNS inverse (chaîne vide si aucune entrée).
pub fn reverse_dns(ip: &str) -> String {
    use windows_sys::Win32::Networking::WinSock::{GetNameInfoW, NI_NAMEREQD, SOCKADDR};
    wsa_init();
    let addr: IpAddr = match ip.trim().parse() {
        Ok(a) => a,
        Err(_) => return String::new(),
    };
    let mut host = [0u16; 1025];
    let r = unsafe {
        match addr {
            IpAddr::V4(v4) => {
                let sa = SockAddrIn { family: 2, port: 0, addr: v4.octets(), zero: [0; 8] };
                GetNameInfoW(&sa as *const _ as *const SOCKADDR, std::mem::size_of::<SockAddrIn>() as i32,
                             host.as_mut_ptr(), host.len() as u32, std::ptr::null_mut(), 0, NI_NAMEREQD as i32)
            }
            IpAddr::V6(v6) => {
                let sa = SockAddrIn6 { family: 23, port: 0, flowinfo: 0, addr: v6.octets(), scope_id: 0 };
                GetNameInfoW(&sa as *const _ as *const SOCKADDR, std::mem::size_of::<SockAddrIn6>() as i32,
                             host.as_mut_ptr(), host.len() as u32, std::ptr::null_mut(), 0, NI_NAMEREQD as i32)
            }
        }
    };
    if r != 0 {
        return String::new();
    }
    let end = host.iter().position(|&c| c == 0).unwrap_or(host.len());
    String::from_utf16_lossy(&host[..end])
}

// --------------------------------------------------------------------------- //
//  Scan de sous-réseau
// --------------------------------------------------------------------------- //
#[derive(Clone, Debug)]
pub struct HostResult {
    pub ip: Ipv4Addr,
    pub rtt: Option<u32>,
    pub mac: String,
    pub hostname: String,
    pub via: String, // ICMP, ARP, ICMP+ARP
}

/// Lance `work(i)` pour i in 0..total sur `workers` threads ; s'arrête dès que `stop` passe à vrai.
fn pool(total: usize, workers: usize, stop: &Arc<AtomicBool>, work: impl Fn(usize) + Send + Sync) {
    let next = AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..workers.clamp(1, total.max(1)) {
            s.spawn(|| loop {
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                let i = next.fetch_add(1, Ordering::Relaxed);
                if i >= total {
                    break;
                }
                work(i);
            });
        }
    });
}

pub fn scan_hosts(
    network: &str,
    on_result: impl Fn(HostResult) + Send + Sync,
    on_progress: impl Fn(usize, usize) + Send + Sync,
    stop: Arc<AtomicBool>,
    resolve_names: bool,
    use_arp: bool,
) -> Result<(), String> {
    let net = Net::parse(network).ok_or_else(|| tr!("Plage réseau invalide (format attendu : 192.168.1.0/24)"))?;
    if net.num_addresses() > 4096 {
        return Err(tr!("Plage trop grande (max /20, soit 4096 adresses)"));
    }
    let hosts = net.hosts();
    let total = hosts.len();
    let done = AtomicUsize::new(0);
    pool(total, 256, &stop, |i| {
        let ip = hosts[i];
        let p = ping_ip(ip, 600, 32, 128);
        let mac = if use_arp && !stop.load(Ordering::Relaxed) { arp_lookup(ip) } else { String::new() };
        if p.ok || !mac.is_empty() {
            let via: Vec<&str> = [("ICMP", p.ok), ("ARP", !mac.is_empty())].iter().filter(|x| x.1).map(|x| x.0).collect();
            let hostname = if resolve_names && !stop.load(Ordering::Relaxed) { reverse_dns(&ip.to_string()) } else { String::new() };
            on_result(HostResult { ip, rtt: if p.ok { p.rtt } else { None }, mac, hostname, via: via.join("+") });
        }
        let d = done.fetch_add(1, Ordering::Relaxed) + 1;
        on_progress(d, total);
    });
    Ok(())
}

// --------------------------------------------------------------------------- //
//  Ports TCP
// --------------------------------------------------------------------------- //
pub fn common_ports() -> BTreeMap<u16, String> {
    let mut m: BTreeMap<u16, String> = [
        (20, "FTP-data"), (21, "FTP"), (22, "SSH"), (23, "Telnet"), (25, "SMTP"), (53, "DNS"), (80, "HTTP"),
        (88, "Kerberos"), (110, "POP3"), (123, "NTP"), (135, "RPC"), (139, "NetBIOS"), (143, "IMAP"), (161, "SNMP"),
        (389, "LDAP"), (443, "HTTPS"), (445, "SMB"), (502, "Modbus"), (554, "RTSP"), (587, "SMTP-sub"), (636, "LDAPS"),
        (993, "IMAPS"), (995, "POP3S"), (1433, "MSSQL"), (1883, "MQTT"), (3306, "MySQL"), (3389, "RDP"),
        (5432, "PostgreSQL"), (5900, "VNC"), (5985, "WinRM"), (8080, "HTTP-alt"), (8443, "HTTPS-alt"),
    ]
    .iter()
    .map(|(p, n)| (*p, n.to_string()))
    .collect();
    m.insert(9100, tr!("Imprimante"));
    m
}

pub fn parse_ports(spec: &str) -> Result<Vec<u16>, String> {
    let mut ports: HashSet<u16> = HashSet::new();
    let bad = || tr!("Liste de ports invalide");
    for part in spec.replace(' ', "").split(',') {
        if part.is_empty() {
            continue;
        }
        if let Some((a, b)) = part.split_once('-') {
            let (mut a, mut b): (i64, i64) = (a.parse().map_err(|_| bad())?, b.parse().map_err(|_| bad())?);
            if a > b {
                std::mem::swap(&mut a, &mut b);
            }
            for p in a.max(1)..=b.min(65535) {
                ports.insert(p as u16);
            }
        } else {
            let p: i64 = part.parse().map_err(|_| bad())?;
            if (1..=65535).contains(&p) {
                ports.insert(p as u16);
            }
        }
    }
    if ports.is_empty() {
        return Err(tr!("Aucun port valide"));
    }
    let mut v: Vec<u16> = ports.into_iter().collect();
    v.sort_unstable();
    Ok(v)
}

pub fn check_port(ip: Ipv4Addr, port: u16, timeout: Duration) -> bool {
    TcpStream::connect_timeout(&SocketAddr::new(IpAddr::V4(ip), port), timeout).is_ok()
}

pub fn scan_ports(
    host: &str,
    ports: &[u16],
    on_open: impl Fn(u16) + Send + Sync,
    on_progress: impl Fn(usize, usize) + Send + Sync,
    stop: Arc<AtomicBool>,
) -> Result<(), String> {
    let ip = resolve_v4(host).ok_or_else(|| tr!("Hôte introuvable : {0}", host))?;
    let total = ports.len();
    let done = AtomicUsize::new(0);
    pool(total, 200, &stop, |i| {
        if check_port(ip, ports[i], Duration::from_millis(800)) {
            on_open(ports[i]);
        }
        on_progress(done.fetch_add(1, Ordering::Relaxed) + 1, total);
    });
    Ok(())
}

// --------------------------------------------------------------------------- //
//  Calculs
// --------------------------------------------------------------------------- //
fn group_spaces(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(' ');
        }
        out.push(c);
    }
    out
}

pub fn subnet_info(text: &str, mask: Option<&str>) -> Result<Vec<(String, String)>, String> {
    let mut t = text.trim().to_string();
    if let Some(m) = mask.filter(|m| !m.trim().is_empty()) {
        if !t.contains('/') {
            t = format!("{t}/{}", m.trim().trim_start_matches('/'));
        }
    }
    if !t.contains('/') {
        t.push_str("/24");
    }
    let (ip_s, m) = t.split_once('/').unwrap();
    let ip = ipv4::parse_ip(ip_s).ok_or_else(|| "ip".to_string())?;
    let prefix = ipv4::parse_mask(m)?;
    let net = Net::new(ip, prefix);
    let total = net.num_addresses();
    let small = prefix >= 31;
    let hosts = if small { total } else { total - 2 };
    let first = if small { net.network() } else { Ipv4Addr::from(net.addr + 1) };
    let last = if small { net.broadcast() } else { Ipv4Addr::from(u32::from(net.broadcast()) - 1) };
    let o = ip.octets();
    let cls = match o[0] {
        0..=127 => "A".to_string(),
        128..=191 => "B".to_string(),
        192..=223 => "C".to_string(),
        224..=239 => tr!("D (multicast)"),
        _ => "E".to_string(),
    };
    let kind = if ip.is_loopback() {
        tr!("Loopback")
    } else if ip.is_link_local() {
        tr!("Link-local (APIPA)")
    } else if ip.is_private() || (o[0] == 100 && (64..128).contains(&o[1])) {
        tr!("Privée")
    } else if ip.is_multicast() {
        tr!("Multicast")
    } else {
        tr!("Publique")
    };
    Ok(vec![
        (tr!("Adresse"), ip.to_string()),
        (tr!("Masque"), format!("{}  (/{prefix})", ipv4::prefix_to_mask(prefix))),
        (tr!("Masque inverse"), Ipv4Addr::from(!net.mask()).to_string()),
        (tr!("Réseau"), net.network().to_string()),
        (tr!("Broadcast"), net.broadcast().to_string()),
        (tr!("Première IP"), first.to_string()),
        (tr!("Dernière IP"), last.to_string()),
        (tr!("Hôtes utilisables"), group_spaces(hosts)),
        (tr!("Classe / type"), format!("{cls} — {kind}")),
        (tr!("Binaire"), o.iter().map(|b| format!("{b:08b}")).collect::<Vec<_>>().join(".")),
    ])
}

/// IP publique (curl.exe livré avec Windows 10+, sinon PowerShell).
pub fn public_ip() -> Result<String, String> {
    for url in ["https://api.ipify.org", "https://ifconfig.me/ip", "https://icanhazip.com"] {
        let (code, out) = crate::exec::run_args(&["curl.exe", "-s", "--max-time", "5", url], 8);
        let o = out.trim();
        if code == 0 && o.parse::<IpAddr>().is_ok() {
            return Ok(o.to_string());
        }
        let (code, out) = crate::exec::run_ps(
            &format!("(Invoke-WebRequest -UseBasicParsing -TimeoutSec 5 -Uri '{url}').Content"),
            10,
        );
        let o = out.trim();
        if code == 0 && o.parse::<IpAddr>().is_ok() {
            return Ok(o.to_string());
        }
    }
    Err(tr!("Impossible de joindre un service d'IP publique"))
}

pub fn resolve(name: &str) -> Result<Vec<String>, String> {
    let addrs = (name.trim(), 0).to_socket_addrs().map_err(|e| e.to_string())?;
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for a in addrs {
        let ip = a.ip();
        if seen.insert(ip) {
            out.push(format!("{}{ip}", if ip.is_ipv6() { "IPv6  " } else { "IPv4  " }));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ping_loopback() {
        let r = ping("127.0.0.1", 1000, 32, 128);
        assert!(r.ok, "{r:?}");
        assert_eq!(r.reply_from, "127.0.0.1");
        assert!(r.rtt.is_some());
        let dns = resolve("localhost").unwrap();
        assert!(!dns.is_empty());
    }

    #[test]
    fn ports() {
        assert_eq!(parse_ports("80, 22,443").unwrap(), vec![22, 80, 443]);
        assert_eq!(parse_ports("10-8").unwrap(), vec![8, 9, 10]);
        assert_eq!(parse_ports("1-65535").unwrap().len(), 65535);
        assert!(parse_ports("0").is_err());
        assert!(parse_ports("abc").is_err());
    }

    #[test]
    fn subnet() {
        let rows = subnet_info("192.168.10.37/26", None).unwrap();
        let get = |k: &str| rows.iter().find(|r| r.0 == k).unwrap().1.clone();
        assert_eq!(get("Réseau"), "192.168.10.0");
        assert_eq!(get("Broadcast"), "192.168.10.63");
        assert_eq!(get("Hôtes utilisables"), "62");
        assert_eq!(get("Première IP"), "192.168.10.1");
        let rows = subnet_info("10.0.0.1", Some("255.0.0.0")).unwrap();
        assert_eq!(rows[7].1, "16 777 214");
        assert!(subnet_info("10.0.0.300/8", None).is_err());
    }

    #[test]
    fn vendors() {
        assert_eq!(mac_vendor("02-00-00-00-00-01"), "Adresse privée (aléatoire)");
        assert_eq!(mac_vendor("00"), "");
        assert!(!mac_vendor("00-50-56-12-34-56").is_empty()); // VMware
    }

    #[test]
    fn loopback_ping() {
        let r = ping("127.0.0.1", 1000, 32, 128);
        assert!(r.ok, "{}", r.error);
    }
}
