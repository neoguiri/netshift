//! Capture de paquets IPv4 légère (socket brut Windows), décodage, filtres, export pcap, lancement de Wireshark.

use std::collections::HashMap;
use std::net::{Ipv4Addr, Ipv6Addr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use crate::ipv4::Net;
use crate::tr;

pub const LINKTYPE_RAW: u32 = 101;

fn proto_name(n: u8) -> String {
    match n {
        1 => "ICMP".into(),
        2 => "IGMP".into(),
        6 => "TCP".into(),
        17 => "UDP".into(),
        47 => "GRE".into(),
        50 => "ESP".into(),
        58 => "ICMPv6".into(),
        89 => "OSPF".into(),
        132 => "SCTP".into(),
        _ => format!("IP/{n}"),
    }
}

const TCP_FLAGS: [(u8, &str); 6] = [(0x01, "FIN"), (0x02, "SYN"), (0x04, "RST"), (0x08, "PSH"), (0x10, "ACK"), (0x20, "URG")];

fn icmp_type(t: u8) -> String {
    match t {
        0 => "Echo reply".into(),
        3 => "Destination unreachable".into(),
        5 => "Redirect".into(),
        8 => "Echo request".into(),
        11 => "Time exceeded".into(),
        _ => format!("type {t}"),
    }
}

fn well_known(port: u16) -> Option<&'static str> {
    Some(match port {
        20 => "FTP-data",
        21 => "FTP",
        22 => "SSH",
        23 => "Telnet",
        25 => "SMTP",
        53 => "DNS",
        67 | 68 => "DHCP",
        69 => "TFTP",
        80 | 8080 => "HTTP",
        123 => "NTP",
        137 => "NetBIOS-NS",
        138 => "NetBIOS-DGM",
        139 => "NetBIOS",
        161 => "SNMP",
        162 => "SNMP-trap",
        389 => "LDAP",
        443 => "TLS",
        445 => "SMB",
        502 => "Modbus",
        514 => "Syslog",
        1900 => "SSDP",
        3389 => "RDP",
        5353 => "mDNS",
        5355 => "LLMNR",
        _ => return None,
    })
}

fn dns_type(t: u16) -> String {
    match t {
        1 => "A".into(),
        2 => "NS".into(),
        5 => "CNAME".into(),
        6 => "SOA".into(),
        12 => "PTR".into(),
        15 => "MX".into(),
        16 => "TXT".into(),
        28 => "AAAA".into(),
        33 => "SRV".into(),
        65 => "HTTPS".into(),
        _ => t.to_string(),
    }
}

