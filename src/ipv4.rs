//! Calculs IPv4 (équivalent du module ipaddress de Python pour ce dont NetShift a besoin).

use std::fmt;
use std::net::Ipv4Addr;

use crate::tr;

pub fn prefix_to_mask_u32(prefix: u8) -> u32 {
    if prefix == 0 {
        0
    } else {
        u32::MAX << (32 - prefix.min(32) as u32)
    }
}

pub fn prefix_to_mask(prefix: u8) -> String {
    Ipv4Addr::from(prefix_to_mask_u32(prefix)).to_string()
}

/// Accepte '255.255.255.0', '/24' ou '24' (et, comme Python, un masque inverse '0.0.0.255'). Renvoie le préfixe.
pub fn parse_mask(value: &str) -> Result<u8, String> {
    let v = value.trim().trim_start_matches('/');
    if v.is_empty() {
        return Err(tr!("Masque manquant"));
    }
    if v.chars().all(|c| c.is_ascii_digit()) {
        return match v.parse::<u32>() {
            Ok(p) if p <= 32 => Ok(p as u8),
            _ => Err(tr!("Préfixe hors limites (0-32)")),
        };
    }
    let invalid = || tr!("Masque invalide : {0}", value);
    let m: Ipv4Addr = v.parse().map_err(|_| invalid())?;
    let n = u32::from(m);
    let ones = n.leading_ones();
    if n.checked_shl(ones).unwrap_or(0) == 0 {
        return Ok(ones as u8); // masque réseau contigu
    }
    let trailing = n.trailing_ones();
    if n.checked_shr(trailing).unwrap_or(0) == 0 {
        return Ok((32 - trailing) as u8); // masque inverse (hostmask)
    }
    Err(invalid())
}

/// Adresse IPv4 stricte (4 octets décimaux).
pub fn parse_ip(value: &str) -> Option<Ipv4Addr> {
    value.trim().parse::<Ipv4Addr>().ok()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Net {
    pub addr: u32, // adresse réseau
    pub prefix: u8,
}

impl Net {
    pub fn new(ip: Ipv4Addr, prefix: u8) -> Self {
        let p = prefix.min(32);
        Net { addr: u32::from(ip) & prefix_to_mask_u32(p), prefix: p }
    }

    /// « 10.0.0.0/8 », « 10.1.2.3/255.0.0.0 » ou « 10.1.2.3 » (/32), bits d'hôte tolérés (strict=False).
    pub fn parse(text: &str) -> Option<Net> {
        let t = text.trim();
        let (ip, pfx) = match t.split_once('/') {
            Some((a, b)) => (a, parse_mask(b).ok()?),
            None => (t, 32),
        };
        Some(Net::new(parse_ip(ip)?, pfx))
    }

    pub fn mask(&self) -> u32 {
        prefix_to_mask_u32(self.prefix)
    }
    pub fn network(&self) -> Ipv4Addr {
        Ipv4Addr::from(self.addr)
    }
    pub fn broadcast(&self) -> Ipv4Addr {
        Ipv4Addr::from(self.addr | !self.mask())
    }
    pub fn num_addresses(&self) -> u64 {
        1u64 << (32 - self.prefix as u32)
    }
    pub fn contains(&self, ip: Ipv4Addr) -> bool {
        (u32::from(ip) & self.mask()) == self.addr
    }
    pub fn contains_str(&self, ip: &str) -> bool {
        ip.parse::<Ipv4Addr>().map(|a| self.contains(a)).unwrap_or(false)
    }
    /// Adresses utilisables (sans réseau ni broadcast, sauf /31 et /32).
    pub fn hosts(&self) -> Vec<Ipv4Addr> {
        let first = self.addr as u64;
        let last = first + self.num_addresses() - 1;
        let (a, b) = if self.prefix < 31 { (first + 1, last.saturating_sub(1)) } else { (first, last) };
        (a..=b).map(|x| Ipv4Addr::from(x as u32)).collect()
    }
}

impl fmt::Display for Net {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.network(), self.prefix)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks() {
        assert_eq!(parse_mask("255.255.255.0").unwrap(), 24);
        assert_eq!(parse_mask("/24").unwrap(), 24);
        assert_eq!(parse_mask("16").unwrap(), 16);
        assert_eq!(parse_mask("0.0.0.255").unwrap(), 24);
        assert_eq!(parse_mask("255.255.255.255").unwrap(), 32);
        assert!(parse_mask("255.0.255.0").is_err());
        assert!(parse_mask("33").is_err());
        assert!(parse_mask("").is_err());
        assert_eq!(prefix_to_mask(20), "255.255.240.0");
        assert_eq!(prefix_to_mask(0), "0.0.0.0");
    }

    #[test]
    fn nets() {
        let n = Net::parse("192.168.1.77/24").unwrap();
        assert_eq!(n.to_string(), "192.168.1.0/24");
        assert_eq!(n.broadcast().to_string(), "192.168.1.255");
        assert_eq!(n.hosts().len(), 254);
        assert!(n.contains_str("192.168.1.1"));
        assert!(!n.contains_str("192.168.2.1"));
        assert_eq!(Net::parse("10.0.0.0/31").unwrap().hosts().len(), 2);
        assert!(Net::parse("10.0.0.300/8").is_none());
    }
}
