//! LAN-only binding and private-address checks for the media server.
//!
//! By default only loopback, RFC 1918, link-local, unique-local IPv6 and CGNAT
//! (100.64.0.0/10) peers are accepted. The "allow outside my network" toggle
//! lifts that check; it is off unless the user turns it on.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

/// One address the media server can bind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanIface {
    pub name: String,
    pub ip: IpAddr,
}

/// True for addresses that belong on a home or office LAN (or loopback).
pub fn is_private_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => is_private_v4(v),
        IpAddr::V6(v) => is_private_v6(v),
    }
}

fn is_private_v4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_unspecified()
        || (o[0] == 100 && (o[1] & 0xc0) == 64) // 100.64.0.0/10 CGNAT
}

fn is_private_v6(ip: Ipv6Addr) -> bool {
    if ip.is_loopback() || ip.is_unspecified() {
        return true;
    }
    let segs = ip.segments();
    // Unique local fc00::/7 and link-local fe80::/10.
    (segs[0] & 0xfe00) == 0xfc00 || (segs[0] & 0xffc0) == 0xfe80
}

/// Whether a connecting peer is allowed.
pub fn peer_allowed(peer: SocketAddr, allow_outside: bool) -> bool {
    allow_outside || is_private_ip(peer.ip())
}

/// Private addresses on this machine, plus loopback. HDMI / display adapters are not special-cased:
/// the user picks an interface in Settings.
pub fn list_lan_ifaces() -> Vec<LanIface> {
    let mut out = vec![LanIface {
        name: "loopback".into(),
        ip: IpAddr::V4(Ipv4Addr::LOCALHOST),
    }];
    let Ok(ifaces) = if_addrs::get_if_addrs() else {
        return out;
    };
    for iface in ifaces {
        if iface.is_loopback() {
            continue;
        }
        let ip = iface.ip();
        if is_private_ip(ip) && !out.iter().any(|i| i.ip == ip) {
            out.push(LanIface {
                name: iface.name,
                ip,
            });
        }
    }
    out
}

/// Addresses to bind. Empty `chosen` means every private IPv4 plus loopback.
pub fn bind_addrs(chosen: &str, port: u16, allow_outside: bool) -> Vec<SocketAddr> {
    if allow_outside && chosen.is_empty() {
        return vec![SocketAddr::from(([0, 0, 0, 0], port))];
    }
    let ifaces = list_lan_ifaces();
    let picked: Vec<IpAddr> = if chosen.is_empty() {
        ifaces
            .iter()
            .filter(|i| i.ip.is_ipv4())
            .map(|i| i.ip)
            .collect()
    } else if let Ok(ip) = chosen.parse::<IpAddr>() {
        vec![ip]
    } else {
        ifaces
            .iter()
            .filter(|i| i.name == chosen)
            .map(|i| i.ip)
            .collect()
    };
    let mut addrs: Vec<SocketAddr> = picked
        .into_iter()
        .map(|ip| SocketAddr::new(ip, port))
        .collect();
    if addrs.is_empty() {
        addrs.push(SocketAddr::from(([127, 0, 0, 1], port)));
    }
    addrs
}

/// First LAN IPv4 that is not loopback, for the URL shown to the user.
pub fn advertise_ip(chosen: &str) -> IpAddr {
    let ifaces = list_lan_ifaces();
    if !chosen.is_empty() {
        if let Ok(ip) = chosen.parse::<IpAddr>() {
            return ip;
        }
        if let Some(i) = ifaces.iter().find(|i| i.name == chosen && i.ip.is_ipv4()) {
            return i.ip;
        }
    }
    ifaces
        .iter()
        .find(|i| i.ip.is_ipv4() && !i.ip.is_loopback())
        .map(|i| i.ip)
        .unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Ipv4Addr, Ipv6Addr};

    #[test]
    fn private_ranges_are_lan_and_public_are_not() {
        assert!(is_private_ip(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1))));
        assert!(is_private_ip(IpAddr::V4(Ipv4Addr::new(10, 0, 0, 5))));
        assert!(is_private_ip(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 9))));
        assert!(is_private_ip(IpAddr::V4(Ipv4Addr::new(172, 16, 4, 1))));
        assert!(is_private_ip(IpAddr::V4(Ipv4Addr::new(169, 254, 1, 1))));
        assert!(is_private_ip(IpAddr::V4(Ipv4Addr::new(100, 64, 0, 1))));
        assert!(!is_private_ip(IpAddr::V4(Ipv4Addr::new(8, 8, 8, 8))));
        assert!(!is_private_ip(IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1))));
        assert!(is_private_ip(IpAddr::V6(Ipv6Addr::LOCALHOST)));
        assert!(is_private_ip("fd12:3456:789a::1".parse().unwrap()));
        assert!(!is_private_ip("2001:db8::1".parse().unwrap()));
    }

    #[test]
    fn outside_toggle_is_required_for_public_peers() {
        let public: SocketAddr = "8.8.8.8:9".parse().unwrap();
        let lan: SocketAddr = "192.168.0.4:9".parse().unwrap();
        assert!(!peer_allowed(public, false));
        assert!(peer_allowed(public, true));
        assert!(peer_allowed(lan, false));
    }
}