fn be16(b: &[u8], o: usize) -> u16 {
    u16::from_be_bytes([b[o], b[o + 1]])
}
fn be32(b: &[u8], o: usize) -> u32 {
    u32::from_be_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

fn now_ts() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

// --------------------------------------------------------------------------- //
//  Décodage
// --------------------------------------------------------------------------- //
#[derive(Clone, Debug, Default)]
pub struct Packet {
    pub no: u64,
    pub ts: f64,      // horodatage absolu (epoch)
    pub raw: Vec<u8>, // datagramme IP complet
    pub src: String,
    pub dst: String,
    pub proto: String,     // TCP, UDP, ICMP, DNS, TLS…
    pub transport: String, // TCP / UDP / ICMP / autre
    pub sport: Option<u16>,
    pub dport: Option<u16>,
    pub ttl: u8,
    pub length: usize,
    pub info: String,
    pub flags: Vec<&'static str>,
    pub details: Vec<(String, String)>,
    pub exportable: bool, // false : trame non IPv4 (ARP, IPv6…) issue d'un fichier ouvert
}

fn app_proto(sport: u16, dport: u16, transport: &str) -> String {
    for p in [sport.min(dport), sport.max(dport)] {
        if let Some(n) = well_known(p) {
            return n.into();
        }
    }
    transport.into()
}

pub fn decode(raw: Vec<u8>, no: u64, ts: Option<f64>) -> Packet {
    let mut p = Packet { no, ts: ts.unwrap_or_else(now_ts), length: raw.len(), exportable: true, ..Default::default() };
    if raw.len() < 20 || raw[0] >> 4 != 4 {
        p.proto = "?".into();
        p.transport = "?".into();
        p.info = tr!("Paquet non IPv4");
        p.raw = raw;
        return p;
    }
    let ihl = ((raw[0] & 0x0F) as usize * 4).max(20).min(raw.len());
    let total_len = be16(&raw, 2) as usize;
    let ident = be16(&raw, 4);
    let frag = be16(&raw, 6);
    let ttl = raw[8];
    let proto_num = raw[9];
    p.src = Ipv4Addr::new(raw[12], raw[13], raw[14], raw[15]).to_string();
    p.dst = Ipv4Addr::new(raw[16], raw[17], raw[18], raw[19]).to_string();
    p.ttl = ttl;
    p.length = if total_len > 0 { total_len } else { raw.len() };
    p.transport = proto_name(proto_num);
    p.proto = p.transport.clone();
    p.details = vec![
        ("IPv4".into(), format!("{} → {}", p.src, p.dst)),
        ("Longueur totale".into(), p.length.to_string()),
        ("TTL".into(), ttl.to_string()),
        ("Identification".into(), format!("0x{ident:04x}")),
        ("Fragment".into(), format!("DF={} MF={} offset={}", (frag >> 14) & 1, (frag >> 13) & 1, frag & 0x1FFF)),
        ("Protocole".into(), format!("{} ({proto_num})", p.transport)),
    ];
    if frag & 0x1FFF != 0 {
        p.info = format!("Fragment IP (offset {})", (frag & 0x1FFF) as u32 * 8);
        p.raw = raw;
        return p;
    }
    let payload = &raw[ihl..];
    if proto_num == 6 && payload.len() >= 20 {
        let (sport, dport) = (be16(payload, 0), be16(payload, 2));
        let (seq, ack) = (be32(payload, 4), be32(payload, 8));
        let off_flags = be16(payload, 12);
        let win = be16(payload, 14);
        let hlen = ((off_flags >> 12) as usize * 4).min(payload.len());
        let fl = (off_flags & 0x3F) as u8;
        p.sport = Some(sport);
        p.dport = Some(dport);
        p.flags = TCP_FLAGS.iter().filter(|(b, _)| fl & b != 0).map(|(_, n)| *n).collect();
        let data_len = payload.len().saturating_sub(hlen);
        p.proto = app_proto(sport, dport, "TCP");
        let fl_s = if p.flags.is_empty() { "—".to_string() } else { p.flags.join(", ") };
        p.info = format!("{sport} → {dport} [{fl_s}] seq={seq} ack={ack} win={win} len={data_len}");
        if p.proto == "TLS" && data_len > 0 && payload[hlen] == 0x16 {
            p.info += "  (TLS handshake)";
        } else if p.proto == "HTTP" && data_len > 0 {
            let chunk = &payload[hlen..(hlen + 80).min(payload.len())];
            let first = match chunk.windows(2).position(|w| w == b"\r\n") {
                Some(e) => &chunk[..e],
                None => chunk,
            };
            if first.len() >= 4
                && [&b"GET "[..], b"POST", b"HTTP", b"PUT ", b"HEAD", b"DELE", b"OPTI"].contains(&&first[..4])
            {
                p.info = first.iter().map(|&b| b as char).collect(); // latin-1
            }
        }
        p.details.extend([
            ("TCP".into(), format!("{sport} → {dport}")),
            ("Flags".into(), if p.flags.is_empty() { "—".into() } else { p.flags.join(" ") }),
            (tr!("Séquence / ACK"), format!("{seq} / {ack}")),
            (tr!("Fenêtre"), win.to_string()),
            (tr!("Données"), tr!("{0} octets", data_len)),
        ]);
    } else if proto_num == 17 && payload.len() >= 8 {
        let (sport, dport, ulen) = (be16(payload, 0), be16(payload, 2), be16(payload, 4));
        p.sport = Some(sport);
        p.dport = Some(dport);
        p.proto = app_proto(sport, dport, "UDP");
        p.info = format!("{sport} → {dport} len={}", (ulen as i32 - 8).max(0));
        if ["DNS", "mDNS", "LLMNR"].contains(&p.proto.as_str()) {
            let s = dns_summary(&payload[8..]);
            if !s.is_empty() {
                p.info = s;
            }
        }
        p.details.extend([("UDP".into(), format!("{sport} → {dport}")), ("Longueur UDP".into(), ulen.to_string())]);
    } else if proto_num == 1 && payload.len() >= 4 {
        let (t, code) = (payload[0], payload[1]);
        let name = icmp_type(t);
        p.info = name.clone() + &if code != 0 { format!(" (code {code})") } else { String::new() };
        if (t == 0 || t == 8) && payload.len() >= 8 {
            p.info += &format!(" id=0x{:04x} seq={} ttl={ttl}", be16(payload, 4), be16(payload, 6));
        }
        p.details.push(("ICMP".into(), format!("type {t}, code {code} — {name}")));
    } else {
        p.info = format!("{} {} octets", p.transport, payload.len());
    }
    p.raw = raw;
    p
}

fn dns_name(data: &[u8], mut off: usize, depth: u32) -> (String, usize) {
    let mut labels: Vec<String> = Vec::new();
    while off < data.len() && depth < 10 {
        let n = data[off] as usize;
        if n == 0 {
            return (labels.join("."), off + 1);
        }
        if n & 0xC0 == 0xC0 {
            if off + 1 >= data.len() {
                break;
            }
            let ptr = ((n & 0x3F) << 8) | data[off + 1] as usize;
            let (name, _) = dns_name(data, ptr, depth + 1);
            labels.push(name);
            return (labels.join("."), off + 2);
        }
        let end = (off + 1 + n).min(data.len());
        labels.push(data[off + 1..end].iter().map(|&b| if b.is_ascii() { b as char } else { '\u{FFFD}' }).collect());
        off += 1 + n;
    }
    (labels.join("."), off)
}

fn dns_summary(data: &[u8]) -> String {
    if data.len() < 12 {
        return String::new();
    }
    let (tid, flags, qd, an) = (be16(data, 0), be16(data, 2), be16(data, 4), be16(data, 6));
    if qd == 0 {
        return String::new();
    }
    let (name, off) = dns_name(data, 12, 0);
    let qtype = if off + 2 <= data.len() { be16(data, off) } else { 0 };
    let kind = if flags & 0x8000 != 0 { tr!("Réponse") } else { tr!("Requête") };
    let rcode = flags & 0x000F;
    let tail = if flags & 0x8000 != 0 && rcode == 0 {
        tr!(" ({0} réponse(s))", an)
    } else if rcode == 3 {
        " NXDOMAIN".into()
    } else {
        String::new()
    };
    tr!("{0} DNS 0x{1:04x} {2} {3}{4}", kind, tid, dns_type(qtype), name, tail)
}

fn ethertype_name(t: u16) -> String {
    match t {
        0x0800 => "IPv4".into(),
        0x0806 => "ARP".into(),
        0x86DD => "IPv6".into(),
        0x8100 => "VLAN".into(),
        0x88CC => "LLDP".into(),
        0x8899 => "Realtek".into(),
        0x88E1 => "HomePlug".into(),
        0x8863 | 0x8864 => "PPPoE".into(),
        0x88F7 => "PTP".into(),
        0x8892 => "PROFINET".into(),
        _ => format!("0x{t:04x}"),
    }
}

fn ipv6_next(n: u8) -> String {
    match n {
        6 => "TCP".into(),
        17 => "UDP".into(),
        58 => "ICMPv6".into(),
        0 => "Hop-by-hop".into(),
        43 => "Routing".into(),
        44 => "Fragment".into(),
        _ => format!("IPv6/{n}"),
    }
}

fn mac(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect::<Vec<_>>().join(":")
}

/// Décode une trame lue dans un fichier (Ethernet, IP brut, Linux SLL).
pub fn decode_frame(frame: &[u8], linktype: u32, no: u64, ts: Option<f64>) -> Packet {
    let ts = ts.unwrap_or_else(now_ts);
    let mut vlan: Option<u16> = None;
    let (payload, ethertype): (&[u8], u16) = if [LINKTYPE_RAW, 12, 14, 228].contains(&linktype) {
        (frame, if !frame.is_empty() && frame[0] >> 4 == 4 { 0x0800 } else { 0x86DD })
    } else if linktype == 113 && frame.len() >= 16 {
        (&frame[16..], be16(frame, 14))
    } else if linktype == 1 && frame.len() >= 14 {
        let mut et = be16(frame, 12);
        let mut off = 14;
        while (et == 0x8100 || et == 0x88A8) && frame.len() >= off + 4 {
            vlan = Some(be16(frame, off) & 0x0FFF);
            et = be16(frame, off + 2);
            off += 4;
        }
        (&frame[off..], et)
    } else {
        return Packet {
            no,
            ts,
            raw: frame.to_vec(),
            length: frame.len(),
            proto: "?".into(),
            transport: "?".into(),
            info: tr!("Type de lien {0} non pris en charge", linktype),
            exportable: false,
            ..Default::default()
        };
    };

    let mut p = if ethertype == 0x0800 {
        decode(payload.to_vec(), no, Some(ts))
    } else if ethertype == 0x0806 && payload.len() >= 28 {
        let op = be16(payload, 6);
        let (sha, spa, tha, tpa) = (&payload[8..14], &payload[14..18], &payload[18..24], &payload[24..28]);
        let src = Ipv4Addr::new(spa[0], spa[1], spa[2], spa[3]).to_string();
        let dst = Ipv4Addr::new(tpa[0], tpa[1], tpa[2], tpa[3]).to_string();
        let info = match op {
            1 => tr!("Qui a {0} ? Répondre à {1}", &dst, &src),
            2 => tr!("{0} est à {1}", &src, mac(sha)),
            _ => tr!("ARP opération {0}", op),
        };
        let kind = match op {
            1 => tr!("requête"),
            2 => tr!("réponse"),
            _ => op.to_string(),
        };
        Packet {
            no,
            ts,
            raw: payload.to_vec(),
            details: vec![
                ("ARP".into(), kind),
                (tr!("Émetteur"), format!("{src} ({})", mac(sha))),
                (tr!("Cible"), format!("{dst} ({})", mac(tha))),
            ],
            src,
            dst,
            proto: "ARP".into(),
            transport: "ARP".into(),
            length: frame.len(),
            info,
            exportable: false,
            ..Default::default()
        }
    } else if ethertype == 0x86DD && payload.len() >= 40 {
        let (nxt, hop) = (payload[6], payload[7]);
        let mut a = [0u8; 16];
        a.copy_from_slice(&payload[8..24]);
        let src = Ipv6Addr::from(a).to_string();
        a.copy_from_slice(&payload[24..40]);
        let dst = Ipv6Addr::from(a).to_string();
        let tname = ipv6_next(nxt);
        let mut p = Packet {
            no,
            ts,
            raw: payload.to_vec(),
            src: src.clone(),
            dst: dst.clone(),
            proto: tname.clone(),
            transport: tname.clone(),
            ttl: hop,
            length: frame.len(),
            exportable: false,
            ..Default::default()
        };
        let body = &payload[40..];
        if (nxt == 6 || nxt == 17) && body.len() >= 4 {
            let (sp, dp) = (be16(body, 0), be16(body, 2));
            p.sport = Some(sp);
            p.dport = Some(dp);
            p.proto = app_proto(sp, dp, &tname);
            if nxt == 6 && body.len() >= 14 {
                p.flags = TCP_FLAGS.iter().filter(|(b, _)| body[13] & b != 0).map(|(_, n)| *n).collect();
            }
            p.info = format!("{sp} → {dp}") + &if p.flags.is_empty() { String::new() } else { format!(" [{}]", p.flags.join(", ")) };
        } else {
            p.info = format!("IPv6 {tname}");
        }
        p.details = vec![
            ("IPv6".into(), format!("{src} → {dst}")),
            ("Hop limit".into(), hop.to_string()),
            (tr!("En-tête suivant"), tname),
        ];
        p
    } else {
        let name = ethertype_name(ethertype);
        let (src, dst) = if linktype == 1 { (mac(&frame[6..12]), mac(&frame[0..6])) } else { (String::new(), String::new()) };
        Packet {
            no,
            ts,
            raw: payload.to_vec(),
            src,
            dst,
            proto: name.clone(),
            transport: name.clone(),
            length: frame.len(),
            info: format!("Trame {name}"),
            exportable: false,
            ..Default::default()
        }
    };
    if linktype == 1 && frame.len() >= 12 {
        p.details.insert(0, ("Ethernet".into(), format!("{} → {}", mac(&frame[6..12]), mac(&frame[0..6]))));
    }
    if let Some(v) = vlan {
        p.details.insert(1.min(p.details.len()), ("VLAN".into(), v.to_string()));
        p.info = format!("[VLAN {v}] {}", p.info);
    }
    p.length = frame.len();
    p
}

/// (horodatage, linktype, trame)
pub type Frame = (f64, u32, Vec<u8>);

fn u32_e(b: &[u8], o: usize, le: bool) -> u32 {
    let a = [b[o], b[o + 1], b[o + 2], b[o + 3]];
    if le {
        u32::from_le_bytes(a)
    } else {
        u32::from_be_bytes(a)
    }
}
fn u16_e(b: &[u8], o: usize, le: bool) -> u16 {
    if le {
        u16::from_le_bytes([b[o], b[o + 1]])
    } else {
        u16::from_be_bytes([b[o], b[o + 1]])
    }
}

/// Lit un fichier pcap (µs/ns, les deux boutismes) ou pcapng.
pub fn read_capture_file(path: &Path) -> Result<Vec<Frame>, String> {
    let data = std::fs::read(path).map_err(|e| e.to_string())?;
    parse_capture(&data)
}

pub fn parse_capture(data: &[u8]) -> Result<Vec<Frame>, String> {
    if data.len() < 24 {
        return Err("Fichier trop court".into());
    }
    if data[..4] == [0x0a, 0x0d, 0x0d, 0x0a] {
        return Ok(read_pcapng(data));
    }
    let (le, unit) = match &data[..4] {
        [0xd4, 0xc3, 0xb2, 0xa1] => (true, 1e-6),
        [0xa1, 0xb2, 0xc3, 0xd4] => (false, 1e-6),
        [0x4d, 0x3c, 0xb2, 0xa1] => (true, 1e-9),
        [0xa1, 0xb2, 0x3c, 0x4d] => (false, 1e-9),
        _ => return Err(tr!("Format non reconnu (pcap ou pcapng attendu)")),
    };
    let linktype = u32_e(data, 20, le) & 0x0FFF_FFFF;
    let mut off = 24;
    let mut out = Vec::new();
    while off + 16 <= data.len() {
        let sec = u32_e(data, off, le) as f64;
        let frac = u32_e(data, off + 4, le) as f64;
        let incl = u32_e(data, off + 8, le) as usize;
        let end = (off + 16 + incl).min(data.len());
        out.push((sec + frac * unit, linktype, data[off + 16..end].to_vec()));
        off += 16 + incl;
    }
    Ok(out)
}

fn read_pcapng(data: &[u8]) -> Vec<Frame> {
    let mut out = Vec::new();
    let mut ifaces: Vec<(u32, f64)> = Vec::new();
    let mut le = true;
    let mut off = 0;
    while off + 12 <= data.len() {
        let btype_le = u32_e(data, off, true);
        if btype_le == 0x0A0D0D0A {
            le = data[off + 8..off + 12] == [0x4d, 0x3c, 0x2b, 0x1a];
            ifaces.clear();
        }
        let btype = u32_e(data, off, le);
        let blen = u32_e(data, off + 4, le) as usize;
        if blen < 12 || off + blen > data.len() {
            break;
        }
        let body = &data[off + 8..off + blen - 4];
        if btype == 1 && body.len() >= 8 {
            let linktype = u16_e(body, 0, le) as u32;
            let mut res = 1e-6;
            let mut o = 8;
            while o + 4 <= body.len() {
                let (code, ln) = (u16_e(body, o, le), u16_e(body, o + 2, le) as usize);
                if code == 0 {
                    break;
                }
                if code == 9 && ln >= 1 && o + 4 < body.len() {
                    let v = body[o + 4];
                    res = if v & 0x80 != 0 { 2f64.powi(-((v & 0x7F) as i32)) } else { 10f64.powi(-(v as i32)) };
                }
                o += 4 + ((ln + 3) & !3);
            }
            ifaces.push((linktype, res));
        } else if btype == 6 && body.len() >= 20 {
            let iface = u32_e(body, 0, le) as usize;
            let (hi, lo) = (u32_e(body, 4, le) as u64, u32_e(body, 8, le) as u64);
            let cap_len = u32_e(body, 12, le) as usize;
            let (linktype, res) = ifaces.get(iface).copied().unwrap_or((1, 1e-6));
            let end = (20 + cap_len).min(body.len());
            out.push((((hi << 32) | lo) as f64 * res, linktype, body[20..end].to_vec()));
        } else if btype == 3 && body.len() >= 4 {
            let linktype = ifaces.first().map(|i| i.0).unwrap_or(1);
            out.push((0.0, linktype, body[4..].to_vec()));
        }
        off += blen;
    }
    out
}

pub fn hexdump(raw: &[u8]) -> String {
    raw.chunks(16)
        .enumerate()
        .map(|(i, chunk)| {
            let hx = chunk.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(" ");
            let asc: String = chunk.iter().map(|&b| if (32..127).contains(&b) { b as char } else { '.' }).collect();
            format!("{:04x}  {hx:<48} {asc}", i * 16)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

// --------------------------------------------------------------------------- //
//  Filtre d'affichage (syntaxe simple, inspirée de Wireshark/tcpdump)
// --------------------------------------------------------------------------- //
pub const FILTER_HELP: &str = "Termes combinés en ET ; « or » (ou « || ») sépare des alternatives.

  tcp  udp  icmp  igmp          protocole de transport
  dns  http  tls  ssh  arp …    protocole applicatif (colonne Proto)
  port 443   ou   443           port source ou destination
  host 10.0.0.1                 adresse source ou destination
  src 10.0.0.1   dst 10.0.0.1   sens précis
  net 10.0.0.0/8  ou  10.0.0.0/8   réseau
  syn  ack  fin  rst  psh       drapeau TCP présent
  not tcp   ou   !tcp           négation
  example.com                   texte libre cherché dans Info

Exemples :
  tcp port 443
  dns or icmp
  host 192.168.1.10 not port 22
  rst or unreachable            (erreurs de connexion)";

#[derive(Clone, Debug)]
enum Test {
    Transport(&'static str),
    Flag(&'static str),
    Port(i64),
    Src(Net),
    Dst(Net),
    Host(Net),
    Text(String),
    Not(Box<Test>),
}

impl Test {
    fn matches(&self, p: &Packet) -> bool {
        match self {
            Test::Transport(t) => p.transport == *t,
            Test::Flag(f) => p.flags.contains(f),
            Test::Port(n) => p.sport.map(|x| x as i64) == Some(*n) || p.dport.map(|x| x as i64) == Some(*n),
            Test::Src(n) => n.contains_str(&p.src),
            Test::Dst(n) => n.contains_str(&p.dst),
            Test::Host(n) => n.contains_str(&p.src) || n.contains_str(&p.dst),
            Test::Text(t) => *t == p.proto.to_lowercase() || p.info.to_lowercase().contains(t.as_str()),
            Test::Not(t) => !t.matches(p),
        }
    }
}

/// Filtre compilé : groupes (« or ») de termes (ET).
#[derive(Clone, Debug, Default)]
pub struct Filter {
    groups: Vec<Vec<Test>>,
}

impl Filter {
    pub fn matches(&self, p: &Packet) -> bool {
        self.groups.is_empty() || self.groups.iter().any(|g| g.iter().all(|t| t.matches(p)))
    }
}

fn parse_net(v: &str) -> Result<Net, String> {
    Net::parse(v).ok_or_else(|| tr!("Adresse ou réseau invalide : {0}", v))
}

fn keyword_test(kw: &str, value: &str) -> Result<Test, String> {
    if kw == "port" {
        return value.parse::<i64>().map(Test::Port).map_err(|_| tr!("Port invalide : {0}", value));
    }
    let net = parse_net(value)?;
    Ok(match kw {
        "src" => Test::Src(net),
        "dst" => Test::Dst(net),
        _ => Test::Host(net),
    })
}

fn single_test(t: &str) -> Test {
    match t {
        "tcp" => return Test::Transport("TCP"),
        "udp" => return Test::Transport("UDP"),
        "icmp" => return Test::Transport("ICMP"),
        "igmp" => return Test::Transport("IGMP"),
        "syn" => return Test::Flag("SYN"),
        "ack" => return Test::Flag("ACK"),
        "fin" => return Test::Flag("FIN"),
        "rst" => return Test::Flag("RST"),
        "psh" => return Test::Flag("PSH"),
        _ => {}
    }
    if !t.is_empty() && t.chars().all(|c| c.is_ascii_digit()) {
        return Test::Port(t.parse().unwrap_or(-1));
    }
    if let Ok(net) = parse_net(t) {
        return Test::Host(net);
    }
    Test::Text(t.to_string())
}

fn compile_and(tokens: &[&str]) -> Result<Vec<Test>, String> {
    let mut tests = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        let mut neg = false;
        let mut t = tokens[i].to_lowercase();
        if t == "not" || t == "!" {
            neg = true;
            i += 1;
            if i >= tokens.len() {
                return Err(tr!("« not » doit être suivi d'un terme"));
            }
            t = tokens[i].to_lowercase();
        } else if t.starts_with('!') && t.len() > 1 {
            neg = true;
            t = t[1..].to_string();
        }
        if t == "and" || t == "&&" {
            i += 1;
            continue;
        }
        let test = if ["port", "host", "src", "dst", "net"].contains(&t.as_str()) {
            if i + 1 >= tokens.len() {
                return Err(tr!("« {0} » attend une valeur", &t));
            }
            let r = keyword_test(&t, tokens[i + 1])?;
            i += 2;
            r
        } else {
            i += 1;
            single_test(&t)
        };
        tests.push(if neg { Test::Not(Box::new(test)) } else { test });
    }
    Ok(tests)
}

/// Filtre d'affichage : termes en ET, groupes séparés par « or ». Syntaxe : voir FILTER_HELP.
pub fn compile_filter(expr: &str) -> Result<Filter, String> {
    let mut groups: Vec<Vec<&str>> = vec![vec![]];
    for tok in expr.split_whitespace() {
        if tok.eq_ignore_ascii_case("or") || tok == "||" {
            groups.push(vec![]);
        } else {
            groups.last_mut().unwrap().push(tok);
        }
    }
    if groups.len() > 1 && groups.iter().any(|g| g.is_empty()) {
        return Err(tr!("« or » doit relier deux conditions"));
    }
    let compiled: Vec<Vec<Test>> = groups.iter().map(|g| compile_and(g)).collect::<Result<_, _>>()?;
    Ok(Filter { groups: compiled.into_iter().filter(|g| !g.is_empty()).collect() })
}

// --------------------------------------------------------------------------- //
//  Export pcap (LINKTYPE_RAW : datagrammes IP sans en-tête Ethernet)
// --------------------------------------------------------------------------- //
pub fn pcap_bytes<'a>(packets: impl IntoIterator<Item = &'a Packet>) -> (Vec<u8>, usize) {
    let mut out = Vec::new();
    out.extend_from_slice(&0xA1B2C3D4u32.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&4u16.to_le_bytes());
    out.extend_from_slice(&0i32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&65535u32.to_le_bytes());
    out.extend_from_slice(&LINKTYPE_RAW.to_le_bytes());
    let mut n = 0;
    for p in packets {
        if !p.exportable {
            continue;
        }
        let sec = p.ts.trunc();
        let usec = (((p.ts - sec) * 1_000_000.0).round() as u64 % 1_000_000) as u32;
        out.extend_from_slice(&(sec as u32).to_le_bytes());
        out.extend_from_slice(&usec.to_le_bytes());
        out.extend_from_slice(&(p.raw.len() as u32).to_le_bytes());
        out.extend_from_slice(&(p.raw.len() as u32).to_le_bytes());
        out.extend_from_slice(&p.raw);
        n += 1;
    }
    (out, n)
}

/// Écrit les datagrammes IPv4 (les trames ARP/IPv6 ouvertes depuis un fichier sont ignorées).
pub fn write_pcap<'a>(path: &Path, packets: impl IntoIterator<Item = &'a Packet>) -> std::io::Result<usize> {
    let (bytes, n) = pcap_bytes(packets);
    std::fs::write(path, bytes)?;
    Ok(n)
}

// --------------------------------------------------------------------------- //
//  Statistiques
// --------------------------------------------------------------------------- //
pub struct Stats {
    pub packets: usize,
    pub bytes: usize,
    pub conversations: Vec<((String, String), usize, usize)>,
    pub hosts: Vec<(String, usize, usize)>,
    pub protocols: Vec<(String, usize, usize)>,
}

/// Conversations (paire d'adresses), machines et protocoles, triés par octets décroissants.
pub fn statistics<'a>(packets: impl IntoIterator<Item = &'a Packet>) -> Stats {
    let mut conv: HashMap<(String, String), (usize, usize)> = HashMap::new();
    let mut hosts: HashMap<String, (usize, usize)> = HashMap::new();
    let mut protos: HashMap<String, (usize, usize)> = HashMap::new();
    let (mut tp, mut tb) = (0, 0);
    for p in packets {
        tp += 1;
        tb += p.length;
        if !p.src.is_empty() && !p.dst.is_empty() {
            let key = if p.src <= p.dst { (p.src.clone(), p.dst.clone()) } else { (p.dst.clone(), p.src.clone()) };
            let c = conv.entry(key).or_default();
            c.0 += 1;
            c.1 += p.length;
            for h in [&p.src, &p.dst] {
                let e = hosts.entry(h.clone()).or_default();
                e.0 += 1;
                e.1 += p.length;
            }
        }
        let name = if p.proto.is_empty() { "?".to_string() } else { p.proto.clone() };
        let e = protos.entry(name).or_default();
        e.0 += 1;
        e.1 += p.length;
    }
    fn top<K>(m: HashMap<K, (usize, usize)>) -> Vec<(K, usize, usize)> {
        let mut v: Vec<_> = m.into_iter().map(|(k, (n, b))| (k, n, b)).collect();
        v.sort_by_key(|a| std::cmp::Reverse(a.2));
        v
    }
    Stats { packets: tp, bytes: tb, conversations: top(conv), hosts: top(hosts), protocols: top(protos) }
}

pub fn human_bytes(n: f64) -> String {
    let mut n = n;
    for unit in ["o", "ko", "Mo", "Go"] {
        if n < 1000.0 || unit == "Go" {
            return if unit == "o" { format!("{n:.0} {unit}") } else { format!("{n:.1} {unit}") };
        }
        n /= 1000.0;
    }
    format!("{n:.1} Go")
}

// --------------------------------------------------------------------------- //
//  Capture (socket brut SIO_RCVALL — nécessite les droits administrateur)
// --------------------------------------------------------------------------- //
pub struct RawCapture {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    pub error: Arc<Mutex<String>>,
}

#[repr(C)]
struct SockAddrIn {
    family: u16,
    port: u16,
    addr: [u8; 4],
    zero: [u8; 8],
}

impl RawCapture {
    /// Reçoit tous les datagrammes IPv4 vus par l'interface dont l'adresse est `local_ip`.
    pub fn start(local_ip: Ipv4Addr, on_packet: impl Fn(Vec<u8>, f64) + Send + 'static) -> Result<RawCapture, String> {
        use windows_sys::Win32::Networking::WinSock::*;
        crate::nettools::wsa_init();
        let last_err = || unsafe { std::io::Error::from_raw_os_error(WSAGetLastError()).to_string() };
        let s = unsafe { socket(AF_INET as i32, SOCK_RAW, IPPROTO_IP) };
        if s == INVALID_SOCKET {
            return Err(last_err());
        }
        let fail = |s: SOCKET| {
            let e = last_err();
            unsafe { closesocket(s) };
            Err(e)
        };
        unsafe {
            let sa = SockAddrIn { family: AF_INET, port: 0, addr: local_ip.octets(), zero: [0; 8] };
            if bind(s, &sa as *const _ as *const SOCKADDR, std::mem::size_of::<SockAddrIn>() as i32) != 0 {
                return fail(s);
            }
            let one: u32 = 1;
            if setsockopt(s, IPPROTO_IP, IP_HDRINCL, &one as *const _ as *const u8, 4) != 0 {
                return fail(s);
            }
            let rcvbuf: u32 = 8 * 1024 * 1024;
            setsockopt(s, SOL_SOCKET, SO_RCVBUF, &rcvbuf as *const _ as *const u8, 4);
            let timeout: u32 = 300;
            setsockopt(s, SOL_SOCKET, SO_RCVTIMEO, &timeout as *const _ as *const u8, 4);
            let on: u32 = RCVALL_ON as u32;
            let mut ret = 0u32;
            if WSAIoctl(s, SIO_RCVALL, &on as *const _ as *const _, 4, std::ptr::null_mut(), 0, &mut ret, std::ptr::null_mut(), None) != 0 {
                return fail(s);
            }
        }
        let stop = Arc::new(AtomicBool::new(false));
        let error = Arc::new(Mutex::new(String::new()));
        let (stop2, error2) = (stop.clone(), error.clone());
        let thread = std::thread::spawn(move || {
            let mut buf = vec![0u8; 65535];
            while !stop2.load(Ordering::Relaxed) {
                let n = unsafe { recv(s, buf.as_mut_ptr(), buf.len() as i32, 0) };
                if n > 0 {
                    on_packet(buf[..n as usize].to_vec(), now_ts());
                } else if n < 0 {
                    let e = unsafe { WSAGetLastError() };
                    if e == WSAETIMEDOUT {
                        continue;
                    }
                    if !stop2.load(Ordering::Relaxed) {
                        *error2.lock().unwrap() = std::io::Error::from_raw_os_error(e).to_string();
                    }
                    break;
                }
            }
            unsafe {
                let off: u32 = RCVALL_OFF as u32;
                let mut ret = 0u32;
                WSAIoctl(s, SIO_RCVALL, &off as *const _ as *const _, 4, std::ptr::null_mut(), 0, &mut ret, std::ptr::null_mut(), None);
                closesocket(s);
            }
        });
        Ok(RawCapture { stop, thread: Some(thread), error })
    }

    pub fn error(&self) -> String {
        self.error.lock().map(|e| e.clone()).unwrap_or_default()
    }

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for RawCapture {
    fn drop(&mut self) {
        self.stop();
    }
}

// --------------------------------------------------------------------------- //
//  Wireshark
// --------------------------------------------------------------------------- //
fn reg_string(root: windows_sys::Win32::System::Registry::HKEY, key: &str, value: &str) -> Option<String> {
    use windows_sys::Win32::System::Registry::{RegGetValueW, RRF_RT_REG_SZ};
    let k: Vec<u16> = key.encode_utf16().chain(Some(0)).collect();
    let v: Vec<u16> = value.encode_utf16().chain(Some(0)).collect();
    let mut buf = vec![0u16; 1024];
    let mut size = (buf.len() * 2) as u32;
    let r = unsafe {
        RegGetValueW(root, k.as_ptr(), if value.is_empty() { std::ptr::null() } else { v.as_ptr() }, RRF_RT_REG_SZ,
                     std::ptr::null_mut(), buf.as_mut_ptr() as *mut _, &mut size)
    };
    if r != 0 {
        return None;
    }
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..end]))
}

