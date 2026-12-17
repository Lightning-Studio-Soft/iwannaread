//! The PC's addresses a phone on the same network can reach, read from the
//! OS's interface list. Nothing is sent anywhere (no "connect a UDP socket to
//! 8.8.8.8" trick).

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// How likely an address is to be the one a phone on the home Wi-Fi can reach.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LanKind {
    /// A private IPv4 address (RFC 1918) on an ordinary interface: the home LAN.
    Private,
    /// IPv6 unique-local or global, or a public IPv4 on an ordinary interface.
    Other,
    /// A container bridge, VM network or VPN (docker0, virbr0, tailscale0, …).
    Virtual,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct LanAddress {
    pub interface: String,
    pub ip: IpAddr,
    pub kind: LanKind,
}

/// Interface-name prefixes of bridges, VMs and VPNs.
const VIRTUAL_PREFIXES: [&str; 22] = [
    "docker",
    "br-",
    "virbr",
    "veth",
    "vmnet",
    "vboxnet",
    "tun",
    "tap",
    "wg",
    "tailscale",
    "zt",
    "utun",
    "podman",
    "cni",
    "flannel",
    "lxc",
    "lxd",
    "incus",
    "vEthernet",
    "ham",
    "nordlynx",
    "awdl",
];

fn is_virtual(interface: &str) -> bool {
    // Windows names interfaces in the user's language ("イーサネット"), so
    // never slice inside a character.
    VIRTUAL_PREFIXES.iter().any(|p| {
        interface
            .get(..p.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(p))
    })
}

fn v4_private(ip: Ipv4Addr) -> bool {
    ip.is_private()
}

fn v4_cgnat(ip: Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    a == 100 && (64..128).contains(&b)
}

fn v6_link_local(ip: Ipv6Addr) -> bool {
    (ip.segments()[0] & 0xffc0) == 0xfe80
}

/// Where an address ranks, or `None` if a phone can never use it.
pub(crate) fn classify(interface: &str, ip: IpAddr) -> Option<LanKind> {
    if ip.is_loopback() || ip.is_unspecified() || ip.is_multicast() {
        return None;
    }
    let virt = is_virtual(interface);
    match ip {
        IpAddr::V4(v4) => {
            if v4.is_link_local() || v4.is_broadcast() || v4.is_documentation() {
                return None;
            }
            Some(if virt || v4_cgnat(v4) {
                LanKind::Virtual
            } else if v4_private(v4) {
                LanKind::Private
            } else {
                LanKind::Other
            })
        }
        IpAddr::V6(v6) => {
            if v6_link_local(v6) || v6.to_ipv4_mapped().is_some() {
                return None;
            }
            Some(if virt {
                LanKind::Virtual
            } else {
                LanKind::Other
            })
        }
    }
}

/// Best first: home-LAN IPv4, then IPv6 and public addresses, then virtual
/// networks; IPv4 before IPv6 within a kind.
pub(crate) fn rank(mut addrs: Vec<LanAddress>) -> Vec<LanAddress> {
    addrs.sort_by(|a, b| {
        (a.kind, a.ip.is_ipv6(), &a.interface, a.ip).cmp(&(
            b.kind,
            b.ip.is_ipv6(),
            &b.interface,
            b.ip,
        ))
    });
    addrs.dedup_by(|a, b| a.ip == b.ip);
    addrs
}

/// The PC's addresses a phone might reach it on, best first. Empty when the
/// OS lists no usable interface (or listing fails).
pub fn lan_addresses() -> Vec<LanAddress> {
    let Ok(ifaces) = if_addrs::get_if_addrs() else {
        return Vec::new();
    };
    rank(
        ifaces
            .into_iter()
            .filter_map(|i| {
                let ip = i.ip();
                classify(&i.name, ip).map(|kind| LanAddress {
                    interface: i.name,
                    ip,
                    kind,
                })
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(interface: &str, ip: &str) -> Option<LanAddress> {
        let ip: IpAddr = ip.parse().unwrap();
        classify(interface, ip).map(|kind| LanAddress {
            interface: interface.into(),
            ip,
            kind,
        })
    }

    #[test]
    fn unusable_addresses_are_dropped() {
        for (i, ip) in [
            ("lo", "127.0.0.1"),
            ("lo", "::1"),
            ("eth0", "169.254.10.1"),
            ("eth0", "fe80::1"),
            ("eth0", "0.0.0.0"),
            ("eth0", "224.0.0.1"),
            ("eth0", "::ffff:192.168.0.2"),
        ] {
            assert!(a(i, ip).is_none(), "{i} {ip}");
        }
    }

    #[test]
    fn the_home_lan_comes_first() {
        let all: Vec<LanAddress> = [
            ("docker0", "172.17.0.1"),
            ("tailscale0", "100.101.102.103"),
            ("wlp2s0", "fd12:3456::10"),
            ("virbr0", "192.168.122.1"),
            ("wlp2s0", "192.168.0.20"),
            ("enp5s0", "10.0.0.7"),
            ("br-3f2a", "172.18.0.1"),
            ("eth1", "100.70.0.2"), // CGNAT: a VPN overlay, not the LAN
            ("イーサネット", "192.168.0.21"),
        ]
        .into_iter()
        .filter_map(|(i, ip)| a(i, ip))
        .collect();
        let ranked = rank(all);
        let ips: Vec<String> = ranked.iter().map(|x| x.ip.to_string()).collect();
        assert_eq!(&ips[..3], ["10.0.0.7", "192.168.0.20", "192.168.0.21"]);
        assert_eq!(ranked[3].kind, LanKind::Other);
        assert_eq!(ips[3], "fd12:3456::10");
        assert_eq!(ranked.len(), 9);
        assert!(ranked[4..].iter().all(|x| x.kind == LanKind::Virtual));
    }

    #[test]
    fn listing_the_real_interfaces_never_panics() {
        for x in lan_addresses() {
            assert!(!x.ip.is_loopback());
        }
    }
}