pub fn find_wireshark() -> Option<PathBuf> {
    use windows_sys::Win32::System::Registry::HKEY_LOCAL_MACHINE;
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            let c = dir.join("Wireshark.exe");
            if c.is_file() {
                return Some(c);
            }
        }
    }
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(v) = reg_string(HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\Wireshark.exe", "") {
        candidates.push(PathBuf::from(v));
    }
    if let Some(v) = reg_string(HKEY_LOCAL_MACHINE, r"SOFTWARE\Wireshark", "InstallDir") {
        candidates.push(PathBuf::from(v).join("Wireshark.exe"));
    }
    for var in ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432"] {
        if let Some(base) = std::env::var_os(var) {
            candidates.push(PathBuf::from(base).join("Wireshark").join("Wireshark.exe"));
        }
    }
    candidates.into_iter().find(|c| c.is_file())
}

pub fn npcap_interface(guid: &str) -> String {
    format!("\\Device\\NPF_{guid}")
}

pub fn launch_wireshark(exe: &Path, interface_guid: Option<&str>, pcap: Option<&Path>) -> std::io::Result<()> {
    let mut args = vec![exe.display().to_string()];
    if let Some(p) = pcap {
        args.extend(["-r".to_string(), p.display().to_string()]);
    } else if let Some(g) = interface_guid {
        args.extend(["-i".to_string(), npcap_interface(g), "-k".to_string()]);
    }
    crate::exec::spawn_detached(&args)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ipv4(proto: u8, payload: &[u8]) -> Vec<u8> {
        let total = 20 + payload.len();
        let mut v = vec![0x45, 0, (total >> 8) as u8, total as u8, 0x12, 0x34, 0x40, 0, 64, proto, 0, 0, 192, 168, 1, 10, 8, 8, 8, 8];
        v.extend_from_slice(payload);
        v
    }

    fn tcp(sport: u16, dport: u16, flags: u8, data: &[u8]) -> Vec<u8> {
        let mut t = vec![];
        t.extend_from_slice(&sport.to_be_bytes());
        t.extend_from_slice(&dport.to_be_bytes());
        t.extend_from_slice(&1000u32.to_be_bytes());
        t.extend_from_slice(&0u32.to_be_bytes());
        t.extend_from_slice(&[0x50, flags]);
        t.extend_from_slice(&65535u16.to_be_bytes());
        t.extend_from_slice(&[0, 0, 0, 0]);
        t.extend_from_slice(data);
        t
    }

    fn dns_query() -> Vec<u8> {
        let mut d = vec![0xab, 0xcd, 0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 0];
        for l in ["example", "com"] {
            d.push(l.len() as u8);
            d.extend_from_slice(l.as_bytes());
        }
        d.extend_from_slice(&[0, 0, 1, 0, 1]);
        let mut u = vec![];
        u.extend_from_slice(&5353u16.to_be_bytes());
        u.extend_from_slice(&53u16.to_be_bytes());
        u.extend_from_slice(&((8 + d.len()) as u16).to_be_bytes());
        u.extend_from_slice(&[0, 0]);
        u.extend_from_slice(&d);
        u
    }

    #[test]
    fn decode_tcp_http_dns_icmp() {
        let p = decode(ipv4(6, &tcp(51000, 443, 0x02, &[])), 1, Some(0.0));
        assert_eq!((p.proto.as_str(), p.transport.as_str()), ("TLS", "TCP"));
        assert_eq!(p.flags, vec!["SYN"]);
        assert_eq!(p.src, "192.168.1.10");
        let p = decode(ipv4(6, &tcp(51000, 80, 0x18, b"GET /index.html HTTP/1.1\r\nHost: x\r\n")), 2, Some(0.0));
        assert_eq!(p.info, "GET /index.html HTTP/1.1");
        let p = decode(ipv4(17, &dns_query()), 3, Some(0.0));
        assert_eq!(p.proto, "DNS");
        assert!(p.info.contains("0xabcd A example.com"), "{}", p.info);
        let p = decode(ipv4(1, &[8, 0, 0, 0, 0, 1, 0, 7]), 4, Some(0.0));
        assert!(p.info.starts_with("Echo request id=0x0001 seq=7"));
        let p = decode(vec![0x60; 40], 5, Some(0.0));
        assert_eq!(p.proto, "?");
    }

    #[test]
    fn filters() {
        let syn = decode(ipv4(6, &tcp(51000, 443, 0x02, &[])), 1, Some(0.0));
        let rst = decode(ipv4(6, &tcp(51000, 22, 0x04, &[])), 2, Some(0.0));
        let dns = decode(ipv4(17, &dns_query()), 3, Some(0.0));
        let m = |e: &str, p: &Packet| compile_filter(e).unwrap().matches(p);
        assert!(m("", &syn));
        assert!(m("tcp port 443", &syn));
        assert!(!m("tcp port 443", &rst));
        assert!(m("dns or icmp", &dns));
        assert!(!m("dns or icmp", &syn));
        assert!(m("host 8.8.8.8 not port 22", &syn));
        assert!(!m("host 8.8.8.8 not port 22", &rst));
        assert!(m("rst or unreachable", &rst));
        assert!(m("!udp", &syn));
        assert!(m("net 192.168.0.0/16", &syn));
        assert!(m("src 192.168.1.10 dst 8.8.8.8", &syn));
        assert!(m("example.com", &dns));
        assert!(compile_filter("or tcp").is_err());
        assert!(compile_filter("port x").is_err());
        assert!(compile_filter("not").is_err());
        assert!(compile_filter("host").is_err());
    }

    #[test]
    fn pcap_roundtrip_and_frames() {
        let pkts = vec![decode(ipv4(6, &tcp(1, 2, 0x10, b"abc")), 1, Some(1700000000.25))];
        let (bytes, n) = pcap_bytes(&pkts);
        assert_eq!(n, 1);
        let frames = parse_capture(&bytes).unwrap();
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].1, LINKTYPE_RAW);
        assert!((frames[0].0 - 1700000000.25).abs() < 1e-6);
        assert_eq!(frames[0].2, pkts[0].raw);

        // Ethernet + VLAN + ARP
        let mut eth = vec![0xff; 6];
        eth.extend_from_slice(&[0, 1, 2, 3, 4, 5, 0x81, 0x00, 0x00, 0x0a, 0x08, 0x06]);
        eth.extend_from_slice(&[0, 1, 8, 0, 6, 4, 0, 1, 0, 1, 2, 3, 4, 5, 10, 0, 0, 1, 0, 0, 0, 0, 0, 0, 10, 0, 0, 2]);
        let p = decode_frame(&eth, 1, 1, Some(0.0));
        assert_eq!(p.proto, "ARP");
        assert!(p.info.starts_with("[VLAN 10]"));
        assert!(!p.exportable);
    }

    #[test]
    fn stats_and_bytes() {
        let a = decode(ipv4(6, &tcp(1, 443, 0x10, &[])), 1, Some(0.0));
        let b = decode(ipv4(17, &dns_query()), 2, Some(0.0));
        let s = statistics([&a, &b, &a]);
        assert_eq!(s.packets, 3);
        assert_eq!(s.conversations.len(), 1);
        assert_eq!(s.protocols[0].0, "TLS");
        assert_eq!(human_bytes(999.0), "999 o");
        assert_eq!(human_bytes(1500.0), "1.5 ko");
        assert!(hexdump(b"ABC").starts_with("0000  41 42 43"));
    }
}
